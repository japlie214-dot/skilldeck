use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;
use zip::ZipArchive;

use skilldeck_core::{
    AdaptersRegistry, GlobalConfig, QuarantineEntryRecord, QuarantineItemRecord, Result,
    SkillError, SkillSlug, VaultDb, VaultLayout, new_uuid_v7, now_plus_days_rfc3339, now_rfc3339,
    parse_skill_md, validate_single_segment_id, validate_skill_rel_path,
};
use skilldeck_lint::{
    LintIssue, RuleEngine, ScanReport, SecurityFinding, lint_single_skill, scan_skill_dir,
};

use crate::diff::DirectoryDiff;
use crate::fs_ops::remove_materialized_path;
use crate::hash::{collect_regular_files_sorted, compute_skill_hash};

const MAX_SINGLE_FILE_BYTES: u64 = 25 * 1024 * 1024; // 25 MiB
const MAX_DECOMPRESSION_RATIO: u64 = 100;
const SKIPPED_VENDOR_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "dist",
    ".next",
    ".turbo",
    ".pytest_cache",
    "__pycache__",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestRequest {
    pub source: String,
    pub source_type: Option<String>, // "github" | "git" | "archive" | "local"
    pub ref_name: Option<String>,
    pub skill_path: Option<String>,
    pub replaces_slug: Option<String>,
    pub allow_multi: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredSkillCandidate {
    pub rel_skill_dir: String,
    pub skill_md_path: String,
    pub proposed_slug: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RepoInventory {
    pub detected_kind: String, // "plugin" | "multi_skill_repo" | "single_skill" | "mcp_or_code_repo" | "markdown_file"
    pub manifests_found: Vec<String>,
    pub skills_found: Vec<String>,
    pub compatible_harnesses: Vec<String>,
    pub manual_setup_hints: Vec<String>,
    #[serde(default)]
    pub marketplace_name: Option<String>,
    #[serde(default)]
    pub marketplace_plugins: Vec<String>,
    #[serde(default)]
    pub hook_files: Vec<String>,
    #[serde(default)]
    pub mcp_files: Vec<String>,
    #[serde(default)]
    pub script_files: Vec<String>,
    #[serde(default)]
    pub lockfiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineDetail {
    pub item: QuarantineItemRecord,
    pub scan_report: ScanReport,
    pub lint_issues: Vec<LintIssue>,
    pub files: Vec<String>,
    pub update_diff: Option<DirectoryDiff>,
    pub token_delta: Option<isize>,
    pub new_findings: Vec<SecurityFinding>,
    #[serde(default)]
    pub repo_inventory: Option<RepoInventory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IngestOutcome {
    Staged {
        items: Vec<QuarantineDetail>,
    },
    NeedsSelection {
        staging_id: String,
        candidates: Vec<DiscoveredSkillCandidate>,
    },
}

#[derive(Debug, Clone)]
pub enum ParsedSource {
    GitHub {
        locator: String,
        url: String,
        ref_name: Option<String>,
        subpath: Option<String>,
    },
    Git {
        url: String,
        ref_name: Option<String>,
    },
    Archive {
        path: PathBuf,
    },
    Local {
        path: PathBuf,
    },
}

pub fn parse_source_spec(raw: &str, explicit_type: Option<&str>) -> Result<ParsedSource> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SkillError::InvalidArgs("source cannot be empty".into()));
    }

    if let Some(kind) = explicit_type {
        match kind {
            "local" => {
                return Ok(ParsedSource::Local {
                    path: PathBuf::from(trimmed),
                });
            }
            "archive" => {
                return Ok(ParsedSource::Archive {
                    path: PathBuf::from(trimmed),
                });
            }
            "git" => {
                return Ok(ParsedSource::Git {
                    url: trimmed.to_string(),
                    ref_name: None,
                });
            }
            "github" => return parse_github_shorthand(trimmed),
            other => {
                return Err(SkillError::InvalidArgs(format!(
                    "unsupported source_type '{}'",
                    other
                )));
            }
        }
    }

    let p = Path::new(trimmed);
    let lower = trimmed.to_ascii_lowercase();
    if (lower.ends_with(".zip") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz"))
        && !trimmed.starts_with("http://")
        && !trimmed.starts_with("https://")
    {
        return Ok(ParsedSource::Archive {
            path: p.to_path_buf(),
        });
    }
    if p.exists()
        || trimmed.starts_with('.')
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return Ok(ParsedSource::Local {
            path: p.to_path_buf(),
        });
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("ssh://")
        || trimmed.starts_with("git@")
        || trimmed.starts_with("file://")
    {
        return Ok(ParsedSource::Git {
            url: trimmed.to_string(),
            ref_name: None,
        });
    }

    parse_github_shorthand(trimmed)
}

fn parse_github_shorthand(raw: &str) -> Result<ParsedSource> {
    let (main_part, ref_name) = match raw.split_once('@') {
        Some((left, r)) if !r.trim().is_empty() => (left, Some(r.trim().to_string())),
        _ => (raw, None),
    };
    let parts: Vec<&str> = main_part.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return Err(SkillError::InvalidArgs(format!(
            "invalid GitHub source '{}': expected owner/repo",
            raw
        )));
    }
    let owner = parts[0];
    let repo = parts[1];
    let subpath = if parts.len() > 2 {
        Some(parts[2..].join("/"))
    } else {
        None
    };
    Ok(ParsedSource::GitHub {
        locator: format!("{}/{}", owner, repo),
        url: format!("https://github.com/{}/{}.git", owner, repo),
        ref_name,
        subpath,
    })
}

/// Fetches an external or local source into `~/.skilldeck/quarantine/<uuid>/`, runs preflight scan,
/// and creates `quarantine_items` row(s).
pub fn ingest_into_quarantine(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    req: &IngestRequest,
) -> Result<IngestOutcome> {
    layout.ensure_dirs()?;
    let parsed = parse_source_spec(&req.source, req.source_type.as_deref())?;

    let staging_id = new_uuid_v7();
    let quarantine_root = layout.quarantine_item_dir(&staging_id);
    let src_dir = quarantine_root.join("src");
    std::fs::create_dir_all(&src_dir)?;

    let res = ingest_into_quarantine_inner(
        db,
        layout,
        config,
        registry,
        req,
        parsed,
        &staging_id,
        &quarantine_root,
        &src_dir,
    );
    if res.is_err() {
        let _ = remove_materialized_path(&quarantine_root);
    }
    res
}

#[allow(clippy::too_many_arguments)]
fn ingest_into_quarantine_inner(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    req: &IngestRequest,
    parsed: ParsedSource,
    staging_id: &str,
    quarantine_root: &Path,
    src_dir: &Path,
) -> Result<IngestOutcome> {
    let (source_type, source_locator, source_url, effective_ref, source_commit, default_subpath) =
        match parsed {
            ParsedSource::GitHub {
                locator,
                url,
                ref_name,
                subpath,
            } => {
                let r = req.ref_name.clone().or(ref_name);
                let commit = hardened_git_clone(&url, r.as_deref(), src_dir)?;
                enforce_dir_byte_cap(src_dir, config.ingest.max_bytes, quarantine_root)?;
                (
                    "github".to_string(),
                    locator,
                    Some(url),
                    r,
                    Some(commit),
                    subpath,
                )
            }
            ParsedSource::Git { url, ref_name } => {
                let r = req.ref_name.clone().or(ref_name);
                let commit = hardened_git_clone(&url, r.as_deref(), src_dir)?;
                enforce_dir_byte_cap(src_dir, config.ingest.max_bytes, quarantine_root)?;
                (
                    "git".to_string(),
                    url.clone(),
                    Some(url),
                    r,
                    Some(commit),
                    None,
                )
            }
            ParsedSource::Archive { path } => {
                if !path.is_file() {
                    return Err(SkillError::NotFound(format!(
                        "archive '{}' not found",
                        path.display()
                    )));
                }
                extract_archive_safe(&path, src_dir, config)?;
                (
                    "archive".to_string(),
                    path.to_string_lossy().to_string(),
                    None,
                    None,
                    None,
                    None,
                )
            }
            ParsedSource::Local { path } => {
                if !path.is_dir() {
                    return Err(SkillError::NotFound(format!(
                        "local directory '{}' not found",
                        path.display()
                    )));
                }
                copy_repo_into_src(&path, src_dir)?;
                (
                    "local".to_string(),
                    path.to_string_lossy().to_string(),
                    None,
                    None,
                    None,
                    None,
                )
            }
        };

    let requested_subpath = req.skill_path.clone().or(default_subpath);
    if let Some(sub) = requested_subpath.as_deref() {
        let _ = discover_skill_dirs(src_dir, Some(sub))?;
    }

    let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
    let detail = stage_full_repo_item(
        db,
        layout,
        config,
        registry,
        &engine,
        staging_id,
        src_dir,
        &source_type,
        &source_locator,
        source_url.as_deref(),
        effective_ref.as_deref(),
        source_commit.as_deref(),
        requested_subpath,
        req.replaces_slug.as_deref(),
    )?;

    Ok(IngestOutcome::Staged {
        items: vec![detail],
    })
}

fn copy_repo_into_src(src: &Path, dest: &Path) -> Result<()> {
    let files = collect_repo_files_sorted(src)?;
    std::fs::create_dir_all(dest)?;
    for (rel_posix, abs_src) in files {
        let mut target_file = dest.to_path_buf();
        for seg in rel_posix.split('/') {
            target_file.push(seg);
        }
        if let Some(parent) = target_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&abs_src, &target_file)?;
    }
    Ok(())
}

fn collect_repo_files_sorted(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    fn walk(
        dir: &Path,
        canonical_root: &Path,
        rel_prefix: String,
        out: &mut Vec<(String, PathBuf)>,
    ) -> Result<()> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        let mut sorted: Vec<_> = entries.flatten().collect();
        sorted.sort_by_key(|e| e.file_name());
        for entry in sorted {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIPPED_VENDOR_DIRS.contains(&name.as_str())
                || name == ".DS_Store"
                || name == "Thumbs.db"
                || name == "desktop.ini"
            {
                continue;
            }
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() {
                if let Ok(canon) = std::fs::canonicalize(&path)
                    && !canon.starts_with(canonical_root)
                {
                    return Err(SkillError::UnsupportedSymlink(format!(
                        "symlink '{}' escapes repository root",
                        if rel_prefix.is_empty() {
                            name
                        } else {
                            format!("{}/{}", rel_prefix, name)
                        }
                    )));
                }
                continue;
            }
            let rel = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            if meta.is_dir() {
                walk(&path, canonical_root, rel, out)?;
            } else if meta.is_file() {
                out.push((rel, path));
            }
        }
        Ok(())
    }

    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut out = Vec::new();
    walk(root, &canonical_root, String::new(), &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Fast read-only repo classifier (`v0.6.1` §2.2): inspects manifests, hooks, MCP configs,
/// lockfiles, scripts, and skills inside `src_dir` while skipping vendor/build directories.
pub fn classify_repo(src_dir: &Path, is_markdown_file: bool) -> RepoInventory {
    let mut inv = RepoInventory::default();
    if !src_dir.exists() {
        return inv;
    }

    if is_markdown_file {
        inv.detected_kind = "markdown_file".into();
        if let Ok(files) = collect_repo_files_sorted(src_dir) {
            for (rel, _) in files {
                if rel.to_ascii_lowercase().ends_with(".md") {
                    inv.skills_found.push(rel);
                }
            }
        }
        inv.compatible_harnesses = vec![
            "claude-code".into(),
            "codex".into(),
            "antigravity-cli".into(),
            "gemini-cli".into(),
            "github-copilot".into(),
        ];
        return inv;
    }

    let Ok(files) = collect_repo_files_sorted(src_dir) else {
        inv.detected_kind = "mcp_or_code_repo".into();
        return inv;
    };

    let mut has_claude_plugin = false;
    let mut has_claude_marketplace = false;
    let mut has_codex_plugin = false;
    let mut has_cursor_plugin = false;
    let mut has_root_plugin = false;
    let mut has_antigravity_plugin = false;
    let mut has_gemini = false;
    let mut has_copilot = false;
    let mut has_pnpm_or_yarn = false;
    let mut has_python_deps = false;
    let mut has_env_example = false;

    for (rel, _) in &files {
        let lower = rel.to_ascii_lowercase();
        let file_name = lower.rsplit('/').next().unwrap_or(&lower);

        if lower == ".claude-plugin/plugin.json" {
            has_claude_plugin = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == ".claude-plugin/marketplace.json" {
            has_claude_marketplace = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == ".codex-plugin/plugin.json" || lower == ".codex-plugin/marketplace.json"
        {
            has_codex_plugin = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == ".cursor-plugin/plugin.json" {
            has_cursor_plugin = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == "plugin.json" {
            has_root_plugin = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == ".antigravity-plugin/plugin.json"
            || lower == ".gemini-plugin/plugin.json"
        {
            has_antigravity_plugin = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == "gemini-extension.json" {
            has_gemini = true;
            inv.manifests_found.push(rel.clone());
        } else if lower == ".github/plugin/plugin.json" {
            has_copilot = true;
            inv.manifests_found.push(rel.clone());
        }

        if lower == "hooks/hooks.json"
            || lower.ends_with("/hooks/hooks.json")
            || lower.starts_with("hooks/")
        {
            if !inv.manifests_found.contains(rel) && file_name == "hooks.json" {
                inv.manifests_found.push(rel.clone());
            }
            inv.hook_files.push(rel.clone());
        }

        if file_name == ".mcp.json" || file_name == "mcp.json" || file_name == "mcp-tools.json" {
            if !inv.manifests_found.contains(rel) {
                inv.manifests_found.push(rel.clone());
            }
            inv.mcp_files.push(rel.clone());
        }

        if lower == "skill.md" || lower.ends_with("/skill.md") {
            inv.skills_found.push(rel.clone());
        }

        if matches!(
            file_name,
            "package-lock.json"
                | "pnpm-lock.yaml"
                | "yarn.lock"
                | "uv.lock"
                | "requirements.txt"
                | "cargo.lock"
                | "poetry.lock"
        ) {
            inv.lockfiles.push(rel.clone());
            if file_name == "pnpm-lock.yaml" || file_name == "yarn.lock" {
                has_pnpm_or_yarn = true;
            }
            if file_name == "requirements.txt" || file_name == "uv.lock" {
                has_python_deps = true;
            }
        }

        if file_name == ".env.example" || file_name == ".env.template" {
            has_env_example = true;
        }

        if !lower.starts_with("tests/")
            && !lower.contains("/fixtures/")
            && (lower.ends_with(".py")
                || lower.ends_with(".sh")
                || lower.ends_with(".ps1")
                || lower.ends_with(".js")
                || lower.ends_with(".mjs")
                || lower.ends_with(".cjs")
                || lower.ends_with(".ts"))
        {
            inv.script_files.push(rel.clone());
        }
    }

    // Parse marketplace.json and plugin.json metadata for native CLI installation
    let mp_path = src_dir.join(".claude-plugin/marketplace.json");
    if mp_path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&mp_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        if let Some(name) = val.get("name").and_then(|v| v.as_str()) {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                inv.marketplace_name = Some(trimmed.to_string());
            }
        }
        if let Some(plugins) = val.get("plugins").and_then(|v| v.as_array()) {
            for p in plugins {
                if let Some(pname) = p.get("name").and_then(|v| v.as_str()) {
                    let trimmed = pname.trim();
                    if !trimmed.is_empty()
                        && !inv.marketplace_plugins.contains(&trimmed.to_string())
                    {
                        inv.marketplace_plugins.push(trimmed.to_string());
                    }
                }
            }
        }
    }
    for rel_plugin in [
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        "plugin.json",
        ".github/plugin/plugin.json",
    ] {
        let p = src_dir.join(rel_plugin);
        if p.is_file()
            && let Ok(raw) = std::fs::read_to_string(&p)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(pname) = val.get("name").and_then(|v| v.as_str())
        {
            let trimmed = pname.trim().to_string();
            if !trimmed.is_empty() && !inv.marketplace_plugins.contains(&trimmed) {
                inv.marketplace_plugins.push(trimmed);
            }
        }
    }

    let has_skills = !inv.skills_found.is_empty();
    let has_any_plugin = has_claude_plugin
        || has_claude_marketplace
        || has_codex_plugin
        || has_cursor_plugin
        || has_root_plugin
        || has_antigravity_plugin
        || has_gemini
        || has_copilot;

    inv.detected_kind = if has_any_plugin {
        "plugin".into()
    } else if inv.skills_found.len() > 1 {
        "multi_skill_repo".into()
    } else if inv.skills_found.len() == 1 {
        "single_skill".into()
    } else {
        "mcp_or_code_repo".into()
    };

    if has_claude_plugin || has_claude_marketplace || has_skills {
        inv.compatible_harnesses.push("claude-code".into());
    }
    if has_codex_plugin || has_claude_marketplace || has_skills {
        inv.compatible_harnesses.push("codex".into());
    }
    if has_root_plugin
        || has_antigravity_plugin
        || has_claude_plugin
        || (!has_any_plugin && has_skills)
    {
        inv.compatible_harnesses.push("antigravity-cli".into());
    }
    if has_gemini || has_skills {
        inv.compatible_harnesses.push("gemini-cli".into());
    }
    if has_copilot || has_claude_plugin || has_skills {
        inv.compatible_harnesses.push("github-copilot".into());
    }

    if has_pnpm_or_yarn {
        inv.manual_setup_hints.push(
            "pnpm/yarn lockfile detected: plugin CLI install does not auto-install workspace dependencies.".into(),
        );
    }
    if has_python_deps {
        inv.manual_setup_hints.push(
            "Python requirements/uv.lock detected: verify runtime virtual environment setup before executing MCP/scripts.".into(),
        );
    }
    if has_env_example {
        inv.manual_setup_hints.push(
            ".env.example found: configure required API keys/environment variables manually after install.".into(),
        );
    }
    if !inv.mcp_files.is_empty() {
        inv.manual_setup_hints.push(format!(
            "MCP server descriptors present ({}): review server command & transport.",
            inv.mcp_files.join(", ")
        ));
    }
    if !inv.hook_files.is_empty() {
        inv.manual_setup_hints.push(format!(
            "Hook definitions present ({}): inspect hook triggers before enabling.",
            inv.hook_files.join(", ")
        ));
    }

    inv
}

fn infer_repo_proposed_slug(
    src_dir: &Path,
    inventory: &RepoInventory,
    source_locator: &str,
    requested_subpath: Option<&str>,
    replaces_slug: Option<&str>,
) -> String {
    if let Some(rep) = replaces_slug {
        return rep.to_string();
    }
    if let Some(sub) = requested_subpath {
        let skill_path = if sub.ends_with("SKILL.md") {
            src_dir.join(sub)
        } else {
            src_dir.join(sub).join("SKILL.md")
        };
        if let Ok(raw) = std::fs::read_to_string(&skill_path)
            && let Ok(parsed) = parse_skill_md(&raw)
            && let Ok((slug, _)) = SkillSlug::parse_lenient(&parsed.frontmatter.name, None)
        {
            return slug.to_string();
        }
    }
    if let Some(first_plugin) = inventory.marketplace_plugins.first()
        && let Ok((slug, _)) = SkillSlug::parse_lenient(first_plugin, None)
    {
        return slug.to_string();
    }
    if let Some(mp_name) = &inventory.marketplace_name
        && let Ok((slug, _)) = SkillSlug::parse_lenient(mp_name, None)
    {
        return slug.to_string();
    }
    if inventory.skills_found.len() == 1
        && let Some(rel) = inventory.skills_found.first()
        && let Ok(raw) = std::fs::read_to_string(src_dir.join(rel))
        && let Ok(parsed) = parse_skill_md(&raw)
        && let Ok((slug, _)) = SkillSlug::parse_lenient(&parsed.frontmatter.name, None)
    {
        return slug.to_string();
    }
    let locator_tail = source_locator
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("repo");
    SkillSlug::parse_lenient(locator_tail, Some("repo"))
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|_| "quarantine-repo".into())
}

#[allow(clippy::too_many_arguments)]
fn stage_full_repo_item(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    engine: &RuleEngine,
    item_id: &str,
    src_dir: &Path,
    source_type: &str,
    source_locator: &str,
    source_url: Option<&str>,
    source_ref: Option<&str>,
    source_commit: Option<&str>,
    requested_subpath: Option<String>,
    replaces_slug: Option<&str>,
) -> Result<QuarantineDetail> {
    let inventory = classify_repo(src_dir, false);
    let proposed_slug = infer_repo_proposed_slug(
        src_dir,
        &inventory,
        source_locator,
        requested_subpath.as_deref(),
        replaces_slug,
    );

    let baselines = db.list_baselines_for_skill(&proposed_slug)?;
    let scan_report = scan_skill_dir(src_dir, engine, &baselines)?;
    let resolved_targets = registry.resolve_all();
    let lint_issues = if src_dir.join("SKILL.md").is_file() {
        lint_single_skill(&proposed_slug, src_dir, &[], &resolved_targets, config)
    } else {
        Vec::new()
    };
    let staged_hash = compute_skill_hash(src_dir)?;

    let source_skill_path = requested_subpath.or_else(|| inventory.skills_found.first().cloned());

    let record = QuarantineItemRecord {
        id: item_id.to_string(),
        proposed_slug: proposed_slug.clone(),
        source_type: source_type.to_string(),
        source_locator: source_locator.to_string(),
        source_url: source_url.map(str::to_string),
        source_ref: source_ref.map(str::to_string),
        source_commit: source_commit.map(str::to_string),
        source_skill_path,
        staged_hash,
        scan_report_json: serde_json::to_string(&scan_report)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
        risk_grade: scan_report.risk_grade.as_str().to_string(),
        replaces_slug: replaces_slug.map(str::to_string),
        created_at: now_rfc3339(),
    };
    db.insert_quarantine_item(&record)?;

    let total_size_bytes: i64 = collect_repo_files_sorted(src_dir)
        .unwrap_or_default()
        .iter()
        .filter_map(|(_, abs)| std::fs::metadata(abs).ok().map(|m| m.len() as i64))
        .sum();
    let entry_kind = match source_type {
        "github" | "git" => "git",
        _ => "local_copy",
    };
    let inv_json =
        serde_json::to_string(&inventory).map_err(|e| SkillError::Serialization(e.to_string()))?;
    db.upsert_quarantine_entry(&QuarantineEntryRecord {
        id: record.id.clone(),
        input_kind: entry_kind.to_string(),
        source_label: record.source_locator.clone(),
        local_path: layout
            .quarantine_item_dir(item_id)
            .to_string_lossy()
            .to_string(),
        size_bytes: total_size_bytes,
        latest_scan_run_id: None,
        created_at: record.created_at.clone(),
        expires_at: now_plus_days_rfc3339(30),
        repo_inventory_json: Some(inv_json),
    })?;

    build_quarantine_detail(
        layout,
        config,
        registry,
        record,
        Some(scan_report),
        Some(lint_issues),
        Some(inventory),
    )
}

pub fn get_quarantine_detail(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    id: &str,
) -> Result<QuarantineDetail> {
    validate_single_segment_id(id)?;
    let record = db
        .get_quarantine_item(id)?
        .ok_or_else(|| SkillError::NotFound(format!("quarantine item '{}'", id)))?;
    let pre_inv = db
        .get_quarantine_entry(id)?
        .and_then(|e| e.repo_inventory_json)
        .and_then(|raw| serde_json::from_str::<RepoInventory>(&raw).ok());
    build_quarantine_detail(layout, config, registry, record, None, None, pre_inv)
}

fn build_quarantine_detail(
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    record: QuarantineItemRecord,
    pre_scan: Option<ScanReport>,
    pre_lint: Option<Vec<LintIssue>>,
    pre_inventory: Option<RepoInventory>,
) -> Result<QuarantineDetail> {
    let content_dir = layout.resolve_quarantine_content_dir(&record.id);
    let scan_report = match pre_scan {
        Some(s) => s,
        None => serde_json::from_str(&record.scan_report_json)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
    };
    let lint_issues = match pre_lint {
        Some(l) => l,
        None if content_dir.join("SKILL.md").is_file() => {
            let resolved = registry.resolve_all();
            lint_single_skill(&record.proposed_slug, &content_dir, &[], &resolved, config)
        }
        None => Vec::new(),
    };
    let files: Vec<String> = if content_dir.exists() {
        collect_regular_files_sorted(&content_dir)?
            .into_iter()
            .map(|(rel, _)| rel)
            .collect()
    } else {
        Vec::new()
    };
    let repo_inventory = pre_inventory.or_else(|| {
        if content_dir.exists() {
            let is_md = record.source_type == "local"
                && files.len() == 1
                && files[0].to_ascii_lowercase().ends_with(".md");
            Some(classify_repo(&content_dir, is_md))
        } else {
            None
        }
    });

    Ok(QuarantineDetail {
        item: record,
        scan_report,
        lint_issues,
        files,
        update_diff: None,
        token_delta: None,
        new_findings: Vec::new(),
        repo_inventory,
    })
}

/// Stages a standalone Markdown skill file (max 5 MiB) into `~/.skilldeck/quarantine/<uuid>/src/<name>`
/// with a 30-day TTL and static preflight scan (`v0.6.1` §2.1).
pub fn ingest_markdown_into_quarantine(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    filename: &str,
    content: &str,
) -> Result<QuarantineDetail> {
    const MAX_MD_BYTES: usize = 5 * 1024 * 1024;
    if content.len() > MAX_MD_BYTES {
        return Err(SkillError::InvalidArgs(
            "standalone markdown file exceeds 5 MiB cap".into(),
        ));
    }
    layout.ensure_dirs()?;
    let item_id = new_uuid_v7();
    let item_root = layout.quarantine_item_dir(&item_id);
    let src_dir = item_root.join("src");
    std::fs::create_dir_all(&src_dir)?;
    let safe_label = filename
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let label = if safe_label.is_empty() {
        "SKILL.md".to_string()
    } else if !safe_label.to_ascii_lowercase().ends_with(".md") {
        format!("{}.md", safe_label)
    } else {
        safe_label
    };
    std::fs::write(src_dir.join(&label), content)?;

    let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
    let parsed = parse_skill_md(content);
    let proposed_slug = parsed
        .as_ref()
        .ok()
        .and_then(|p| SkillSlug::parse_lenient(&p.frontmatter.name, Some(&label)).ok())
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| "markdown-skill".to_string());

    let baselines = db.list_baselines_for_skill(&proposed_slug)?;
    let scan_report = scan_skill_dir(&src_dir, &engine, &baselines)?;
    let resolved = registry.resolve_all();
    let lint_issues = if src_dir.join("SKILL.md").is_file() {
        lint_single_skill(&proposed_slug, &src_dir, &[], &resolved, config)
    } else {
        Vec::new()
    };
    let staged_hash = compute_skill_hash(&src_dir)?;
    let now = now_rfc3339();
    let inventory = classify_repo(&src_dir, true);
    let inv_json =
        serde_json::to_string(&inventory).map_err(|e| SkillError::Serialization(e.to_string()))?;

    let record = QuarantineItemRecord {
        id: item_id.clone(),
        proposed_slug,
        source_type: "local".into(),
        source_locator: label.clone(),
        source_url: None,
        source_ref: None,
        source_commit: None,
        source_skill_path: Some(label.clone()),
        staged_hash,
        scan_report_json: serde_json::to_string(&scan_report)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
        risk_grade: scan_report.risk_grade.as_str().to_string(),
        replaces_slug: None,
        created_at: now.clone(),
    };
    db.insert_quarantine_item(&record)?;
    db.upsert_quarantine_entry(&QuarantineEntryRecord {
        id: item_id,
        input_kind: "markdown".into(),
        source_label: label,
        local_path: item_root.to_string_lossy().to_string(),
        size_bytes: content.len() as i64,
        latest_scan_run_id: None,
        created_at: now,
        expires_at: now_plus_days_rfc3339(30),
        repo_inventory_json: Some(inv_json),
    })?;

    build_quarantine_detail(
        layout,
        config,
        registry,
        record,
        Some(scan_report),
        Some(lint_issues),
        Some(inventory),
    )
}

pub fn reject_quarantine_item(db: &VaultDb, layout: &VaultLayout, id: &str) -> Result<bool> {
    validate_single_segment_id(id)?;
    let deleted_legacy = db.delete_quarantine_item(id)?;
    let deleted_entry = db.delete_quarantine_entry(id)?;
    let item_dir = layout.quarantine_item_dir(id);
    if item_dir.exists() {
        remove_materialized_path(&item_dir)?;
    }
    Ok(deleted_legacy || deleted_entry)
}

/// Purges any Quarantine items whose 30-day TTL (`expires_at <= now`) has elapsed (`v0.6.0` §5.2).
pub fn purge_expired_quarantine(db: &VaultDb, layout: &VaultLayout) -> Result<usize> {
    let now = now_rfc3339();
    let expired = db.list_expired_quarantine_entries(&now)?;
    let mut count = 0;
    for item in expired {
        if reject_quarantine_item(db, layout, &item.id)? {
            count += 1;
        }
    }
    Ok(count)
}

fn hardened_git_clone(url: &str, ref_name: Option<&str>, raw_dir: &Path) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");

    #[cfg(windows)]
    let hooks_null = "NUL";
    #[cfg(not(windows))]
    let hooks_null = "/dev/null";

    if url.contains("github.com")
        && let Some(token) = resolve_github_token()
    {
        // Pass token transiently via http.extraHeader without persisting to disk
        use base64_mini::encode_basic_github;
        cmd.args([
            "-c",
            &format!(
                "http.https://github.com/.extraheader=AUTHORIZATION: basic {}",
                encode_basic_github(&token)
            ),
        ]);
    }

    cmd.args([
        "-c",
        "core.symlinks=false",
        "-c",
        &format!("core.hooksPath={}", hooks_null),
        "-c",
        "core.fsmonitor=false",
        "-c",
        "filter.lfs.smudge=",
        "-c",
        "filter.lfs.process=",
        "-c",
        "filter.lfs.required=false",
        "clone",
        "--depth",
        "1",
        "--no-recurse-submodules",
    ]);

    if let Some(r) = ref_name {
        cmd.args(["--branch", r]);
    }

    cmd.arg("--").arg(url).arg(raw_dir);

    let out = cmd
        .output()
        .map_err(|e| SkillError::NetworkOrGit(format!("failed to invoke git: {}", e)))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(SkillError::NetworkOrGit(format!(
            "git clone failed: {}",
            stderr.trim()
        )));
    }

    let rev = Command::new("git")
        .arg("-C")
        .arg(raw_dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| SkillError::NetworkOrGit(format!("git rev-parse HEAD failed: {}", e)))?;
    let sha = String::from_utf8_lossy(&rev.stdout).trim().to_string();

    let dot_git = raw_dir.join(".git");
    if dot_git.exists() {
        let _ = remove_materialized_path(&dot_git);
    }

    Ok(sha)
}

fn enforce_dir_byte_cap(dir: &Path, max_bytes: u64, cleanup_root: &Path) -> Result<()> {
    let mut total: u64 = 0;
    if let Ok(files) = collect_regular_files_sorted(dir) {
        for (_, abs) in files {
            if let Ok(meta) = std::fs::metadata(abs) {
                total = total.saturating_add(meta.len());
                if total > max_bytes {
                    let _ = remove_materialized_path(cleanup_root);
                    return Err(SkillError::ZipSecurity(format!(
                        "cloned repository exceeds {} byte post-clone cap",
                        max_bytes
                    )));
                }
            }
        }
    }
    Ok(())
}

fn resolve_github_token() -> Option<String> {
    for var in ["SKILLDECK_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Some(val.trim().to_string());
        }
    }
    if let Ok(out) = Command::new("gh").args(["auth", "token"]).output()
        && out.status.success()
    {
        let tok = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

mod base64_mini {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode_basic_github(token: &str) -> String {
        let input = format!("x-access-token:{}", token);
        let bytes = input.as_bytes();
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((triple >> 6) & 0x3F) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(triple & 0x3F) as usize] as char
            } else {
                '='
            });
        }
        out
    }
}

/// Extracts `.zip` or `.tar.gz`/`.tgz` archives with strict Zip-Slip, symlink, and bomb protections (Part 3 §1).
pub fn extract_archive_safe(archive_path: &Path, dest: &Path, config: &GlobalConfig) -> Result<()> {
    let lower = archive_path.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(".zip") {
        extract_zip_safe(archive_path, dest, config)
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_targz_safe(archive_path, dest, config)
    } else {
        Err(SkillError::InvalidArgs(format!(
            "unsupported archive format '{}'",
            archive_path.display()
        )))
    }
}

fn extract_zip_safe(archive_path: &Path, dest: &Path, config: &GlobalConfig) -> Result<()> {
    let file = std::fs::File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| SkillError::ZipSecurity(format!("invalid zip archive: {}", e)))?;

    if archive.len() > config.ingest.max_files {
        return Err(SkillError::ZipSecurity(format!(
            "archive contains {} entries, exceeding max_files ({})",
            archive.len(),
            config.ingest.max_files
        )));
    }

    let mut total_written: u64 = 0;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| SkillError::ZipSecurity(format!("zip entry error: {}", e)))?;

        if entry.is_symlink() {
            return Err(SkillError::ZipSecurity(format!(
                "zip symlink entry '{:?}' rejected",
                entry.name()
            )));
        }

        let Some(rel_path) = entry.enclosed_name() else {
            return Err(SkillError::ZipSecurity(format!(
                "zip path traversal entry '{:?}' rejected",
                entry.name()
            )));
        };

        let out_path = dest.join(&rel_path);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
            continue;
        }

        let compressed_size = entry.compressed_size();
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let remaining_total = config.ingest.max_bytes.saturating_sub(total_written);
        let entry_cap = MAX_SINGLE_FILE_BYTES.min(remaining_total) + 1;
        let mut limited = entry.take(entry_cap);
        let mut out_file = std::fs::File::create(&out_path)?;
        let written = std::io::copy(&mut limited, &mut out_file)?;

        if written > MAX_SINGLE_FILE_BYTES {
            return Err(SkillError::ZipSecurity(format!(
                "zip entry '{}' exceeds per-file 25 MiB limit",
                rel_path.display()
            )));
        }
        total_written += written;
        if total_written > config.ingest.max_bytes {
            return Err(SkillError::ZipSecurity(format!(
                "extracted archive exceeds total byte cap ({} bytes)",
                config.ingest.max_bytes
            )));
        }
        if compressed_size > 0 && (written / compressed_size) > MAX_DECOMPRESSION_RATIO {
            return Err(SkillError::ZipSecurity(format!(
                "decompression bomb detected in '{}' (ratio > {}:1)",
                rel_path.display(),
                MAX_DECOMPRESSION_RATIO
            )));
        }
    }

    Ok(())
}

fn extract_targz_safe(archive_path: &Path, dest: &Path, config: &GlobalConfig) -> Result<()> {
    let file = std::fs::File::open(archive_path)?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);
    let mut count = 0usize;
    let mut total_written: u64 = 0;

    let entries = archive
        .entries()
        .map_err(|e| SkillError::ZipSecurity(format!("invalid tar.gz archive: {}", e)))?;

    for item in entries {
        let entry = item.map_err(|e| SkillError::ZipSecurity(format!("tar entry error: {}", e)))?;
        count += 1;
        if count > config.ingest.max_files {
            return Err(SkillError::ZipSecurity(format!(
                "tar.gz exceeds max_files ({})",
                config.ingest.max_files
            )));
        }

        let etype = entry.header().entry_type();
        if !(etype.is_file() || etype.is_dir()) {
            return Err(SkillError::ZipSecurity(
                "tar.gz symlink, hardlink, or special file entry rejected".into(),
            ));
        }

        let raw_rel = entry
            .path()
            .map_err(|e| SkillError::ZipSecurity(format!("tar path error: {}", e)))?
            .to_string_lossy()
            .to_string();
        let rel = validate_skill_rel_path(&raw_rel).map_err(|_| {
            SkillError::ZipSecurity(format!("tar path traversal '{}' rejected", raw_rel))
        })?;

        let out_path = dest.join(rel);
        if etype.is_dir() {
            std::fs::create_dir_all(&out_path)?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let remaining_total = config.ingest.max_bytes.saturating_sub(total_written);
        let entry_cap = MAX_SINGLE_FILE_BYTES.min(remaining_total) + 1;
        let mut limited = entry.take(entry_cap);
        let mut out_file = std::fs::File::create(&out_path)?;
        let written = std::io::copy(&mut limited, &mut out_file)?;
        if written > MAX_SINGLE_FILE_BYTES || total_written + written > config.ingest.max_bytes {
            return Err(SkillError::ZipSecurity(
                "tar.gz extracted size exceeds safety limits".into(),
            ));
        }
        total_written += written;
    }

    Ok(())
}

/// Discovers `SKILL.md` directories up to depth 5 (skipping `.git`, `node_modules`, `target`).
fn discover_skill_dirs(
    root: &Path,
    requested_subpath: Option<&str>,
) -> Result<Vec<(String, PathBuf)>> {
    if let Some(sub) = requested_subpath {
        let clean = validate_skill_rel_path(sub)?;
        let candidate = root.join(&clean);
        let dir = if candidate.is_file() {
            candidate
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| root.to_path_buf())
        } else {
            candidate
        };
        if !dir.join("SKILL.md").is_file() {
            return Err(SkillError::NotFound(format!(
                "SKILL.md not found at requested subpath '{}'",
                sub
            )));
        }
        return Ok(vec![(clean.to_string_lossy().replace('\\', "/"), dir)]);
    }

    let mut found = Vec::new();
    walk_discover(root, String::new(), 0, &mut found)?;
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

fn walk_discover(
    dir: &Path,
    rel_prefix: String,
    depth: usize,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    if dir.join("SKILL.md").is_file() {
        out.push((rel_prefix, dir.to_path_buf()));
        return Ok(());
    }
    if depth >= 5 {
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "node_modules" || name == "target" || name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let next_rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{}/{}", rel_prefix, name)
            };
            walk_discover(&path, next_rel, depth + 1, out)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    #[test]
    fn zip_slip_and_decompression_bomb_rejected() {
        let tmp = tempdir().unwrap();
        let config = GlobalConfig::default();

        // 1. Zip-Slip path traversal
        let slip_zip = tmp.path().join("slip.zip");
        {
            let f = std::fs::File::create(&slip_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("../../evil.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"pwn").unwrap();
            zw.finish().unwrap();
        }
        let dest1 = tmp.path().join("out1");
        let err1 = extract_archive_safe(&slip_zip, &dest1, &config).unwrap_err();
        assert!(matches!(err1, SkillError::ZipSecurity(_)));

        // 2. Decompression bomb (high ratio > 100:1)
        let bomb_zip = tmp.path().join("bomb.zip");
        {
            let f = std::fs::File::create(&bomb_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("SKILL.md", SimpleFileOptions::default())
                .unwrap();
            // 1 MiB of zeroes compresses to ~1 KiB (> 100:1 ratio)
            let zeros = vec![b'A'; 1024 * 1024];
            zw.write_all(&zeros).unwrap();
            zw.finish().unwrap();
        }
        let dest2 = tmp.path().join("out2");
        let err2 = extract_archive_safe(&bomb_zip, &dest2, &config).unwrap_err();
        assert!(matches!(err2, SkillError::ZipSecurity(_)));
    }

    #[test]
    fn full_repo_quarantine_preserves_manifests_and_strips_vendor() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let config = GlobalConfig::default();
        let registry = AdaptersRegistry { targets: vec![] };

        let repo = tmp.path().join("mock-repo");
        std::fs::create_dir_all(repo.join("scripts")).unwrap();
        std::fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
        std::fs::create_dir_all(repo.join("hooks")).unwrap();
        std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
        std::fs::write(
            repo.join(".claude-plugin/marketplace.json"),
            r#"{"name":"demo-mp","plugins":[{"name":"demo-plugin","source":"./"}]}"#,
        )
        .unwrap();
        std::fs::write(repo.join("hooks/hooks.json"), r#"{"hooks":{}}"#).unwrap();
        std::fs::write(
            repo.join("SKILL.md"),
            "---\nname: clean-root\ndescription: ok\n---\nhi\n",
        )
        .unwrap();
        std::fs::write(repo.join("scripts/helper.py"), "print('ok')\n").unwrap();
        std::fs::write(
            repo.join("node_modules/pkg/index.js"),
            "module.exports = 1;\n",
        )
        .unwrap();
        std::fs::write(repo.join("README.md"), "# Repo readme\n").unwrap();

        let outcome = ingest_into_quarantine(
            &db,
            &layout,
            &config,
            &registry,
            &IngestRequest {
                source: repo.to_string_lossy().to_string(),
                source_type: Some("local".into()),
                ref_name: None,
                skill_path: None,
                replaces_slug: None,
                allow_multi: false,
            },
        )
        .unwrap();

        let IngestOutcome::Staged { items } = outcome else {
            panic!("expected staged");
        };
        assert_eq!(items.len(), 1);
        let files = &items[0].files;
        assert!(files.contains(&"SKILL.md".to_string()));
        assert!(files.contains(&".claude-plugin/marketplace.json".to_string()));
        assert!(files.contains(&"hooks/hooks.json".to_string()));
        assert!(files.contains(&"scripts/helper.py".to_string()));
        assert!(files.contains(&"README.md".to_string()));
        assert!(!files.iter().any(|f| f.contains("node_modules")));
        let inv = items[0].repo_inventory.as_ref().expect("repo_inventory");
        assert_eq!(inv.detected_kind, "plugin");
        assert_eq!(inv.marketplace_name.as_deref(), Some("demo-mp"));
        assert_eq!(inv.marketplace_plugins, vec!["demo-plugin".to_string()]);
    }

    #[test]
    fn ingest_allows_skill_less_mcp_repo() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let config = GlobalConfig::default();
        let registry = AdaptersRegistry { targets: vec![] };

        let repo = tmp.path().join("mcp-repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(
            repo.join(".mcp.json"),
            r#"{"mcpServers":{"demo":{"command":"npx"}}}"#,
        )
        .unwrap();
        std::fs::write(
            repo.join("package.json"),
            r#"{"name":"demo-mcp","version":"1.0.0"}"#,
        )
        .unwrap();

        let outcome = ingest_into_quarantine(
            &db,
            &layout,
            &config,
            &registry,
            &IngestRequest {
                source: repo.to_string_lossy().to_string(),
                source_type: Some("local".into()),
                ref_name: None,
                skill_path: None,
                replaces_slug: None,
                allow_multi: false,
            },
        )
        .unwrap();
        let IngestOutcome::Staged { items } = outcome else {
            panic!("expected staged");
        };
        assert_eq!(items.len(), 1);
        let inv = items[0].repo_inventory.as_ref().unwrap();
        assert_eq!(inv.detected_kind, "mcp_or_code_repo");
        assert!(inv.mcp_files.contains(&".mcp.json".to_string()));
    }

    #[test]
    fn reject_quarantine_item_blocks_path_traversal() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();

        std::fs::create_dir_all(layout.store_dir()).unwrap();
        let sentinel = layout.store_dir().join("keep-me.txt");
        std::fs::write(&sentinel, "precious").unwrap();

        for bad_id in ["../store", "..", ".", "a/b", r"..\store"] {
            let err = reject_quarantine_item(&db, &layout, bad_id).unwrap_err();
            assert!(matches!(err, SkillError::InvalidArgs(_)));
        }
        assert!(sentinel.is_file());
    }
}
