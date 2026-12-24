/**
 * Generate TypeScript FE/BE wire contracts from Rust (`ts-rs`).
 *
 * Usage: `bun run types:generate`
 */

import { $ } from "bun";
import { resolve } from "node:path";

const repoRoot = resolve(import.meta.dir, "..");
const manifest = resolve(repoRoot, "src-tauri", "Cargo.toml");

const result =
  await $`cargo run --manifest-path ${manifest} --bin export_types`.cwd(
    repoRoot,
  ).nothrow();

if (result.exitCode !== 0) {
  console.error("types:generate failed");
  process.exit(result.exitCode ?? 1);
}
