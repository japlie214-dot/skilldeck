# Skilldeck V1 Design Specification — Part 1: Domain Model, Vault Layout & Persistence Schemas

**Status:** Draft for Review  
**Target Platform:** Local-first Windows (primary), macOS & Linux (secondary)  
**Scope:** Local coding harnesses only (`Claude Code`, `Claude Desktop Code tab`, `Codex CLI`, `Antigravity`, `Cursor`, `Gemini CLI`, and custom local adapters). Cloud-only surfaces (`claude.ai` Chat/Cowork) are explicitly out of scope.

## 1. Design Principles & Verified Constraints

Every schema and storage decision in Part 1 is constrained by verified behavior in open-source skill managers and local agent runtimes:

| Verified Finding | Evidence | Architectural Consequence in Skilldeck |
| :--- | :--- | :--- |
| Windows NTFS junctions/symlinks break skill discovery and `/` command menus | [`anthropics/claude-code#68318`](https://github.com/anthropics/claude-code/issues/68318), [`openai/codex#8400`](https://github.com/openai/codex/issues/8400) | Materialized real directories (`copy`) are the Windows default; `sync_mode` is persisted per projection so updates never flip modes ([`vercel-labs/skills#1199`](https://github.com/vercel-labs/skills/issues/1199)) |
| `allowed-tools` appears in three conflicting YAML formats in real skills | [agentskills.io](https://www.google.com/search?q=https%3A%2F%2Fagentskills.io%2Fspecification), [`anthropics/claude-code#19114`](https://github.com/anthropics/claude-code/issues/19114) | Rust frontmatter parser accepts space-delimited string, comma-delimited string, and YAML array via an untagged enum without failing or losing syntax |
| Codex CLI retired `.codex/skills` in favor of `.agents/skills` | [openai/codex#22590](https://www.google.com/search?q=https%3A%2F%2Fgithub.com%2Fopenai%2Fcodex%2Fissues%2F22590), [Codex Docs](https://www.google.com/search?q=https%3A%2F%2Fdevelopers.openai.com%2Fcodex%2Fllms-full.txt) | Universal `.agents/skills` is a first-class target; Codex config toggles live separately in `$CODEX_HOME/config.toml` |
| Deriving global path from project `.agents/skills` breaks Antigravity | [`vercel-labs/skills#1372`](https://github.com/vercel-labs/skills/issues/1372) | `global_dir` and `project_dir` are declared independently on every adapter |
| Local harnesses share and overlap skill directories | [AIPM Paths Guide](https://www.aipm-registry.com/guides/where-are-claude-skills-stored), [`laststance/skills-desktop`](https://www.typingmind.com/skills/laststance-skills-cli-sync) | Matrix columns represent canonical **Filesystem Targets**, not individual app names, with explicit `also_reads_targets` overlap metadata |
| Root-level `SKILL.md` repos can dump thousands of unrelated files | [`vercel-labs/skills/src/blob.ts`](https://github.com/vercel-labs/skills/blob/main/src/blob.ts) | Root-skill installs enforce a strict file/directory allowlist by default |
| Lockfiles with timestamps or unsorted keys cause Git merge conflicts | [`vercel-labs/skills/src/local-lock.ts`](https://github.com/vercel-labs/skills/blob/main/src/local-lock.ts) | `skilldeck.lock.json` is timestamp-free and serialized via Rust `BTreeMap` |

## 2. Canonical Vault Directory Layout

All Skilldeck state lives under a single user-owned root:

- **Default path:** `%USERPROFILE%\.skilldeck\` (Windows) / `~/.skilldeck/` (macOS, Linux)
- **Override:** `SKILLDECK_HOME` environment variable (must be an absolute path; relative paths are rejected with exit code `2`)

Using `%USERPROFILE%\.skilldeck\` instead of `%LOCALAPPDATA%\skilldeck\` on Windows keeps path prefixes short, reducing the risk of hitting legacy `MAX_PATH` (260-character) limits inside nested `scripts/` or `references/` folders.

```text
~/.skilldeck/
├── config.toml              # Global user settings (default sync_mode, server port, budgets)
├── adapters.toml            # User overrides & custom local harness definitions
├── vault.db                 # SQLite WAL database (index, projections, profiles, baselines)
├── vault.db-wal             # SQLite write-ahead log (managed by SQLite)
├── vault.db-shm             # SQLite shared-memory index (managed by SQLite)
├── store/                   # Canonical single source of truth (one directory per skill)
│   └── <slug>/
│       ├── SKILL.md         # Required YAML frontmatter + Markdown instructions
│       ├── scripts/         # Optional executable scripts
│       ├── references/      # Optional progressive-disclosure docs
│       ├── assets/          # Optional templates and static assets
│       └── agents/          # Optional harness sidecars (e.g., openai.yaml)
├── quarantine/              # Untrusted staged installs awaiting user approval
│   └── <staging-uuid>/
├── rules/                   # User-editable static security & lint rule packs (TOML/YAML)
└── backups/                 # Pre-overwrite safety snapshots (auto-pruned, keep last 10)
```

### Root-Skill Allowlist Rule
When ingesting a skill whose `SKILL.md` resides at the root of a repository (rather than a dedicated subdirectory such as `skills/my-skill/SKILL.md`), Skilldeck copies **only**:
- `SKILL.md` (case-insensitive match normalized to `SKILL.md`)
- `scripts/`
- `references/`
- `assets/`
- `agents/`
- `LICENSE` / `LICENSE.md` (optional, if present)

Repository scaffolding (`.git/`, `.github/`, `node_modules/`, `target/`, `tests/`, `README.md`) is excluded unless the user explicitly overrides the allowlist during quarantine review.

## 3. Core Rust Domain Model & Invariants

### 3.1 `SkillSlug` Validation
Follows the [Agent Skills Specification](https://www.google.com/search?q=https%3A%2F%2Fagentskills.io%2Fspecification) plus Windows NTFS safety rules:

| Rule | Strict Mode (New / Remote) | Lenient Mode (Adopted Local) |
| :--- | :--- | :--- |
| Length | `1..=64` ASCII/Unicode chars | Warn if `> 64`, still adopt |
| Character set | Lowercase alphanumeric + `-` (`^[a-z0-9]+(-[a-z0-9]+)*$`) | Warn on uppercase/underscores; sanitize vault folder slug while preserving `display_name` |
| Folder match | Frontmatter `name` matches folder name | Warn on mismatch, still adopt |
| Windows reserved names | Reject `con`, `prn`, `aux`, `nul`, `com1`..`com9`, `lpt1`..`lpt9` (hard error on all OSes for portability) | Hard error (must rename slug during adoption) |
| Path traversal / control chars | Reject `/`, `\`, `..`, NUL, ANSI/OSC escapes | Hard error / strip control bytes |

### 3.2 Frontmatter Extraction & Lossless Rust Types
Before YAML parsing, Skilldeck strips an optional UTF-8 BOM (`\u{FEFF}`) and normalizes `\r\n` to `\n` so Windows-edited `SKILL.md` files never fail delimiter detection (`---\n`).

```rust
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Handles all three real-world `allowed-tools` syntaxes:
/// 1. Space-separated string (agentskills.io spec): "Read Grep Bash"
/// 2. Comma-separated string (Claude legacy): "Read,Write,Bash(git:*)"
/// 3. Native YAML sequence (Claude Code v2.1+): ["Read", "Bash(git log:*)"]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AllowedTools {
    List(Vec<String>),
    Delimited(String),
}

impl AllowedTools {
    /// Splits into normalized tool tokens without breaking parenthesized scopes like `Bash(git log:*)`.
    pub fn normalized_tokens(&self) -> Vec<String> {
        match self {
            Self::List(items) => items.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            Self::Delimited(raw) => split_respecting_parens(raw),
        }
    }
}

/// Lossless frontmatter model. Standard `agentskills.io` fields are strongly typed;
/// all harness-specific extensions (Claude `context`, `hooks`, `disable-model-invocation`,
/// `when_to_use`, `paths`, `effort`, etc.) round-trip intact via `extra`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<String>,
    #[serde(rename = "allowed-tools", default, skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<AllowedTools>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}
```

**Validation boundaries**:
- `description`: Must be non-empty; warn if `> 1024` chars (hard cap in [agentskills.io](https://www.google.com/search?q=https%3A%2F%2Fagentskills.io%2Fspecification)).
- `compatibility`: Warn if `> 500` chars.
- `SKILL.md` body: Compute fast local token estimate; warn if `> 5000` tokens (progressive-disclosure recommendation in [adding-skills-support](https://www.google.com/search?q=https%3A%2F%2Fagentskills.io%2Fclient-implementation%2Fadding-skills-support)).

### 3.3 Filesystem Targets vs. Harnesses
Skilldeck separates **Harnesses** (e.g., `claude-code`, `claude-desktop-code`, `codex`, `cursor`) from **Targets** (canonical filesystem roots). A single `Target` can serve multiple harnesses (e.g., `claude` serves both Claude Code and Claude Desktop's Code tab because both read `%USERPROFILE%\.claude\skills\`).

Each `Target` has:
- An immutable `id` (never changed when upstream renames a CLI, preserving persisted toggles and SQLite foreign keys).
- Independent `global_dir` and `project_dir` templates.
- `ignored_subdirs` (directories owned by external systems that Skilldeck must never modify or adopt, such as `synced` inside `~/.claude/skills/` and `.system` inside Codex's skills root).
- `also_reads_targets` (other target IDs that a harness reads simultaneously, powering duplicate-load warnings in the Matrix UI).

### 3.4 Windows Path Normalization Contract
NTFS is case-insensitive, accepts both `/` and `\`, and `std::fs::canonicalize` prepends `\\?\` verbatim prefixes on Windows. Every filesystem path stored in `vault.db` persists two columns:
- `display_path`: Original human-readable native path (`D:\Projects\my-app`).
- `norm_path`: Canonical comparison key—strip `\\?\` (and `\\?\UNC\` -> `//`), convert `\` to `/`, strip trailing `/` (except drive root), and lowercase ASCII on Windows (`d:/projects/my-app`). All `UNIQUE` constraints and lookups operate on `norm_path`.

## 4. SQLite Schema (`vault.db`)

### 4.1 Connection Pragmas & Migrations
- **Migration engine:** [`rusqlite_migration`](https://crates.io/crates/rusqlite_migration/dependencies) using SQLite's built-in `PRAGMA user_version` (zero extra metadata tables, atomic upgrades, and `Migrations::validate()` in unit tests).
- **On connection open** (applied outside migration transactions):
  ```sql
  PRAGMA journal_mode = WAL;
  PRAGMA synchronous = NORMAL;
  PRAGMA foreign_keys = ON;
  PRAGMA busy_timeout = 5000;
  ```
- **On clean shutdown** (per [Clément Joly's SQLite pragma guidance](https://cj.rs/tags/sqlite/)):
  ```sql
  PRAGMA analysis_limit = 400;
  PRAGMA optimize;
  ```

### 4.2 Migration 1 — Core DDL

```sql
-- Canonical skills stored in ~/.skilldeck/store/<slug>/
CREATE TABLE skills (
    slug                TEXT PRIMARY KEY,
    display_name        TEXT NOT NULL,
    description         TEXT NOT NULL,
    description_chars   INTEGER NOT NULL,
    body_tokens_est     INTEGER NOT NULL,
    frontmatter_json    TEXT NOT NULL,          -- Serialized SkillFrontmatter (lossless)
    has_scripts         INTEGER NOT NULL DEFAULT 0 CHECK (has_scripts IN (0, 1)),
    has_openai_yaml     INTEGER NOT NULL DEFAULT 0 CHECK (has_openai_yaml IN (0, 1)),
    source_type         TEXT NOT NULL CHECK (source_type IN ('local', 'github', 'git', 'archive', 'adopted')),
    source_locator      TEXT,                   -- e.g. 'owner/repo' or original local path
    source_url          TEXT,
    source_ref          TEXT,                   -- branch or tag
    source_commit       TEXT,                   -- pinned 40-char git SHA
    source_skill_path   TEXT,                   -- e.g. 'skills/pdf/SKILL.md' in multi-skill repo
    vault_hash          TEXT NOT NULL,          -- 'sha256:<hex>' over sorted relative POSIX paths + bytes
    lint_status         TEXT NOT NULL CHECK (lint_status IN ('clean', 'warn', 'error')),
    risk_grade          TEXT NOT NULL CHECK (risk_grade IN ('clean', 'low', 'medium', 'high', 'critical')),
    created_at          TEXT NOT NULL,          -- RFC 3339 UTC
    updated_at          TEXT NOT NULL           -- RFC 3339 UTC
);

-- Named skill loadouts (applicable globally or bound to a project)
CREATE TABLE profiles (
    id                  TEXT PRIMARY KEY,       -- UUIDv7
    name                TEXT NOT NULL UNIQUE,
    description         TEXT NOT NULL DEFAULT '',
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

CREATE TABLE profile_skills (
    profile_id          TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    PRIMARY KEY (profile_id, skill_slug)
);

-- Registered local project repositories
CREATE TABLE projects (
    id                  TEXT PRIMARY KEY,       -- UUIDv7
    name                TEXT NOT NULL,
    display_path        TEXT NOT NULL,
    norm_path           TEXT NOT NULL UNIQUE,   -- Lowercase forward-slash key on Windows
    git_common_dir      TEXT,                   -- Resolved via `git rev-parse --git-common-dir`
    active_profile_id   TEXT REFERENCES profiles(id) ON DELETE SET NULL,
    created_at          TEXT NOT NULL
);

-- Core Matrix table: binds a canonical skill to a filesystem target (global or project-scoped)
CREATE TABLE projections (
    id                  TEXT PRIMARY KEY,       -- UUIDv7
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    target_id           TEXT NOT NULL,          -- Immutable ID from adapters.toml
    scope               TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id          TEXT REFERENCES projects(id) ON DELETE CASCADE,
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    sync_mode           TEXT NOT NULL CHECK (sync_mode IN ('copy', 'symlink', 'codex_config')),
    git_exclude         INTEGER NOT NULL DEFAULT 0 CHECK (git_exclude IN (0, 1)),
    last_synced_hash    TEXT,                   -- Hash at last successful sync
    live_hash           TEXT,                   -- Last observed hash on target disk
    drift_state         TEXT NOT NULL DEFAULT 'pending'
                        CHECK (drift_state IN (
                            'synced',
                            'pending',
                            'vault_ahead',
                            'target_modified',
                            'conflict',
                            'missing'
                        )),
    last_synced_at      TEXT,
    CHECK (
        (scope = 'global'  AND project_id IS NULL AND git_exclude = 0) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

-- SQLite treats NULLs as distinct in standard UNIQUE constraints;
-- enforce true uniqueness with two partial unique indexes.
CREATE UNIQUE INDEX idx_projections_global_unique
    ON projections(skill_slug, target_id)
    WHERE scope = 'global';

CREATE UNIQUE INDEX idx_projections_project_unique
    ON projections(skill_slug, target_id, project_id)
    WHERE scope = 'project';

CREATE INDEX idx_projections_target ON projections(target_id, scope, project_id);
CREATE INDEX idx_projections_drift  ON projections(drift_state);

-- Fingerprint-based baseline suppressions for security/lint findings (NVIDIA SkillSpector pattern)
CREATE TABLE scan_baselines (
    id                  TEXT PRIMARY KEY,       -- UUIDv7
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    rule_id             TEXT NOT NULL,
    fingerprint         TEXT NOT NULL,          -- SHA-256(rule_id + rel_path + normalized_snippet)
    reason              TEXT NOT NULL DEFAULT '',
    accepted_at         TEXT NOT NULL,
    UNIQUE (skill_slug, rule_id, fingerprint)
);

-- Untrusted skills staged in ~/.skilldeck/quarantine/<id>/ awaiting user approval
CREATE TABLE quarantine_items (
    id                  TEXT PRIMARY KEY,       -- UUIDv7 matching quarantine/<id>/ folder name
    proposed_slug       TEXT NOT NULL,
    source_type         TEXT NOT NULL CHECK (source_type IN ('github', 'git', 'local', 'archive')),
    source_locator      TEXT NOT NULL,
    source_url          TEXT,
    source_ref          TEXT,
    source_commit       TEXT,
    source_skill_path   TEXT,
    staged_hash         TEXT NOT NULL,
    scan_report_json    TEXT NOT NULL,
    risk_grade          TEXT NOT NULL CHECK (risk_grade IN ('clean', 'low', 'medium', 'high', 'critical')),
    replaces_slug       TEXT REFERENCES skills(slug) ON DELETE SET NULL, -- Non-null for update reviews
    created_at          TEXT NOT NULL
);

-- Audit log for destructive or sync operations (bounded retention, last 500 rows)
CREATE TABLE activity_log (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    action              TEXT NOT NULL,          -- 'sync', 'adopt', 'approve', 'promote', 'revert', 'remove'
    skill_slug          TEXT,
    target_id           TEXT,
    summary             TEXT NOT NULL,
    created_at          TEXT NOT NULL
);
```

## 5. Deterministic Lockfile (`skilldeck.lock.json`)

Used at the project root (`<repo>/skilldeck.lock.json`) for reproducible team syncing, or exported from the global vault for machine migration. Modeled on [`vercel-labs/skills/src/local-lock.ts`](https://github.com/vercel-labs/skills/blob/main/src/local-lock.ts) with three upgrades: persisted `sync_mode`, pinned `commit` SHA, and `targets` list.

### Format & Merge Rules
- **Zero timestamps**: Omitting `updatedAt`/`installedAt` ensures re-running sync produces zero dirty diffs.
- **Alphabetical serialization**: `skills` is a Rust `BTreeMap<String, LockEntry>` and `targets` is a `BTreeSet<String>`, so two branches adding different skills merge cleanly in Git.
- **Personal-skill exclusion**: Project projections with `git_exclude = 1` (written to `<git-common-dir>/info/exclude`) are **never** written to the committed `skilldeck.lock.json`.

```json
{
  "version": 1,
  "skills": {
    "caveman": {
      "source_type": "github",
      "source": "JuliusBrussee/caveman",
      "ref": "main",
      "commit": "a1b2c3d4e5f6789012345678901234567890abcd",
      "skill_path": "SKILL.md",
      "computed_hash": "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      "sync_mode": "copy",
      "targets": [
        "claude",
        "universal_agents"
      ]
    }
  }
}
```

| Field | Required | Description |
| :--- | :--- | :--- |
| `version` | Yes | Integer schema version (`1`) |
| `source_type` | Yes | `github`, `git`, `local`, or `archive` |
| `source` | Yes | Canonical locator (`owner/repo`, Git URL, or repo-relative path for `local`) |
| `ref` | No | Requested branch or tag (`main`, `v1.2.0`) |
| `commit` | No | Pinned 40-char Git commit SHA for exact reproducibility |
| `skill_path` | No | Repo-relative path to `SKILL.md` (omitted when `source_type == "local"`) |
| `computed_hash` | Yes | Deterministic `sha256:<hex>` of all files sorted by relative POSIX path |
| `sync_mode` | Yes | `copy`, `symlink`, or `codex_config` (preserved across updates) |
| `targets` | Yes | Sorted list of immutable target IDs from `adapters.toml` |

## 6. Local Harness Adapter Registry (`adapters.toml`)

Built-in adapters are compiled into the Skilldeck binary and deep-merged by `id` with `~/.skilldeck/adapters.toml`. Users can override any path (for example, pointing Antigravity to a custom directory) or append new local harnesses without recompiling.

```toml
version = 1

[[targets]]
id = "claude"
label = "Claude Code / Desktop (Code)"
harnesses = ["claude-code", "claude-desktop-code"]
env_root = "CLAUDE_CONFIG_DIR"        # Replaces ~/.claude when set to an absolute path
global_dir = "~/.claude/skills"
project_dir = ".claude/skills"
ignored_subdirs = ["synced"]          # One-way claude.ai cloud sync; read-only, never modify
detect_paths = ["~/.claude"]
supports_hot_reload = false
strict_folder_name = false

[[targets]]
id = "universal_agents"
label = "Universal (.agents/skills)"
harnesses = ["codex", "cursor", "gemini-cli"]
global_dir = "~/.agents/skills"
project_dir = ".agents/skills"
ignored_subdirs = [".system"]         # Bundled Codex system skills cache
detect_paths = ["~/.codex", "~/.agents", "~/.gemini"]
supports_hot_reload = false
strict_folder_name = false
# Optional Codex-specific config toggle and catalog ceiling metadata
codex_config_env = "CODEX_HOME"
codex_config_path = "~/.codex/config.toml"
index_char_budget = 8000              # Codex default 2% / 8,000-char skill catalog limit

[[targets]]
id = "antigravity"
label = "Antigravity"
harnesses = ["antigravity-cli", "antigravity-ide"]
global_dir = "~/.gemini/config/skills"
fallback_global_dirs = [
    "~/.gemini/antigravity/skills",
    "~/.gemini/antigravity/global_skills"
]
project_dir = ".agents/skills"        # Shares project dir with universal_agents
detect_paths = ["~/.gemini/antigravity", "~/.gemini/config"]
supports_hot_reload = false
strict_folder_name = false

[[targets]]
id = "cursor"
label = "Cursor"
harnesses = ["cursor"]
global_dir = "~/.cursor/skills"
project_dir = ".cursor/skills"
also_reads_targets = ["universal_agents", "claude"]
detect_paths = ["~/.cursor"]
supports_hot_reload = false
strict_folder_name = true             # Cursor expects frontmatter `name` == folder name

[[targets]]
id = "gemini_cli"
label = "Gemini CLI"
harnesses = ["gemini-cli"]
global_dir = "~/.gemini/skills"
project_dir = ".gemini/skills"
also_reads_targets = ["universal_agents"]
detect_paths = ["~/.gemini"]
supports_hot_reload = false
strict_folder_name = false
```

### Target Resolution Precedence
1. User override in `~/.skilldeck/adapters.toml` for matching `id`.
2. Environment root (`env_root`, e.g., `CLAUDE_CONFIG_DIR`) if set to an existing or valid absolute path.
3. Primary `global_dir` if it exists or its parent `detect_paths` exist.
4. First existing path in `fallback_global_dirs` (handling older Windows Antigravity installs automatically).

## 7. Global Configuration (`config.toml`)

```toml
version = 1

[sync]
default_mode_windows = "copy"         # Never symlink/junction by default on Windows
default_mode_unix = "copy"            # Opt-in "symlink" supported on macOS/Linux
max_backups = 10

[server]
bind_host = "127.0.0.1"               # Loopback only
port = 3847
open_browser = true

[budgets]
warn_description_chars = 1024
warn_body_tokens = 5000
warn_total_index_chars = 8000         # Matches Codex default catalog ceiling

[ingest]
max_bytes = 104857600                 # 100 MiB hard cap (NVIDIA SkillSpector pattern)
max_files = 10000
```
