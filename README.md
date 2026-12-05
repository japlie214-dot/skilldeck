# Skilldeck

Local-first AI agent skill manager, security preflight workbench, and cross-harness sync matrix built as a single statically-linked Rust executable (`skilldeck.exe` / `skilldeck`) with an embedded React + CodeMirror 6 Webapp.

## Architecture

- **`crates/skilldeck-core`**: `SkillSlug` validation (strict + lenient adoption), lossless `SkillFrontmatter` + 3-syntax `allowed-tools` parser, Windows `norm_path` & extended-length helpers, `adapters.toml` / `config.toml` loaders, `vault.db` SQLite WAL persistence with `rusqlite_migration`, and deterministic `skilldeck.lock.json`.
- **`crates/skilldeck-lint`**: Declarative TOML `RegexSet` engine partitioned by file class (`prose` vs. `script` vs. `any_bytes`), zero-regex Trojan Source bidi & Unicode Tag scanner, ANSI/OSC-8 sanitizer, `allowed-tools` blast-radius classifier, SHA-256 fingerprint baselines, context budget meter, and TF-IDF trigger-overlap detector.
- **`crates/skilldeck-sync`**: Deterministic `compute_skill_hash`, Windows same-volume sibling staging swap with rollback & Win32 `[5, 32, 33, 110]` transient-lock retries, 3-way drift state machine (`synced`, `pending`, `vault_ahead`, `target_modified`, `conflict`, `missing`), `adopt` deduplication & conflict scanner, format-preserving `toml_edit` Codex integration, worktree-safe `<git-common-dir>/info/exclude` management, hardened `git clone`, Zip-Slip/bomb-guarded archive extraction, and `similar` diffs.
- **`crates/skilldeck-server`**: Axum 0.8 REST API (`/api/v1/*`), 3-layer `localhost_guard` middleware (`Host`, `Origin`/`Sec-Fetch-Site`, `X-Skilldeck-Client: ui`), `spawn_blocking` + `sync_lock` serialization, and `axum-frontend` + `rust-embed` embedded SPA serving.
- **`crates/skilldeck-cli`**: Full `clap` CLI (`ui`, `adopt`, `add`, `list`, `toggle`, `sync`, `diff`, `resolve`, `update`, `lint`, `profile`, `lock`, `project`, `remove`), ANSI-safe terminal output, `--json` envelopes, and exit codes `0`–`5`.
- **`web/`**: Vite + React 19 + TypeScript + Tailwind CSS v4 + CodeMirror 6 (`yamlFrontmatter({ content: markdown() })`) + Lucide SVG icons following the Unslop visual system.

## Build & Verify

```powershell
# Typecheck and bundle the Webapp into web/dist/
npm --prefix web install
npm --prefix web run typecheck
npm --prefix web run build

# Run full Rust workspace tests
cargo test --workspace

# Build single self-contained release binary
cargo build --release -p skilldeck-cli
```

## Quick Start

```powershell
# Launch the local workbench in your browser
.\target\release\skilldeck.exe ui

# Or use the CLI directly
.\target\release\skilldeck.exe adopt
.\target\release\skilldeck.exe list
.\target\release\skilldeck.exe sync --dry-run
.\target\release\skilldeck.exe lint --fail-on high
```
