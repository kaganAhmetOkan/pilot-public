/**
 * Validate committed TypeScript contracts match a fresh Rust export.
 *
 * Usage: `bun run types:check`
 */

import { $ } from "bun";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";

const repoRoot = resolve(import.meta.dir, "..");
const committedDir = resolve(
  repoRoot,
  "src",
  "shared",
  "contracts",
  "generated",
);
const manifest = resolve(repoRoot, "src-tauri", "Cargo.toml");

async function listFiles(root: string): Promise<string[]> {
  const files: string[] = [];

  async function walk(dir: string) {
    let entries;
    try {
      entries = await readdir(dir, { withFileTypes: true });
    } catch (error) {
      if (
        error &&
        typeof error === "object" &&
        "code" in error &&
        error.code === "ENOENT"
      ) {
        return;
      }
      throw error;
    }

    for (const entry of entries) {
      const fullPath = join(dir, entry.name);
      if (entry.isDirectory()) {
        await walk(fullPath);
      } else if (entry.isFile() && entry.name.endsWith(".ts")) {
        files.push(relative(root, fullPath).replaceAll("\\", "/"));
      }
    }
  }

  await walk(root);
  return files.sort();
}

const tempRoot = await mkdtemp(join(tmpdir(), "pilot-contracts-"));
const tempOut = join(tempRoot, "generated");

try {
  const exportResult =
    await $`cargo run --manifest-path ${manifest} --bin export_types -- ${tempOut}`
      .cwd(repoRoot)
      .nothrow();

  if (exportResult.exitCode !== 0) {
    console.error("types:check failed: could not export contracts");
    process.exit(exportResult.exitCode ?? 1);
  }

  const committed = await listFiles(committedDir);
  const generated = await listFiles(tempOut);

  if (generated.length === 0) {
    console.error(
      "types:check failed: export produced no TypeScript files under",
      tempOut,
    );
    process.exit(1);
  }

  const committedSet = new Set(committed);
  const generatedSet = new Set(generated);
  const missing = generated.filter((path) => !committedSet.has(path));
  const extra = committed.filter((path) => !generatedSet.has(path));
  const shared = generated.filter((path) => committedSet.has(path));

  const diffs: string[] = [];

  for (const path of shared) {
    const left = await readFile(join(committedDir, path), "utf8");
    const right = await readFile(join(tempOut, path), "utf8");
    if (left !== right) {
      diffs.push(path);
    }
  }

  if (missing.length || extra.length || diffs.length) {
    console.error("types:check failed: generated contracts are out of date.\n");
    if (missing.length) {
      console.error("Missing from committed tree:");
      for (const path of missing) console.error(`  + ${path}`);
    }
    if (extra.length) {
      console.error("Present in committed tree but not generated:");
      for (const path of extra) console.error(`  - ${path}`);
    }
    if (diffs.length) {
      console.error("Content differs:");
      for (const path of diffs) console.error(`  ~ ${path}`);
    }
    console.error("\nRun `bun run types:generate` and commit the result.");
    process.exit(1);
  }

  console.log("types:check passed: FE/BE contracts are in sync.");
} finally {
  await rm(tempRoot, { recursive: true, force: true });
}
