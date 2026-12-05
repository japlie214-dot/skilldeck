# Skilldeck V1 Design Specification — Part 2: Sync, Drift Reconciliation & Git Hygiene Engine

**Status:** Draft for Review  
**Depends On:** Part 1 (`vault.db`, `adapters.toml`, `skilldeck.lock.json`, `drift_state` & `sync_mode` contracts)  
**Execution Model:** Pull-on-demand reconciliation (no always-on background file watcher daemon)

## 1. Verified Constraints & Open-Source Proof

Every algorithm in Part 2 is designed around real Windows filesystem bugs and harness quirks verified in open-source repositories:

| Verified Failure Mode | Evidence | Skilldeck Mitigation |
| :--- | :--- | :--- |
| Windows antivirus/Defender locks newly written directories during `rename`, raising `ERROR_ACCESS_DENIED (5)`, `ERROR_SHARING_VIOLATION (32)`, `ERROR_LOCK_VIOLATION (33)`, or `ERROR_OPEN_FAILED (110)` | [`astral-sh/uv#20567`](https://github.com/astral-sh/uv/issues/20567), [`astral-sh/uv#15108`](https://github.com/astral-sh/uv/issues/15108), [`astral-sh/uv#1491`](https://github.com/astral-sh/uv/issues/1491) | Stage on the same NTFS volume (never `%TEMP%`) and wrap directory swaps/removals in a bounded retry loop targeting Win32 codes `[5, 32, 33, 110]` |
| Dereferencing symlinks during recursive copy triggers infinite `ENAMETOOLONG` recursion on ancestor links | [`vercel-labs/skills#1396`](https://github.com/vercel-labs/skills/issues/1396) | Inspect every entry with `std::fs::symlink_metadata`; reject symlink cycles and links escaping the skill root |
| Codex CLI `[[skills.config]]` fails when `path` points to a folder instead of `SKILL.md`, ignores `./.codex/config.toml` on Windows, and stays path-scoped | [`openai/codex#51044`](https://github.com/openai/codex/issues/51044), [`openai/codex#29846`](https://github.com/openai/codex/issues/29846), [`openai/codex#23987`](https://github.com/openai/codex/issues/23987) | Default `copy` mode disables skills by removing the materialized copy cleanly; `codex_config` mode writes literal-quoted `SKILL.md` paths only into user-level `$CODEX_HOME/config.toml` via `toml_edit` |
| Assuming `.git` is a directory breaks `.git/info/exclude` in linked Git worktrees and submodules | [`Graphify-Labs/graphify#1810`](https://github.com/Graphify-Labs/graphify/issues/1810) | Resolve `<git-common-dir>` (`git rev-parse --git-common-dir` + pure-Rust `.git` file fallback) before editing `info/exclude` |
| Serializing `config.toml` via `serde` wipes user comments and formatting | [`toml_edit` Docs](https://docs.rs/toml_edit/latest/toml_edit/struct.ArrayOfTables.html) | Use `toml_edit::DocumentMut` to mutate only Skilldeck-managed `[[skills.config]]` entries in place |

## 2. Deterministic Folder Hashing (`compute_skill_hash`)

All drift detection, `adopt` deduplication, and `skilldeck.lock.json` verification depend on a single cross-platform SHA-256 function.

### 2.1 Canonicalization & Exclusion Rules
- **Excluded OS junk**: Skip `.DS_Store`, `Thumbs.db`, `desktop.ini`, `.git/`, and any `.skilldeck-tmp-*` / `.skilldeck-old-*` staging directories.
- **Cross-platform neutrality**: Exclude file mtimes, ownership, and POSIX permission bits (`0o755` vs `0o644`) so hashes remain identical across Windows, macOS, and Linux.
- **Symlink policy**: Use `std::fs::symlink_metadata` (never follow blindly). Any symlink inside a skill folder is rejected during hashing/copying with a clear `SkillError::UnsupportedSymlink` unless its canonicalized target stays strictly inside the skill root and does not form a cycle.
- **Framing against boundary collisions**: Sort all relative paths lexicographically in UTF-8 POSIX form (`scripts/run.py`, never `scripts\run.py`), then feed length-prefixed records into SHA-256:

```rust
use sha2::{Digest, Sha256};

pub fn compute_skill_hash(skill_root: &Path) -> Result<String, SkillError> {
    let mut entries = collect_regular_files_sorted(skill_root)?; // rejects cycles & escapes
    let mut hasher = Sha256::new();
    hasher.update(b"skilldeck-tree-v1\0");

    for (rel_posix_path, abs_path) in entries {
        let bytes = std::fs::read(&abs_path)?;
        hasher.update((rel_posix_path.len() as u64).to_le_bytes());
        hasher.update(rel_posix_path.as_bytes());
        hasher.update(b"\0");
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }

    Ok(format!("sha256:{:x}", hasher.finalize()))
}
```

## 3. Windows-Safe Materialized Copy & Atomic Swap Engine

Because `std::fs::rename(staging, dest)` fails on Windows when `dest` already exists—and fails across volumes (`C:` to `D:`) with `EXDEV`—Skilldeck uses a **same-volume sibling staging swap** with rollback and antivirus retry.

### 3.1 Win32 Transient-Lock Retry Wrapper
Modeled on [`astral-sh/uv`](https://github.com/astral-sh/uv/issues/20567), transient Windows file locks are retried with bounded exponential backoff (up to 6 attempts: `25ms`, `50ms`, `100ms`, `200ms`, `400ms`, `800ms` — ~1.57s max):

```rust
#[cfg(windows)]
const RETRYABLE_WIN32_ERRORS: &[i32] = &[
    5,   // ERROR_ACCESS_DENIED (Defender / AV scan lock)
    32,  // ERROR_SHARING_VIOLATION
    33,  // ERROR_LOCK_VIOLATION
    110, // ERROR_OPEN_FAILED
];

pub fn retry_fs_op<T, F: FnMut() -> std::io::Result<T>>(mut op: F) -> std::io::Result<T> {
    let mut delay_ms = 25u64;
    for attempt in 0..6 {
        match op() {
            Ok(val) => return Ok(val),
            Err(err) if is_retryable(&err) && attempt < 5 => {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                delay_ms *= 2;
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!()
}
```

### 3.2 Two-Phase Swap Algorithm (`materialize_copy`)
Given `src = ~/.skilldeck/store/<slug>` and `dest = <target_root>/<slug>`:

1. **Ensure parent exists**: `create_dir_all(<target_root>)`.
2. **Extended-length path guard (Windows)**: If any destination path exceeds 240 UTF-16 code units, convert to verbatim `\\?\` prefix via a dedicated helper before calling `std::fs`.
3. **Stage on same volume**: Copy `src` into sibling `<target_root>/.skilldeck-tmp-<uuid>/`, respecting the root-skill allowlist and symlink cycle guard. Verify `compute_skill_hash(tmp) == vault_hash`.
4. **Backup on overwrite (if replacing modified target)**: If `dest` exists and `drift_state` is `target_modified` or `conflict` (user explicitly chose `push` / `revert`), copy `dest` to `~/.skilldeck/backups/<utc-ts>-<slug>/` and prune backups older than `config.sync.max_backups`.
5. **Swap with rollback**:
   - If `dest` exists: `retry_fs_op(|| rename(&dest, &old_dir))` where `old_dir = <target_root>/.skilldeck-old-<uuid>`.
   - `retry_fs_op(|| rename(&tmp_dir, &dest))`.
   - If step 2 fails and `old_dir` exists: immediately attempt `retry_fs_op(|| rename(&old_dir, &dest))` to restore the prior state, remove `tmp_dir`, and return the error.
6. **Cleanup**: Best-effort `retry_fs_op(|| remove_dir_all(&old_dir))`. Any leftover `.skilldeck-tmp-*` or `.skilldeck-old-*` directories from a hard crash are swept automatically at the start of the next `reconcile` pass.

### 3.3 Opt-In Symlink Mode (macOS / Linux Only)
When `sync_mode == "symlink"` on Unix:
- Verify `canonicalize(target_root)` is not an ancestor or alias of `~/.skilldeck/store/<slug>` (preventing self-deletion, per [`vercel-labs/skills/src/installer.ts`](https://github.com/vercel-labs/add-skill/blob/main/src/installer.ts)).
- Create a symlink atomically by creating `.skilldeck-tmp-<uuid>` symlink and renaming over `dest`.
- On Windows, requesting `sync_mode = "symlink"` prints an explicit compatibility warning referencing Claude Desktop (`#68318`) and Codex (`#8400`) and requires `--force-symlink` (blocked by default in the UI).

## 4. Three-Way Drift Reconciliation State Machine

Skilldeck never runs a background file watcher. Reconciliation runs **on demand** (on CLI `sync`/`diff`/`status`, on Webapp open, and on manual Refresh). For each projection row in `vault.db`, Skilldeck compares three hashes:
- `V` = live `compute_skill_hash(~/.skilldeck/store/<slug>)`
- `L` = `projections.last_synced_hash` (from `vault.db`)
- `T` = live `compute_skill_hash(<target_root>/<slug>)` (or `None` if directory is absent)

| `enabled` | `T` (Live Target) | Condition | Resulting `drift_state` | Safe Auto-Action on `sync` |
| :--- | :--- | :--- | :--- | :--- |
| `1` | `None` | `L` is `None` | `pending` | Materialize `V -> T`, set `L = V` |
| `1` | `None` | `L` is `Some(_)` | `missing` | Re-materialize `V -> T` (or prompt if `--strict`) |
| `1` | `Some(T)` | `V == L && T == L` | `synced` | No-op |
| `1` | `Some(T)` | `V != L && T == L` | `vault_ahead` | Auto-push `V -> T`, set `L = V` |
| `1` | `Some(T)` | `V == L && T != L` | `target_modified` | **Block auto-overwrite.** User chooses `promote (T -> V)` or `revert (V -> T)` |
| `1` | `Some(T)` | `V != L && T != L` | `conflict` | **Block auto-overwrite.** Show side-by-side diff; user chooses `promote`, `revert`, or manual edit |
| `0` | `Some(T)` | `T == L` (or `L` is `None`) | `pending` | Remove `T` cleanly (vault copy remains intact) |
| `0` | `Some(T)` | `T != L` | `target_modified` | **Block auto-delete.** Warn user target has unsaved edits before removing |
| `0` | `None` | — | `synced` | No-op |

**Guarantee**: Skilldeck **never silently destroys user edits** made inside an agent directory. `target_modified` and `conflict` always require explicit user resolution (`promote` backs up the vault copy first; `revert` backs up the target copy first).

## 5. The `adopt` Scanner & Deduplication Flow

When a user runs `skilldeck adopt` (or opens Skilldeck for the first time), it crawls all detected global targets (and any registered project roots):

1. **Safe crawl**: Iterate direct child directories of each target root, skipping `ignored_subdirs` (such as `~/.claude/skills/synced` and `~/.agents/skills/.system`) and `.skilldeck-*` temp dirs.
2. **Parse & hash**: For each child containing `SKILL.md`, run lenient frontmatter parsing (Part 1 §3.1) and `compute_skill_hash`.
3. **Group by slug & hash**:
   - **Single copy or byte-identical copies across multiple targets**: Auto-import once into `~/.skilldeck/store/<slug>/`, create `projections` rows for each target where it was found with `last_synced_hash = vault_hash` and `drift_state = 'synced'`, and mark `source_type = 'adopted'`.
   - **Divergent copies (same slug, different hashes across targets)**: Do **not** guess a winner. Flag as an adoption conflict showing file diffs, modification times, and token counts per target so the user picks the canonical version (or renames one copy to a new slug).
4. **Overlap awareness**: If a skill exists in `~/.claude/skills/foo` and `~/.agents/skills/foo`, flag that `cursor` reads both targets and will see duplicates if both remain enabled.

## 6. Codex `config.toml` Format-Preserving Integration

When a user explicitly chooses `sync_mode = "codex_config"` (useful for toggling bundled or shared skills without deleting files from disk), Skilldeck edits **user-level** `$CODEX_HOME/config.toml` (default `%USERPROFILE%\.codex\config.toml`)—never `./.codex/config.toml`, which is unreliable on Windows ([`openai/codex#29846`](https://github.com/openai/codex/issues/29846)).

### Implementation Rules (`toml_edit`)
- Parse existing file with `toml_edit::DocumentMut` so all user comments, key order, and unrelated sections (`[model]`, `[mcp_servers]`, etc.) stay byte-for-byte intact.
- Always write `path` pointing to the exact **`SKILL.md` file** (not the parent directory, avoiding [`openai/codex#51044`](https://github.com/openai/codex/issues/51044)) using a TOML **literal string** (`'C:\Users\...\SKILL.md'`) so Windows backslashes require zero escaping.
- Match existing `[[skills.config]]` entries by normalizing their `path` column (Part 1 §3.4) before upserting `enabled = true | false`.
- Write via same-directory temp file + `retry_fs_op` atomic rename.

```rust
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value};

pub fn upsert_codex_skill_toggle(
    doc: &mut DocumentMut,
    skill_md_path: &Path,
    enabled: bool,
) {
    let target_norm = normalize_path_key(skill_md_path);
    let skills = doc.entry("skills").or_insert_with(|| Item::Table(Table::new()));
    let skills_tbl = skills.as_table_mut().expect("skills must be a table");
    let arr = skills_tbl
        .entry("config")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .expect("skills.config must be an array of tables");

    for tbl in arr.iter_mut() {
        if let Some(p) = tbl.get("path").and_then(|v| v.as_str()) {
            if normalize_path_key(Path::new(p)) == target_norm {
                tbl["enabled"] = toml_edit::value(enabled);
                return;
            }
        }
    }

    let mut entry = Table::new();
    // Single-quoted TOML literal string avoids escaping Windows backslashes
    let literal = format!("'{}'", skill_md_path.display());
    entry["path"] = literal.parse::<Item>().unwrap_or_else(|_| toml_edit::value(skill_md_path.to_string_lossy().as_ref()));
    entry["enabled"] = toml_edit::value(enabled);
    arr.push(entry);
}
```

## 7. Worktree-Safe Git Hygiene (`<git-common-dir>/info/exclude`)

When a project projection has `git_exclude = 1` (personal skill in a shared repository), Skilldeck keeps `git status` clean without modifying the team's `.gitignore`.

### 7.1 Resolving `<git-common-dir>`
Per [`Graphify-Labs/graphify#1810`](https://github.com/Graphify-Labs/graphify/issues/1810), `.git` in a linked worktree or submodule is a **file** (`gitdir: C:/path/to/.git/worktrees/feat`), not a directory. Skilldeck resolves the shared exclude file in two steps:
1. Run `git -C <project_path> rev-parse --path-format=absolute --git-common-dir` (fast, exact, handles worktrees and submodules).
2. **Pure-Rust fallback** (if `git` binary is absent): inspect `<project>/.git`; if it is a file, parse `gitdir: <dir>`, then check `<dir>/commondir` and resolve relative to `<dir>`.
3. Ensure `<git-common-dir>/info/` exists via `create_dir_all`.

### 7.2 Idempotent Managed Block
Skilldeck owns only the delimited block inside `<git-common-dir>/info/exclude`, leaving all user-authored lines untouched, and always writes POSIX forward-slash patterns (required by Git even on Windows):

```gitignore
# User's existing local excludes remain untouched above

# >>> skilldeck-managed (do not edit between markers)
/.claude/skills/my-personal-notes/
/.agents/skills/my-personal-notes/
# <<< skilldeck-managed
```

- Entries inside the block are sorted alphabetically (`BTreeSet<String>`).
- When the last `git_exclude = 1` projection is removed from a project, Skilldeck removes the empty managed block cleanly.
- If a project has no `.git` directory/file, setting `git_exclude = 1` is a no-op with an informational note in the UI.
