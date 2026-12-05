# Skilldeck V1 Design Specification — Part 3: Ingestion, Quarantine, Security Preflight & Portability Linter

**Status:** Draft for Review  
**Depends On:** Part 1 (`quarantine_items`, `scan_baselines`, `SkillFrontmatter`) & Part 2 (`compute_skill_hash`, atomic swap)  
**Security Posture:** Honest deterministic preflight linter (not antivirus or runtime sandboxing)

## 1. Verified Constraints & Open-Source Proof

| Verified Attack Vector / Design Constraint | Evidence | Skilldeck Mitigation |
| :--- | :--- | :--- |
| Cloning untrusted Git repos on case-insensitive filesystems (Windows) can execute code via symlinks or clean/smudge filters (Git LFS) during checkout | [GitHub Blog — CVE-2021-21300](https://github.blog/open-source/git/git-clone-vulnerability-announced/) | Run `git clone` with `core.symlinks=false`, empty `core.hooksPath`, disabled LFS/process filters, `--no-recurse-submodules`, and `GIT_TERMINAL_PROMPT=0` |
| Crafted `.zip` archives cause Zip-Slip path traversal or decompression bombs bypassing header sizes | [`Dr3ladwyn/supazip`](https://github.com/Dr3ladwyn/supazip/security), [`mazer666/phocommander`](https://github.com/mazer666/phocommander/blob/main/docs/security/THREAT_MODEL.md), [`armature_files`](https://docs.rs/armature-files), [`NVIDIA/SkillSpector`](https://github.com/NVIDIA/SkillSpector) | Validate every entry via `ZipFile::enclosed_name()`, reject `is_symlink()`, check entry count from EOCD (`<= 10,000`), and wrap extraction in `Read::take()` (`<= 100 MiB` total, `<= 25 MiB`/file, `<= 100:1` ratio) |
| Malicious skill names/paths inject OSC-8 ANSI escape sequences to forge clickable links in terminal output | [Seal Security — `vercel-labs/skills` Advisory](https://www.seal.security/blog/dont-trust-your-eyes---ansi-escape-injection-in-the-skills-cli-by-vercel-labs) | Strip ECMA-48 CSI/OSC sequences (`strip_ansi_escapes` / `distill-strip-ansi`) on all displayed metadata and flag raw escape bytes inside `SKILL.md` as `high` severity |
| Naive regex scanners drown users in false positives on docs/security skills | [`getsentry/sentry-skills`](https://github.com/getsentry/sentry-skills/blob/main/skills/skill-scanner/SKILL.md), [`NVIDIA/SkillSpector`](https://github.com/NVIDIA/SkillSpector), [`NMitchem/SkillScan`](https://github.com/NMitchem/SkillScan) | Scope declarative rules by file class (`prose` vs. `scripts/` vs. `frontmatter`), assess `allowed-tools` blast radius, and support SHA-256 fingerprint baselines |
| Embedding full BPE token vocabularies bloats single-binary size (~3 MB) | [`tiktoken` on Lib.rs](https://lib.rs/crates/tiktoken) | Use exact char counts (matching `agentskills.io` 1,024-char and Codex 8,000-char limits) + fast calibrated token estimator by default; optional `--features exact-tokens` Cargo flag |

## 2. Source Ingestion & Quarantine Pipeline

No remote or archive skill ever enters `~/.skilldeck/store/` directly. Every external source passes through a strict four-stage quarantine pipeline:

```text
Source (GitHub / Git URL / Archive / Local Path)
  │
  ▼  Stage 1: Hardened Fetch into ~/.skilldeck/quarantine/<uuid>/raw/
  │           (size/file caps, disabled git hooks/symlinks/LFS, Zip-Slip guard)
  ▼  Stage 2: Skill Discovery & Root-Allowlist Extraction -> quarantine/<uuid>/staged/
  │           (supports single-skill repo, multi-skill repo picker, root SKILL.md allowlist)
  ▼  Stage 3: Preflight Security Scan + Portability Lint + Diff vs. Existing Vault (if update)
  │           (persisted as a `quarantine_items` row in vault.db)
  ▼  Stage 4: Explicit User Approval (CLI prompt or Webapp Quarantine Gate)
              ──► Atomic move to ~/.skilldeck/store/<slug>/ + clean quarantine/<uuid>/
```

### 2.1 Supported Source Types & Authentication
- **GitHub shorthand (`owner/repo`, `owner/repo@ref`, `owner/repo/path/to/skill`)**: Normalized to HTTPS clone URL; private repository auth resolves in order: `SKILLDECK_GITHUB_TOKEN` -> `GITHUB_TOKEN` -> `GH_TOKEN` -> `gh auth token` subprocess. Tokens are passed via `GIT_ASKPASS` / transient `http.extraHeader` and **never** written to `.git/config`, `vault.db`, `skilldeck.lock.json`, or logs.
- **Generic Git URL (`https://...`, `ssh://...`)**: Cloned without appending subpaths to the URL (avoiding the generic-Git subpath bug noted in [vercel-labs/skills](https://www.google.com/search?q=https%3A%2F%2Fdeepwiki.com%2Fvercel-labs%2Fskills%2F4.5-check)); `--path <subdir>` selects a skill inside the cloned tree.
- **Hardened Git invocation**:
  ```rust
  Command::new("git")
      .env("GIT_TERMINAL_PROMPT", "0")
      .args([
          "-c", "core.symlinks=false",
          "-c", "core.hooksPath=NUL", // "/dev/null" on Unix
          "-c", "core.fsmonitor=false",
          "-c", "filter.lfs.smudge=",
          "-c", "filter.lfs.process=",
          "-c", "filter.lfs.required=false",
          "clone", "--depth", "1", "--no-recurse-submodules",
          "--", &repo_url, &raw_dir_str,
      ])
  ```
  After clone, capture `HEAD` commit SHA (`git rev-parse HEAD`) for pinning in `skills.source_commit` and `skilldeck.lock.json`, then immediately delete `.git/` before moving the skill into `staged/`.
- **Archives (`.zip`, `.tar.gz`)**: Extracted strictly with `ZipFile::enclosed_name()`, rejecting symlinks, device nodes, and any stream exceeding `config.ingest.max_bytes` (100 MiB), `max_files` (10,000), `25 MiB` per single file, or `100:1` decompression ratio.
- **Local directory (`./my-skill`)**: Copied into `quarantine/<uuid>/staged/` using Part 2's `symlink_metadata` cycle guard so even local imports get a preflight lint + risk summary before approval (with `--trust-local` fast-path flag for self-authored skills).

### 2.2 Multi-Skill Repositories & Update Staging
- If a repository contains multiple `SKILL.md` files (scanned up to depth 5, skipping `.git/` and `node_modules/`), Skilldeck presents a picker (CLI or Webapp) and creates one `quarantine_items` row per selected skill with `source_skill_path` recorded.
- For `skilldeck update <slug>`, the fetched upstream version is staged in `quarantine/` with `replaces_slug = <slug>`. The user reviews a **unified file diff + token delta + new security findings delta** before approving promotion into `store/<slug>/`.

## 3. Declarative Security Preflight Engine (`skilldeck-lint`)

Built-in rules are embedded as TOML rule packs and merged with optional user packs in `~/.skilldeck/rules/*.toml`. All regex rules compile once at startup into `regex::RegexSet` buckets partitioned by file class.

### 3.1 File-Class Partitioning (Preventing False Positives)

| File Class | Matched Paths | Rule Strictness |
| :--- | :--- | :--- |
| `any_bytes` | Every text file in skill | Hard red flags: adversarial Unicode, raw ANSI/OSC escapes, NUL bytes in text |
| `frontmatter` | YAML header of `SKILL.md` | `allowed-tools` blast radius, reserved/suspicious overrides, malformed YAML |
| `prose` | `SKILL.md` body, `references/*.md` | High-signal only: hidden HTML-comment directives, base64-encoded shell one-liners, invisible char smuggling |
| `script` | `scripts/**`, `*.sh`, `*.ps1`, `*.py`, `*.js`, `*.ts`, `*.bat`, `*.cmd` | Strict: remote-code pipes (`curl\|sh`, `iex`), `eval`/`exec`/`shell=True` with interpolation, credential/SSH/env exfiltration, outbound raw-IP/webhook posts, shell-profile/git-hook modification |

### 3.2 Built-In Structural & Byte-Level Analyzers

1. **Adversarial Unicode Scanner (pure `char` pass, zero regex cost)**:
   - **Trojan Source Bidi overrides**: `U+202A..=U+202E`, `U+2066..=U+2069`, `U+200E`, `U+200F`, `U+061C` -> `critical`.
   - **Unicode Tags (ASCII-smuggling invisible prompt injection)**: `U+E0000..=U+E007F` -> `critical`.
   - **Zero-width & non-leading BOM**: `U+200B..=U+200D`, `U+2060`, `U+FEFF` (after byte index 0) -> `high`.
2. **ANSI / OSC Escape Scanner & Output Sanitizer**:
   - Any raw `ESC` (`0x1B`) or C1 control sequence inside `SKILL.md` or filenames is flagged `high`.
   - All skill names, descriptions, and paths pass through `sanitize_terminal_text()` (stripping ANSI/OSC escapes) before any CLI output or log write.
3. **`allowed-tools` Blast-Radius Classifier** (adapted from [`getsentry/sentry-skills`](https://github.com/getsentry/sentry-skills/blob/main/skills/skill-scanner/SKILL.md)):
   - Read-only (`Read`, `Grep`, `Glob`) -> `clean` / `low`
   - Scoped execution (`Bash(git:*)`, `Bash(cargo test:*)`) -> `medium` (informational)
   - Unrestricted shell or wildcard (`Bash`, `*`, `Write` + `WebFetch` combined) -> `high` (requires review)
4. **Declarative TOML Rule Format**:
   ```toml
   [[rules]]
   id = "script.remote_pipe_exec"
   scope = "script"
   severity = "critical"
   pattern = '(?i)(curl|wget|irm|Invoke-WebRequest)[^\n|]+\|\s*(sh|bash|zsh|pwsh|powershell|iex|Invoke-Expression)'
   message = "Downloads and pipes remote content directly into a shell interpreter"
   ```

### 3.3 Risk Grading & Fingerprint Baselines
- **Overall `risk_grade`**: Highest severity among *unsuppressed* findings (`clean` < `low` < `medium` < `high` < `critical`).
- **Fingerprint formula** (inspired by [`NVIDIA/SkillSpector`](https://github.com/NVIDIA/SkillSpector)):
  ```rust
  fingerprint = sha256(format!("{rule_id}\0{rel_posix_path}\0{}", normalize_ws(matched_line)))
  ```
- Accepting a finding inserts `(skill_slug, rule_id, fingerprint, reason)` into `scan_baselines`. If an upstream update alters the matched code or introduces a new match, its fingerprint changes and immediately re-triggers the gate.

## 4. Context Budget, Trigger Overlap & Portability Linter

### 4.1 Context Budget Meter
Agents load every active skill's `name` + `description` at session startup, and the full `SKILL.md` body on invocation ([agentskills.io](https://www.google.com/search?q=https%3A%2F%2Fagentskills.io%2Fclient-implementation%2Fadding-skills-support)):
- **Per-skill metrics**: Exact `description_chars` (warn `> 1024`) and calibrated `body_tokens_est` (`ceil(utf8_chars / 3.8)` for mixed prose/code; warn `> 5000`). Optional Cargo feature `--features exact-tokens` swaps in pure-Rust `tiktoken` (`o200k_base` / `cl100k_base`) if exact BPE counts are desired.
- **Per-target aggregate budget**: Sums `name.len() + description_chars + 16` across all enabled skills for each target and compares against `target.index_char_budget` (e.g., Codex's `8,000`-char default catalog ceiling from [Codex Skills Docs](https://antonshumeiko.dev/skills/codex)).

### 4.2 Trigger-Overlap Detector (Pure CPU, Zero ML)
To catch skills that compete for the same user prompt without shipping an embedding model:
1. Build a normalized term vector from each active skill's `name` + `description` (lowercase, split on non-alphanumeric, drop common English stop words + boilerplate `"use this skill when"`, add word bigrams).
2. Within each target (including `also_reads_targets` overlaps), compute pairwise **TF-IDF cosine similarity** (plus exact phrase overlap).
3. Flag pairs scoring `>= 0.45` as `lint: trigger_overlap` showing the shared discriminating terms so the user can sharpen one description or disable one skill in that profile. Runtime is `< 2 ms` for 200 skills on CPU.

### 4.3 Cross-Harness Portability & Integrity Linter
Runs on every canonical skill against its enabled targets:

| Lint Rule ID | Severity | Condition |
| :--- | :--- | :--- |
| `spec.missing_description` | `error` | `description` missing or whitespace-only |
| `spec.name_folder_mismatch` | `warn` (`error` for `cursor`) | Frontmatter `name` != folder slug (`strict_folder_name = true` on `cursor`) |
| `spec.broken_relative_link` | `warn` | Markdown link `[...](references/foo.md)` or `scripts/bar.py` does not exist inside skill dir |
| `portability.claude_only_key` | `info` / `warn` | Skill uses Claude-only keys (`context`, `hooks`, `disable-model-invocation`, `agent`, `effort`, `paths`) or `!`cmd`` syntax while projected to a non-Claude target |
| `portability.codex_only_sidecar` | `info` | Skill contains `agents/openai.yaml` while projected to a non-Codex target |
| `target.duplicate_overlap` | `warn` | Same slug is enabled in two targets where one harness reads both (e.g., `claude` + `universal_agents` when `cursor` is detected) |
| `budget.index_ceiling` | `warn` | Sum of enabled skill catalog chars on a target exceeds `index_char_budget` (e.g., `8,000` chars) |
