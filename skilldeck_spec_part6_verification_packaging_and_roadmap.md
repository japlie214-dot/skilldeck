# Skilldeck V1 Design Specification — Part 6: Verification Matrix, Packaging & V1 Build Roadmap

**Status:** Draft for Review  
**Depends On:** Parts 1–5 (Complete Skilldeck V1 Architecture)  
**Primary CI Target:** `x86_64-pc-windows-msvc` (with `x86_64-unknown-linux-gnu` parity)

## 1. Automated Verification Matrix

Every failure mode uncovered during open-source research maps directly to an automated test in `cargo test`. No manual-only checks for critical invariants.

### 1.1 Core & Persistence Tests (`skilldeck-core`)

| Test Case | What It Proves |
| :--- | :--- |
| `migrations_validate_cleanly` | Calls `rusqlite_migration::Migrations::validate()` and runs full upgrade on an in-memory DB with `PRAGMA foreign_keys = ON` |
| `frontmatter_allowed_tools_all_three_syntaxes` | Parses space-delimited, comma-delimited (`Bash(git:*)`), and YAML sequence `allowed-tools`, plus strips UTF-8 BOM and `\r\n` without losing `extra` harness keys |
| `slug_rejects_windows_reserved_and_traversal` | Hard-rejects `con`, `nul`, `com1`, `lpt9`, `../escape`, and ANSI escapes; allows lenient adoption warnings for `name != folder` |
| `windows_path_norm_deduplicates_projects` | Inserting `D:\Projects\App\` and `d:/projects/app` hits the `UNIQUE(norm_path)` constraint instead of creating duplicate project rows |
| `projections_partial_unique_indexes` | Enforces uniqueness for both `scope = 'global'` (`project_id IS NULL`) and `scope = 'project'` rows |
| `lockfile_deterministic_btreemap_order` | Serializing skills inserted in reverse order yields byte-identical JSON with zero timestamps |

### 1.2 Sync, Windows NTFS & Git Hygiene Tests (`skilldeck-sync`)

| Test Case | What It Proves |
| :--- | :--- |
| `windows_sharing_violation_retry_succeeds` (`#[cfg(windows)]`) | Holds an exclusive lock via `std::os::windows::fs::OpenOptionsExt::share_mode(0)` (per [`dokterbob/localdb#239`](https://github.com/dokterbob/localdb/issues/239)) on a target file for `120 ms` in a background thread; proves `retry_fs_op` retries `ERROR_SHARING_VIOLATION (32)` and completes the swap cleanly |
| `atomic_swap_rolls_back_on_step2_failure` | Simulates a failed second rename and verifies the prior target directory is restored from `.skilldeck-old-*` with zero data loss |
| `symlink_cycle_and_escape_rejected` | Places an ancestor symlink inside a skill folder; verifies `compute_skill_hash` and `materialize_copy` abort with `UnsupportedSymlink` instead of recursing to `ENAMETOOLONG` |
| `three_way_drift_blocks_silent_overwrite` | Exercises all 9 rows of the Part 2 §4 truth table; asserts `target_modified` and `conflict` return `BLOCKED_BY_POLICY` until explicitly resolved via `promote` or `revert` |
| `codex_toml_edit_preserves_comments_and_literal_paths` | Mutates a realistic `config.toml` containing comments and `[mcp_servers]`; verifies comments survive intact and `path` uses single-quoted `'C:\...\SKILL.md'` |
| `git_exclude_works_in_linked_worktree` | Creates a real temporary Git repo + `git worktree add`; verifies `git_exclude = 1` writes POSIX paths into `<git-common-dir>/info/exclude` inside the `# >>> skilldeck-managed` block and removes the block when empty |
| `adopt_deduplicates_identical_and_flags_divergent` | Places identical copies in two targets + one divergent copy of another skill; verifies automatic deduplication for identical copies and conflict reporting for divergent ones |

### 1.3 Security, Ingestion & Server Tests (`skilldeck-lint`, `skilldeck-server`)

| Test Case | What It Proves |
| :--- | :--- |
| `zip_slip_and_decompression_bomb_rejected` | Feeds a crafted `.zip` with `../../evil.txt`, a symlink entry, and a high-ratio zero-filled bomb; asserts immediate rejection via `enclosed_name()`, `is_symlink()`, and `Read::take()` cap |
| `root_skill_allowlist_strips_repo_scaffolding` | Ingests a mock repo with root `SKILL.md`, `scripts/`, `.git/`, and `node_modules/`; verifies only allowlisted files enter `staged/` |
| `unicode_bidi_tags_and_ansi_osc8_caught` | Tests Trojan Source bidi (`U+202E`), Unicode Tags (`U+E0001`), and OSC-8 terminal escape sequences; verifies `critical`/`high` findings and clean stripped CLI output |
| `prose_vs_script_false_positive_isolation` | Runs scanner on a docs skill mentioning `curl` and `.env` in `SKILL.md` (expects `clean`) vs. the same pattern inside `scripts/install.sh` (expects `critical`) |
| `fingerprint_baseline_suppresses_and_refires_on_edit` | Suppresses a finding via `scan_baselines`, confirms `risk_grade` drops, mutates the matched line, and confirms the finding immediately re-fires |
| `localhost_guard_blocks_dns_rebinding_and_csrf` | Sends requests to Axum `Router` via `tower::ServiceExt::oneshot`: rejects `Host: evil.com`, rejects `POST` with `Origin: https://evil.com` or `Sec-Fetch-Site: cross-site`, rejects missing `X-Skilldeck-Client: ui`, and accepts valid same-origin JSON requests |

## 2. Build & Single-Binary Packaging Workflow

### 2.1 Why `justfile` Instead of Running `pnpm` Inside `build.rs`
Running `pnpm build` from Cargo's `build.rs` breaks offline builds, slows `rust-analyzer`, and forces escape-hatch environment variables (as seen in [`rubbieKelvin/nativedoctor`](https://github.com/rubbieKelvin/nativedoctor)). Instead:
- Commit a tiny `web/dist/index.html` stub (or guard with `#[cfg(not(feature = "dev"))]`) so `cargo check` and `cargo test` succeed with **zero Node.js toolchain**.
- Orchestrate dev and release builds cleanly via a root `justfile`:

```makefile
# Local development: Vite HMR + Axum dev proxy
dev:
    pnpm --dir web dev & cargo run -p skilldeck-cli --features dev -- ui --no-open

# Full Rust + frontend verification
test:
    cargo test --workspace
    pnpm --dir web typecheck

# Single-binary Windows/Unix release build
release:
    pnpm --dir web install --frozen-lockfile
    pnpm --dir web build
    cargo build --release -p skilldeck-cli
```

### 2.2 Release Cargo Profile (`Cargo.toml`)
```toml
[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = "symbols"
# Keep default panic = "unwind" so Axum tower catch-panic middleware works cleanly
```
Expected release artifact on Windows (`x86_64-pc-windows-msvc`): a single self-contained `skilldeck.exe` (~8–12 MB including bundled SQLite and embedded `web/dist/`), zero runtime DLLs, zero installer required.

## 3. V1 Implementation Roadmap

Ordered strictly bottom-up so every milestone compiles, passes tests, and delivers usable functionality before the next layer begins:

| Milestone | Scope | Exit Criteria ("Done When") |
| :--- | :--- | :--- |
| **M0 — Workspace & Core (`skilldeck-core`)** | Cargo workspace scaffold, `SkillSlug`, lossless `SkillFrontmatter` + `AllowedTools`, Windows `norm_path`, `adapters.toml` + `config.toml` loader, `vault.db` + `rusqlite_migration`, `skilldeck.lock.json` | All `skilldeck-core` unit tests pass on Windows; `Migrations::validate()` green |
| **M1 — Sync & Git Engine (`skilldeck-sync`)** | `compute_skill_hash`, Windows sibling swap + Win32 retry loop, 3-way drift state machine, `adopt` deduplicator, `toml_edit` Codex toggle, worktree-safe `info/exclude`, `similar` diffs | Windows `share_mode(0)` retry test, linked worktree test, and 3-way drift table tests all pass |
| **M2 — Security & Linter (`skilldeck-lint` + Ingest)** | Hardened `git clone` & Zip-Slip-safe archive ingestion, quarantine staging, file-class `RegexSet` rules, Unicode/ANSI scanner, fingerprint baselines, budget meter, TF-IDF trigger overlap, portability linter | Zip-bomb, Unicode/OSC-8, prose-vs-script isolation, and baseline re-fire tests all pass |
| **M3 — CLI & End-to-End Parity (`skilldeck-cli`)** | Full `clap` command tree (`adopt`, `add`, `list`, `toggle`, `sync`, `diff`, `resolve`, `update`, `lint`, `profile`, `lock`, `remove`), `--json` envelopes, ANSI-safe output, exit codes `0`–`5` | Full real-world dogfooding on local Windows harnesses (`Claude Code`, `Claude Desktop Code tab`, `Codex CLI`, `Antigravity`) via CLI alone |
| **M4 — Local Server & REST API (`skilldeck-server`)** | Axum 0.8 router, `localhost_guard` middleware, `spawn_blocking` + `sync_lock` wiring, all `/api/v1/*` routes, `axum-frontend` + `rust-embed` integration, `skilldeck ui` browser launch | All API + `localhost_guard` DNS-rebinding/CSRF `oneshot` tests pass |
| **M5 — Unslop Webapp (`web/`) & Packaging** | Vite + React/Preact + Tailwind v4 + CodeMirror 6 `yamlFrontmatter`, unslop dark/light token system, all 4 V1 views (Matrix, Inspector/Editor, Quarantine Diff Gate, Workspaces/Adopt), `just release` single-binary build | Single `skilldeck.exe` launches in existing browser, adopts real local skills, edits `SKILL.md` cleanly, blocks/resolves drift, and passes `just test` |

## 4. Explicit V1 Non-Goals (Deferred to V2)
- Cloud account syncing (`claude.ai` Chat/Cowork ZIP bridge or API uploads)
- Always-on background file watcher daemon
- Local ML embedding models or Docker sandbox runtime execution
- Multi-user hosted server mode or non-loopback network binding
