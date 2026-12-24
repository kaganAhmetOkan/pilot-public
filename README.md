# Pilot

Pilot is a local-first desktop AI assistant intended to become a natural-language interface for operating a computer. The initial goal is a useful assistant that can list directories and read, create, and edit text files within explicitly authorized directories.

**Stack:** Tauri 2, React, TypeScript, and Rust. Prefer **Bun** for frontend package management.

**Platforms:** Windows-first for development and day-to-day verification; the core is kept portable for macOS and Linux. Equal multi-platform polish and claims wait until public beta (or OS-native features).

Pilot is model- and provider-agnostic. Local development currently uses Ollama with `qwen3.5:9b` as a convenience default for the developer machine — not a permanent product commitment.

## Prerequisites

* [Bun](https://bun.sh/)
* [Rust](https://rustup.rs/) (stable, with `rustfmt` and `clippy`)
* [Tauri 2 platform prerequisites](https://v2.tauri.app/start/prerequisites/)
* [Ollama](https://ollama.com/) and model `qwen3.5:9b` for local chat (required for local inference)

## Development

```bash
bun install
bun run tauri dev
```

Frontend-only Vite dev server:

```bash
bun run dev
```

## Build

```bash
bun run build
```

## Verification

Frontend typecheck:

```bash
bun run check
```

FE/BE wire contracts (Rust → TypeScript via `ts-rs`):

```bash
bun run types:generate
bun run types:check
```

Backend checks (from `src-tauri`):

```bash
cargo fmt --check
cargo clippy -- -D warnings
cargo test
```

## Local inference

Pilot’s chat path expects a local Ollama instance by default:

```bash
ollama pull qwen3.5:9b
ollama serve
```

Optional overrides (copy [`.env.example`](.env.example) to `.env`):

* `PILOT_OLLAMA_BASE_URL` (default `http://127.0.0.1:11434`)
* `PILOT_MODEL` (default `qwen3.5:9b`)

The Rust backend loads `.env` at startup when present. Process environment variables still take precedence. These defaults are a developer-environment convenience — do not encode Ollama- or Qwen-specific assumptions into shared application contracts beyond this configuration.

## License

Pilot is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE) (AGPL-3.0-or-later).
