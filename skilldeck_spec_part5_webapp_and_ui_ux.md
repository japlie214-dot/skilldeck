# Skilldeck V1 Design Specification — Part 5: Webapp Architecture & Unslop UI/UX Spec

**Status:** Draft for Review  
**Depends On:** Part 4 (`/api/v1` REST contract, `localhost_guard` CSRF headers, `axum-frontend` + `rust-embed`)  
**Design Direction:** Grounded in [`heydamir/unslop`](https://github.com/heydamir/unslop) — calm, high-density local developer instrument panel

## 1. Verified Constraints & Frontend Stack

| Design Requirement | Verified Solution | Rationale |
| :--- | :--- | :--- |
| Anti-slop visual discipline | [`heydamir/unslop`](https://github.com/heydamir/unslop) | Zero purple/neon glows, zero emoji labels, zero decorative card shadows, neutral ramp + single accent + strict semantic status colors |
| Lossless `SKILL.md` editing (YAML frontmatter + Markdown) | CodeMirror 6 `yamlFrontmatter({ content: markdown() })` ([CodeMirror Discuss #8092](https://discuss.codemirror.net/t/how-to-integrate-yaml-front-matter-in-codemirror-6-with-markdown/8092)) | Operates on the raw source string instead of an AST (unlike ProseMirror/Tiptap), preserving exact frontmatter indentation and Markdown formatting |
| Lean embedded bundle inside single Rust binary | **Vite + React 19 (or Preact) + TypeScript + Tailwind CSS v4 + Lucide SVG icons** | Tree-shaken production build in `web/dist/` stays under ~250 KB gzipped when embedded via `rust-embed 8` |
| CSRF-safe local API calls | Thin typed `fetch` wrapper in `web/src/api/client.ts` | Automatically injects `Content-Type: application/json` and `X-Skilldeck-Client: ui` on all mutating requests |

### Frontend Directory Structure (`web/`)

```text
web/
├── index.html
├── vite.config.ts              # Builds to web/dist/; dev server on 127.0.0.1:5173
├── src/
│   ├── main.tsx
│   ├── styles/tokens.css       # Warm-neutral light/dark ramps, type scale, 4px spacing grid
│   ├── api/
│   │   ├── client.ts           # Typed fetch wrapper with X-Skilldeck-Client header & error envelope
│   │   └── types.ts            # Mirrors Rust DTOs from skilldeck-server
│   ├── components/
│   │   ├── AppShell.tsx        # 200px left rail, scope switcher, Reconcile/Sync status bar
│   │   ├── SkillEditor.tsx     # CodeMirror 6 wrapper with yamlFrontmatter({ content: markdown() })
│   │   ├── DiffViewer.tsx      # Renders unified/side-by-side hunks from `similar` JSON payloads
│   │   ├── StatusPill.tsx      # Semantic drift & risk pills (monochrome base + restrained status dot)
│   │   └── BudgetBar.tsx       # Compact 4px progress bar for per-target catalog char ceilings
│   └── views/
│       ├── MatrixView.tsx      # View 1: Target × Skill Matrix (Home `/`)
│       ├── InspectorView.tsx   # View 2: Skill Inspector & Editor (`/skills/:slug`)
│       ├── QuarantineView.tsx  # View 3: Quarantine & Update Diff Gate (`/quarantine`)
│       └── WorkspacesView.tsx  # View 4: Projects, Profiles & Adopt Wizard (`/workspaces`)
```

**State management**: Because `127.0.0.1` API latency is `< 5 ms`, V1 avoids heavy global stores (Redux/Zustand). Each view fetches via a lightweight `useApiResource` hook with explicit `refresh()` triggers after mutations and optimistic UI disabled for filesystem writes (ensuring the UI never lies about disk state).

## 2. Unslop Visual Design System

### 2.1 Five-Line Creative Direction
1. **Character**: Precision local workbench—feels like a hardware patch bay or Git client, not a SaaS marketing dashboard.
2. **Surfaces**: Flat, crisp `1px` hairline borders on a warm-stone neutral ramp; zero gradients, zero glassmorphism, zero drop shadows (except modal backdrops).
3. **Color discipline**: One muted ink/slate primary accent for focus and active controls; color appears **only** to communicate real operational state.
4. **Typography**: Clean geometric sans (`Inter` / system UI) for interface chrome; monospace (`JetBrains Mono` / `Cascadia Code`) with `font-variant-numeric: tabular-nums` for slugs, file paths, SHA-256 prefixes, token counts, and diffs.
5. **Iconography & Copy**: `14px`–`16px` monochrome `1.5px`-stroke Lucide SVGs only; zero emojis anywhere in the UI; direct, terse labels (`Sync 3 pending`, `Promote to vault`, `Takes effect next session`).

### 2.2 Color Tokens (Dark Primary + Light Mode Parity)

| Token Role | Dark Workbench (Default) | Light Paper | Usage |
| :--- | :--- | :--- | :--- |
| `--bg-canvas` | `#121315` | `#F7F6F3` | App background |
| `--bg-surface` | `#181A1D` | `#FFFFFF` | Table, editor, and panel surfaces |
| `--bg-subtle` | `#202327` | `#EFECE6` | Hover rows, header strips, code chips |
| `--border-hairline` | `#2A2E34` | `#DFDCD5` | 1px structural dividers |
| `--text-primary` | `#ECEEF0` | `#1A1C1E` | Primary labels and headings |
| `--text-muted` | `#8B929B` | `#5F6670` | Secondary metadata, paths, hints |
| `--accent-primary` | `#D4D8DF` | `#1F242B` | Active nav, primary buttons (high-contrast monochrome) |
| `--status-synced` | `#3FB97D` | `#1E7F51` | `synced`, `clean` |
| `--status-warn` | `#D99B38` | `#A66D0F` | `vault_ahead`, `pending`, `warn`, `medium` risk |
| `--status-modified` | `#DE7B42` | `#B5531B` | `target_modified` (local target edits detected) |
| `--status-danger` | `#E05A5A` | `#B92E2E` | `conflict`, `error`, `high` / `critical` risk |

## 3. Application Shell & Keyboard-First Navigation

- **Left Rail (`200px` fixed)**:
  - Wordmark (`SKILLDECK` in tracked small caps) + subtle version tag.
  - 4 primary views with live counts: **Matrix**, **Quarantine** (numeric badge when items await review), **Workspaces** (Projects & Profiles), and **Adopt** (shortcut modal/tab when unmanaged skills exist).
  - Bottom utility strip: active `SKILLDECK_HOME` path (click to copy), theme toggle, and `Reconcile` button.
- **Top Context Bar (`44px` height)**:
  - Scope selector: `Global` or any registered project repo.
  - Right-aligned action cluster: **Reconcile** (`R`, read-only hash check), **Check Updates**, and primary **Sync Pending (N)** (`S`, disabled when `N == 0`, shows conflict count if blocked).
- **Keyboard Shortcuts**:

| Key | Scope | Action |
| :--- | :--- | :--- |
| `/` | Global | Focus search/filter input |
| `j` / `k` | Matrix / Quarantine list | Move row selection down / up |
| `Enter` | Matrix | Open selected skill in Inspector |
| `Space` | Matrix cell | Toggle skill on focused target |
| `r` | Global | Run on-demand `POST /api/v1/reconcile` |
| `Ctrl+S` | Skill Inspector Editor | Save current file and re-run lint/scan |
| `Esc` | Any drawer/modal | Close without mutating |

## 4. Screen-by-Screen V1 Specification

### 4.1 View 1 — Target × Skill Matrix (`/`)
Replaces running CLI list/status commands across multiple harnesses.

- **Target Column Headers**: Each column represents one canonical **Filesystem Target** from `adapters.toml` (e.g., `Claude Code / Desktop`, `Universal (.agents)`, `Antigravity`, `Cursor`, `Gemini CLI`).
  - Sub-line under each header displays:
    1. Live catalog char meter (`BudgetBar`: e.g. `4,120 / 8,000 ch` for `universal_agents`), turning amber at `> 80%` and red at `> 100%`.
    2. Quiet tooltip/indicator noting `"Next session"` (`supports_hot_reload = false`) and any detected overlap readers (`Cursor also reads this`).
- **Filter Strip**: Text search (slug + description), quick chips for `Drifted`, `Risks`, `Overlaps`, and `Enabled Only`, plus `+ New Skill` and `+ Ingest` buttons.
- **Table Rows (`40px` compact height)**:
  - **Skill**: Monospace `slug` + single-line truncated `description` + source chip (`local`, `github`, `adopted`).
  - **Budget**: `desc chars` / `~body tokens` (`tabular-nums`).
  - **Health**: Risk pill (`clean`..`critical`) + overlap warning icon if active in two targets read by the same harness.
  - **Target Cells**: Crisp toggle switch + tiny corner state dot (`synced`, `vault_ahead`, `target_modified`, `conflict`). Clicking a conflicted cell opens the **Drift Diff Drawer** (`Promote` vs. `Revert`) instead of toggling blindly.
  - In **Project Scope**, each row also shows a compact `git_exclude` badge (`local-only` vs. `committed`).

### 4.2 View 2 — Skill Inspector & Editor (`/skills/:slug`)
Split-pane workbench (`55%` left editor / `45%` right diagnostics) for authoring, auditing, and resolving a single skill.

- **Left Pane**:
  - Collapsible file tree (`SKILL.md`, `scripts/`, `references/`, `assets/`, `agents/`) with file sizes and `+ File` button.
  - **CodeMirror 6 Editor** configured with `yamlFrontmatter({ content: markdown() })` for `SKILL.md` (and plain/language modes for scripts). Dirty indicator (`• Unsaved`) + `Save (Ctrl+S)` triggers `PUT /api/v1/skills/:slug/files/*`, immediately updating `vault_hash`, token counts, and lint results.
- **Right Pane (4 Tabs)**:
  1. **Preview**: Clean rendered Markdown preview + structured frontmatter summary card (highlighting harness-specific keys from `extra` like `allowed-tools` or `context: fork`).
  2. **Projections**: Lists every global and project target where the skill is active or drifted, showing exact resolved disk paths, `sync_mode`, `git_exclude` toggle, and inline **Diff / Promote / Revert** buttons for drifted targets.
  3. **Security & Baselines**: Lists every finding from `skilldeck-lint` grouped by file (`scripts/` vs. `prose`) with severity pill, matched line snippet, and an **Accept & Suppress** button (opens a 1-line reason input and saves the SHA-256 fingerprint to `scan_baselines`). Suppressed findings collapse into an **Acknowledged** accordion.
  4. **Budgets & Lint**: Displays `description_chars / 1024`, `body_tokens_est / 5000`, broken relative link checks, portability notices (`claude_only_key`), and any **Trigger-Overlap** pairs with shared discriminating terms.

### 4.3 View 3 — Quarantine & Update Diff Gate (`/quarantine`)
Single mandatory gate for every remote install and upstream update.

- **Top Ingest Bar**: Input accepting `owner/repo`, `owner/repo@ref`, Git URL, local folder path, or `.zip` file picker -> calls `POST /api/v1/quarantine/ingest`.
- **Left Queue (`280px`)**: Lists all `quarantine_items` with type tag (`NEW` vs. `UPDATE`), proposed slug, commit SHA prefix, and worst `risk_grade` pill.
- **Right Review Workbench**:
  - **Delta Summary Strip** (especially for updates): `Commit a1b2c3d -> f9e8d7c · +185 est. tokens · 1 script modified · 1 new high finding`.
  - **File Diff / Source Viewer**: Side-by-side or unified diff (for updates) or read-only syntax-highlighted source browser (for new installs) across every staged file.
  - **Security Gate Checklist**: Unsuppressed findings shown inline with per-finding suppression checkboxes (optional reason) and explicit confirmation required if `risk_grade` is `high` or `critical`.
  - **Target Assignment & Footer Bar**: Select initial targets to enable upon approval, then click **Approve & Add to Vault** (or **Reject & Purge**).

### 4.4 View 4 — Workspaces: Projects, Profiles & Adopt (`/workspaces`)
Consolidates project hygiene, repeatable loadouts, and initial migration.

- **Registered Projects Panel**:
  - `+ Register Project` path input (auto-detects `git_common_dir`, displaying a quiet `worktree` badge when `.git` is a linked worktree file).
  - Per project: active profile selector, count of `committed` vs. `local-only (.git/info/exclude)` skills, and one-click **Export `skilldeck.lock.json`** / **Install from Lockfile (Dry-Run)** actions.
- **Profiles Panel**:
  - Create/edit named skill loadouts (`rust-core`, `ui-unslop`, `minimal`) with checkbox skill picker and **Apply Profile** modal (always shows a dry-run preview of skills to enable/disable before writing).
- **Adopt Unmanaged Skills Drawer**:
  - Triggered from the Workspaces view or on first-run empty vault (`POST /api/v1/adopt/scan`).
  - Splits discovered disk skills into two clean groups:
    1. **Ready to Adopt (Unique or Byte-Identical)** — one-click **Adopt All**.
    2. **Divergent Conflicts (Same Slug, Different Hashes)** — shows side-by-side diff across the conflicting target folders so the user picks the canonical copy or renames one slug before importing.
