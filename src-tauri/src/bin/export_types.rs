//! Export FE/BE wire contracts to TypeScript.
//!
//! Prefer `bun run types:generate` from the repo root.
//!
//! Output directory resolution order:
//! 1. First CLI argument
//! 2. `PILOT_CONTRACTS_OUT_DIR`
//! 3. `<repo>/src/shared/contracts/generated`

use std::env;
use std::path::PathBuf;
use std::process;

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .expect("src-tauri should live under the repo root");

    let out_dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| env::var_os("PILOT_CONTRACTS_OUT_DIR").map(PathBuf::from))
        .unwrap_or_else(|| repo_root.join(pilot_lib::contracts::GENERATED_TS_DIR));

    if let Err(error) = pilot_lib::contracts::export_typescript(&out_dir) {
        eprintln!("Failed to export TypeScript contracts: {error}");
        process::exit(1);
    }

    println!("Wrote TypeScript contracts to {}", out_dir.display());
}
