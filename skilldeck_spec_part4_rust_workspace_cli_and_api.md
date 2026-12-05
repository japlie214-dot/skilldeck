# Skilldeck V1 Design Specification — Part 4: Rust Workspace Architecture, CLI & Local HTTP API

**Status:** Draft for Review  
**Depends On:** Parts 1–3 (`vault.db`, `adapters.toml`, `skilldeck.lock.json`, sync & quarantine engines)  
**Binary Model:** Single statically-linked Rust executable (`skilldeck.exe` / `skilldeck`) with embedded SPA assets

## 1. Verified Constraints & Open-Source Proof

| Verified Engineering Constraint | Evidence | Skilldeck Design Decision |
| :--- | :--- | :--- |
| Localhost servers without `Host`, `Origin`, or `Sec-Fetch-Site` validation are vulnerable to DNS rebinding and cross-site CSRF from browser tabs | [CISA Bulletin SB26-236](https://www.cisa.gov/news-events/bulletins/sb26-236), [`Tettu0530/nowaki/SECURITY.md`](https://github.com/Tettu0530/nowaki/blob/main/SECURITY.md) | Enforce a 3-layer Axum `localhost_guard` middleware: loopback bind, strict `Host` allowlist, and `Origin`/`Sec-Fetch-Site` + `X-Skilldeck-Client` gate on all mutating routes |
| `rusqlite::Connection` is `!Sync`, and blocking filesystem/SQLite calls starve Tokio's async executor | [`asupersync` / `rusqlite` bundled](https://github.com/Dicklesworthstone/asupersync), [`nitrox` `spawn_blocking`](https://github.com/KTBsomen/nitrox) | Compile SQLite via `rusqlite` (`features = ["bundled"]`) for zero external DLLs on Windows; offload all DB + filesystem ops via `tokio::task::spawn_blocking` with a `sync_lock` mutex |
| Single-binary Axum SPA serving needs API precedence, `index.html` fallback, `404` on missing `.js`/`.css`, and Vite HMR dev proxy | [`endoze/axum-frontend`](https://github.com/endoze/axum-frontend) | Use `axum 0.8` + `rust-embed 8` + `axum-frontend` (`embed_router::<Assets>()` in release, `--features dev` reverse proxy during frontend dev) |
| Unified and 3-way diffs for drift/update review need zero heavy C/libgit2 dependencies | [`mitsuhiko/similar`](https://github.com/mitsuhiko/similar) | Use `similar` v3 (dependency-free pure Rust Myers/Patience/Histogram + `udiff`) for both CLI `diff` and Webapp diff JSON payloads |

## 2. Cargo Workspace Layout & Crate Boundaries

Skilldeck is structured as a 5-crate Cargo workspace with strict one-way dependencies so core logic is testable without spinning up HTTP or CLI layers:

```text
skilldeck/
├── Cargo.toml                  # Workspace manifest (edition = "2024", resolver = "2")
├── crates/
│   ├── skilldeck-core/         # Domain types, frontmatter parser, SQLite repo, lockfile, adapters.toml
│   ├── skilldeck-lint/         # Security RegexSet engine, Unicode/ANSI sanitizer, budgets, TF-IDF overlap
│   ├── skilldeck-sync/         # Hashing, Windows swap engine, 3-way drift, adopt, toml_edit, git exclude, ingest
│   ├── skilldeck-server/       # Axum 0.8 REST API, localhost_guard middleware, rust-embed SPA router
│   └── skilldeck-cli/          # Binary entrypoint (`skilldeck`), clap CLI, --json envelopes, `ui` launcher
└── web/                        # Vite + Preact/React SPA (built to web/dist/, embedded by skilldeck-server)
```

### Dependency DAG & Vetted Crates

| Crate | Direct Internal Deps | Key External Crates |
| :--- | :--- | :--- |
| `skilldeck-core` | *(none)* | `rusqlite` (`bundled`), `rusqlite_migration`, `serde`, `serde_json`, `serde_yaml`, `toml`, `uuid` (`v7`), `time` (RFC 3339), `thiserror` |
| `skilldeck-lint` | `skilldeck-core` | `regex`, `sha2`, `strip-ansi-escapes` (or `distill-strip-ansi`) |
| `skilldeck-sync` | `skilldeck-core`, `skilldeck-lint` | `sha2`, `toml_edit`, `zip`, `flate2`, `tar`, `similar` (v3), `tempfile` |
| `skilldeck-server` | `skilldeck-core`, `skilldeck-lint`, `skilldeck-sync` | `axum` (`0.8`), `tokio`, `tower-http` (`limit`, `trace`), `rust-embed` (`8`), `axum-frontend` |
| `skilldeck-cli` | All workspace crates | `clap` (`4.5`, `derive`), `open` (`ShellExecuteW` browser tab launch), `tracing`, `tracing-subscriber` |

**No `libgit2` (`git2`)**: Invoking the system `git` binary with hardened `-c` flags (Part 3 §2.1) avoids OpenSSL/SSH/Windows Credential Manager build headaches and respects the user's existing Git auth setup.

## 3. CLI Surface, JSON Envelopes & Exit Codes

Every CLI command shares the same Rust service functions as the Webapp API. All output passes through `sanitize_terminal_text()` before printing.

### 3.1 Command Tree

| Command | Purpose | Key Flags |
| :--- | :--- | :--- |
| `skilldeck ui` | Start local server on `127.0.0.1` and open Webapp in existing browser | `--port <u16>`, `--no-open` |
| `skilldeck adopt` | Scan detected local targets, deduplicate identical skills, flag conflicts | `--project <path>`, `--yes`, `--json` |
| `skilldeck add <source>` | Fetch into quarantine, run security/lint scan, prompt to approve | `--ref <r>`, `--path <p>`, `--trust-local`, `--yes`, `--json` |
| `skilldeck list` | List vault skills with status, risk grade, budgets, and enabled targets | `--target <id>`, `--project <path>`, `--drifted`, `--json` |
| `skilldeck toggle <slug>` | Enable/disable a skill on a target (global or project) | `--target <id>`, `--project <path>`, `--on \| --off`, `--git-exclude`, `--json` |
| `skilldeck sync` | Reconcile all (or scoped) projections safely; never overwrites conflicts | `--project <path>`, `--target <id>`, `--dry-run`, `--json` |
| `skilldeck diff [slug]` | Show unified diff for drifted targets or staged quarantine updates | `--target <id>`, `--quarantine <id>`, `--json` |
| `skilldeck resolve <slug>` | Resolve a `target_modified` or `conflict` projection explicitly | `--target <id>`, `--promote \| --revert`, `--json` |
| `skilldeck update [slug]` | Fetch upstream changes into quarantine for diff review | `--all`, `--check-only`, `--json` |
| `skilldeck lint [slug]` | Run security preflight, budget meter, trigger overlap, and portability checks | `--target <id>`, `--fail-on <severity>`, `--json` |
| `skilldeck profile <subcmd>` | Manage & apply named skill loadouts (`list`, `create`, `apply`, `delete`) | `--project <path>`, `--target <id>`, `--json` |
| `skilldeck lock <subcmd>` | `export` or `install` from deterministic `skilldeck.lock.json` | `--project <path>`, `--dry-run`, `--json` |
| `skilldeck remove <slug>` | Remove projections and/or delete canonical skill from vault (with backup) | `--vault`, `--yes`, `--json` |

### 3.2 Non-Interactive `--json` Envelope & Exit Codes
When `--json` is passed (or stdout is non-TTY with explicit flags), every command emits a single structured JSON object on `stdout` (diagnostics/logs go strictly to `stderr`):

```json
{
  "ok": true,
  "exit_code": 0,
  "command": "sync",
  "data": { "pushed": 2, "removed": 0, "blocked_conflicts": 1 },
  "warnings": ["target 'cursor' also reads 'claude' and 'universal_agents' for slug 'caveman'"],
  "errors": []
}
```

| Exit Code | Constant | Meaning |
| :--- | :--- | :--- |
| `0` | `OK` | Command completed cleanly |
| `1` | `GENERAL_ERROR` | Unexpected I/O, SQLite, or internal error |
| `2` | `INVALID_ARGS` | Bad CLI flags, invalid `SKILLDECK_HOME`, or malformed slug |
| `3` | `NETWORK_OR_GIT` | Clone/fetch failure, auth error, or timeout |
| `4` | `NOT_FOUND` | Requested skill, target, project, or quarantine item does not exist |
| `5` | `BLOCKED_BY_POLICY` | Sync blocked by `target_modified`/`conflict` drift, or lint exceeded `--fail-on` severity |

## 4. Local HTTP Server Architecture & Security

### 4.1 Concurrency & Lifecycle
- **State struct**:
  ```rust
  #[derive(Clone)]
  pub struct AppState {
      pub home: PathBuf,
      pub db: Arc<std::sync::Mutex<rusqlite::Connection>>,
      pub sync_lock: Arc<tokio::sync::Mutex<()>>, // Serializes filesystem mutations
      pub bound_port: u16,
  }
  ```
- **Port binding**: Attempt `127.0.0.1:<config.server.port>` (default `3847`). If `AddrInUse` and `--port` was not explicitly passed, bind `127.0.0.1:0` to pick a free ephemeral port and log the actual URL.
- **Browser launch**: Call `open::that(format!("http://127.0.0.1:{port}"))` unless `--no-open` is passed, opening a normal tab in the user's running browser.
- **Graceful shutdown**: Listen for `Ctrl+C`; on exit, run `PRAGMA analysis_limit = 400; PRAGMA optimize;` on `vault.db`.

### 4.2 Three-Layer `localhost_guard` Middleware
Protects the local API against DNS rebinding and cross-site browser requests without requiring user login:

1. **Loopback-only bind**: Server exclusively binds `127.0.0.1`.
2. **Strict `Host` allowlist (every route, GET and POST)**: Reject with `403 Forbidden` unless the `Host` header exactly matches `127.0.0.1:<port>`, `localhost:<port>`, or `[::1]:<port>`.
3. **Mutating route CSRF gate (`POST`, `PUT`, `PATCH`, `DELETE` on `/api/*`)**:
   - Require `Content-Type: application/json` (`415 Unsupported Media Type` otherwise).
   - If `Origin` header is present, it must exactly match `http://127.0.0.1:<port>` or `http://localhost:<port>` (`403` otherwise).
   - If `Sec-Fetch-Site` header is present, it must equal `same-origin` or `none` (`403` otherwise).
   - Require custom header `X-Skilldeck-Client: ui` (forces CORS preflight; because Skilldeck sends **no** `Access-Control-Allow-Origin` header, cross-origin browser scripts cannot pass).
   - Cap JSON request bodies at `2 MiB` via `DefaultBodyLimit::max(2 * 1024 * 1024)`.

## 5. Local REST API Contract (`/api/v1`)

All endpoints return JSON envelopes (`{ "data": ... }` on `2xx`, `{ "error": { "code": "...", "message": "..." } }` on `4xx`/`5xx`).

### 5.1 System, Targets & Matrix

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/v1/health` | Version, `SKILLDECK_HOME`, `vault.db` status, quarantine badge count |
| `GET` | `/api/v1/targets` | Resolved local targets from `adapters.toml`, detection status, `also_reads_targets`, and current catalog char budget usage |
| `GET` | `/api/v1/matrix` | Full Target × Skill matrix (`?scope=global\|project&project_id=...`), including live `drift_state`, risk grades, overlap warnings, and budget totals |
| `POST` | `/api/v1/reconcile` | Trigger on-demand hash reconciliation across targets (updates `live_hash` and `drift_state` without mutating files) |

### 5.2 Skills & Inspector

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/v1/skills` | List canonical skills with metadata, source provenance, and counts |
| `GET` | `/api/v1/skills/:slug` | Full skill detail: frontmatter, file tree, projections, lint/security findings, trigger overlaps |
| `GET` | `/api/v1/skills/:slug/files/*rel_path` | Read UTF-8 content of a file inside `store/<slug>/` (path-traversal guarded) |
| `PUT` | `/api/v1/skills/:slug/files/*rel_path` | Save edits to `SKILL.md` or supporting files; recomputes `vault_hash`, re-runs lint/scan, marks synced projections `vault_ahead` |
| `POST` | `/api/v1/skills` | Scaffold a new blank skill (`name`, `description`, optional `scripts/`/`references/` dirs) |
| `DELETE` | `/api/v1/skills/:slug` | Remove skill from vault (and optionally materialized targets); creates safety backup first |

### 5.3 Projections, Sync & Drift Resolution

| Method | Path | Description |
| :--- | :--- | :--- |
| `PUT` | `/api/v1/projections` | Toggle `(skill_slug, target_id, scope, project_id)` -> `{ enabled, sync_mode, git_exclude }`, immediately reconciling that single projection unless blocked by drift |
| `POST` | `/api/v1/sync` | Materialize all safe pending/`vault_ahead` projections (`{ scope, project_id?, dry_run? }`); returns list of pushed, removed, and conflict-blocked items |
| `GET` | `/api/v1/projections/:id/diff` | Unified + side-by-side file diff (`similar`) between canonical vault and drifted target directory |
| `POST` | `/api/v1/projections/:id/resolve` | Resolve `target_modified` or `conflict` with `{ action: "promote" \| "revert" }` (backs up overwritten side first) |

### 5.4 Quarantine, Ingestion & Updates

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/v1/quarantine` | List all staged installs and pending upstream updates |
| `POST` | `/api/v1/quarantine/ingest` | Stage a source (`{ source_type, locator, ref?, skill_path? }`) into quarantine and run security/lint scan |
| `GET` | `/api/v1/quarantine/:id` | Full quarantine report: staged file tree, security findings, portability warnings, and (for updates) unified diff + token/finding deltas vs. vault |
| `POST` | `/api/v1/quarantine/:id/approve` | Promote staged skill into `store/<slug>/`, optionally accepting listed finding fingerprints into `scan_baselines` and enabling selected targets |
| `DELETE` | `/api/v1/quarantine/:id` | Reject and delete staged quarantine directory + DB row |
| `POST` | `/api/v1/updates/check` | Check Git-sourced skills for newer upstream commits and stage changed skills into quarantine |

### 5.5 Adoption, Projects, Profiles & Baselines

| Method | Path | Description |
| :--- | :--- | :--- |
| `POST` | `/api/v1/adopt/scan` | Crawl local targets and return adoptable skills grouped by byte-identical vs. divergent conflicts |
| `POST` | `/api/v1/adopt/apply` | Execute user-confirmed adoption selections into `store/` and `projections` |
| `GET` | `/api/v1/projects` | List registered local projects, Git common-dir status, and active profile |
| `POST` | `/api/v1/projects` | Register a local folder (`{ path }`), normalize Windows key, resolve `git_common_dir` |
| `DELETE` | `/api/v1/projects/:id` | Unregister project (does not delete repo files) |
| `GET` | `/api/v1/profiles` | List named skill loadouts |
| `POST` | `/api/v1/profiles` | Create or update a profile (`{ name, description, skill_slugs }`) |
| `POST` | `/api/v1/profiles/:id/apply` | Apply profile to `{ scope, project_id?, target_ids }` (previewable via `dry_run: true`) |
| `POST` | `/api/v1/baselines` | Suppress a specific finding fingerprint (`{ skill_slug, rule_id, fingerprint, reason }`) |
| `DELETE` | `/api/v1/baselines/:id` | Remove a suppressed finding baseline |
