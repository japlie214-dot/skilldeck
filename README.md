# Skilldeck (`v0.6.0`)

Read-only AI agent skill & plugin observability workbench, multi-engine static/SARIF security preflight pipeline, and isolated Quarantine sandbox built as a single statically-linked Rust binary (`skilldeck.exe` / `skilldeck`) with an embedded React 19 + CodeMirror 6 Webapp.

## Architecture

- **`crates/skilldeck-core`**: `SkillSlug` validation, lossless `SkillFrontmatter` + 3-syntax `allowed-tools` parser, creator/version hints, Windows `norm_path` & extended-length helpers, `adapters.toml` / `config.toml` loaders (with `LlmConfig`), and `skilldeck.db` SQLite WAL persistence (`v4` schema: `plugins`, `scan_runs`, `scan_findings`, `quarantine_entries`, `tool_versions`, `skill_groups`, `projects`).
- **`crates/skilldeck-lint`**: Static rule engine (`prose` vs. `script` vs. `any_bytes`), Trojan Source bidi & Unicode Tag scanner, ANSI/OSC-8 sanitizer, OASIS SARIF 2.1.0 normalizer + cross-engine `(file_path, start_line, category)` deduplication, embedded `hooks_rules.yaml`, context budget meter, and trigger-overlap detector.
- **`crates/skilldeck-sync`**:
  - Read-only discovery for independent skills and runtime plugins across Claude Desktop/Code, Antigravity, Codex, and Cursor (including full manifest/version/content-hash/component-count inspection).
  - Isolated `~/.skilldeck/tools/` installer/updater (`uv`, `SkillSpector` via Python 3.13, `trivy`, `opengrep` + `AikidoSec/opengrep-rules`) with SHA-256 verification and 7-day non-blocking update check.
  - Smart-routed Stage 1 SARIF pipeline (`Built-in`, `SkillSpector`, `Trivy`, `Opengrep`) with graceful offline fallback and Stage 2 LLM triage bridge (`Off` / `API` / hardened `_runner/` CLI bridge for `cc`, `codex`, `agy` with per-CLI context sanitization and Isolation Badges).
  - 30-day TTL Quarantine Sandbox for Git URLs (`<= 100 MiB`), standalone `.md` files (`<= 5 MiB`), and read-only local copies.
- **`crates/skilldeck-server`**: Axum 0.8 localhost-only REST API (`/api/v1/*`), 3-layer `localhost_guard` middleware, `spawn_blocking` + `sync_lock` serialization, 24h TTL purge timer, and embedded Webapp serving.
- **`crates/skilldeck-cli`**: `clap` CLI (`ui`, `inventory`, `plugins`, `lint`, `scan`, `tools [status|check|update]`, `quarantine`, `project`), `--json` envelopes, ANSI-safe output, and exit codes `0`–`5`.
- **`web/`**: Vite + React 19 + TypeScript + Tailwind CSS v4 + CodeMirror 6 single-page Workbench (`Inventory`, `Security`, `Quarantine`) with clamped top-layer action menus, read-only Inspector Drawer, Group-by-Plugin & color-coded grouping.

## Build & Verify

```powershell
npm --prefix web run typecheck
node --test web/tests/grouping.test.ts
npm --prefix web run build
cargo test --workspace
cargo build --release -p skilldeck-cli
```

## Quick Start

```powershell
# Launch local workbench UI at http://127.0.0.1:3847
.\target\release\skilldeck.exe ui

# Check / bootstrap isolated scanner tools in ~/.skilldeck/tools/
.\target\release\skilldeck.exe tools status
.\target\release\skilldeck.exe tools check
.\target\release\skilldeck.exe tools update --all

# Inspect inventory or scan a skill/plugin (read-only)
.\target\release\skilldeck.exe inventory
.\target\release\skilldeck.exe plugins
.\target\release\skilldeck.exe scan .\path\to\skill-or-plugin --mode off
```
