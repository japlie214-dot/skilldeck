use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use tar::Archive;
use zip::ZipArchive;

use skilldeck_core::{
    AdaptersRegistry, GlobalConfig, ProjectionRecord, QuarantineItemRecord, Result,
    ScanBaselineRecord, SkillError, SkillRecord, SkillSlug, VaultDb, VaultLayout, new_uuid_v7,
    now_rfc3339, parse_skill_md, validate_single_segment_id, validate_skill_rel_path,
};
use skilldeck_lint::{
    LintIssue, RuleEngine, ScanReport, SecurityFinding, Severity, lint_single_skill,
    lint_status_from_issues, scan_skill_dir,
};

use crate::diff::{DirectoryDiff, diff_skill_dirs};
use crate::drift::sync_single_projection;
use crate::fs_ops::{backup_directory, copy_skill_dir, materialize_copy, remove_materialized_path};
use crate::hash::{collect_regular_files_sorted, compute_skill_hash};

const MAX_SINGLE_FILE_BYTES: u64 = 25 * 1024 * 1024; // 25 MiB
const MAX_DECOMPRESSION_RATIO: u64 = 100;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineDetail {
    pub item: QuarantineItemRecord,
    pub scan_report: ScanReport,
    pub lint_issues: Vec<LintIssue>,
    pub files: Vec<String>,
    pub update_diff: Option<DirectoryDiff>,
    pub token_delta: Option<isize>,
    pub new_findings: Vec<SecurityFinding>,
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
            "local" => return Ok(ParsedSource::Local { path: PathBuf::from(trimmed) }),
            "archive" => return Ok(ParsedSource::Archive { path: PathBuf::from(trimmed) }),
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
        return Ok(ParsedSource::Archive { path: p.to_path_buf() });
    }
    if p.exists()
        || trimmed.starts_with('.')
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
    {
        return Ok(ParsedSource::Local { path: p.to_path_buf() });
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
    let raw_dir = quarantine_root.join("raw");
    std::fs::create_dir_all(&raw_dir)?;

    let (source_type, source_locator, source_url, effective_ref, source_commit, default_subpath) =
        match parsed {
            ParsedSource::GitHub {
                locator,
                url,
                ref_name,
                subpath,
            } => {
                let r = req.ref_name.clone().or(ref_name);
                let commit = hardened_git_clone(&url, r.as_deref(), &raw_dir)?;
                ("github".to_string(), locator, Some(url), r, Some(commit), subpath)
            }
            ParsedSource::Git { url, ref_name } => {
                let r = req.ref_name.clone().or(ref_name);
                let commit = hardened_git_clone(&url, r.as_deref(), &raw_dir)?;
                ("git".to_string(), url.clone(), Some(url), r, Some(commit), None)
            }
            ParsedSource::Archive { path } => {
                if !path.is_file() {
                    let _ = remove_materialized_path(&quarantine_root);
                    return Err(SkillError::NotFound(format!(
                        "archive '{}' not found",
                        path.display()
                    )));
                }
                extract_archive_safe(&path, &raw_dir, config)?;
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
                    let _ = remove_materialized_path(&quarantine_root);
                    return Err(SkillError::NotFound(format!(
                        "local skill directory '{}' not found",
                        path.display()
                    )));
                }
                copy_skill_dir(&path, &raw_dir, false)?;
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
    let skill_dirs = discover_skill_dirs(&raw_dir, requested_subpath.as_deref())?;
    if skill_dirs.is_empty() {
        let _ = remove_materialized_path(&quarantine_root);
        return Err(SkillError::NotFound(
            "no SKILL.md found in ingested source".into(),
        ));
    }

    if skill_dirs.len() > 1 && !req.allow_multi && requested_subpath.is_none() {
        let mut candidates = Vec::new();
        for (rel_dir, abs_dir) in &skill_dirs {
            let md = std::fs::read_to_string(abs_dir.join("SKILL.md")).unwrap_or_default();
            let (proposed_slug, description) = if let Ok(p) = parse_skill_md(&md) {
                let folder = abs_dir.file_name().and_then(|n| n.to_str());
                let slug = SkillSlug::parse_lenient(&p.frontmatter.name, folder)
                    .map(|(s, _)| s.to_string())
                    .unwrap_or_else(|_| "skill".into());
                (slug, p.frontmatter.description)
            } else {
                ("unknown".into(), String::new())
            };
            candidates.push(DiscoveredSkillCandidate {
                rel_skill_dir: rel_dir.clone(),
                skill_md_path: if rel_dir.is_empty() {
                    "SKILL.md".into()
                } else {
                    format!("{}/SKILL.md", rel_dir)
                },
                proposed_slug,
                description,
            });
        }
        return Ok(IngestOutcome::NeedsSelection {
            staging_id,
            candidates,
        });
    }

    let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
    let mut staged_details = Vec::new();

    for (idx, (rel_dir, abs_dir)) in skill_dirs.into_iter().enumerate() {
        let item_id = if idx == 0 {
            staging_id.clone()
        } else {
            new_uuid_v7()
        };
        let item_root = layout.quarantine_item_dir(&item_id);
        let staged_dir = item_root.join("staged");
        std::fs::create_dir_all(&staged_dir)?;

        let is_root_skill = rel_dir.is_empty();
        copy_skill_dir(&abs_dir, &staged_dir, is_root_skill)?;

        let folder_hint_dir = if is_root_skill {
            None
        } else {
            Some(abs_dir.as_path())
        };

        let detail = stage_and_scan_item(
            db,
            layout,
            config,
            registry,
            &engine,
            &item_id,
            &staged_dir,
            &source_type,
            &source_locator,
            source_url.as_deref(),
            effective_ref.as_deref(),
            source_commit.as_deref(),
            if is_root_skill {
                Some("SKILL.md".to_string())
            } else {
                Some(format!("{}/SKILL.md", rel_dir))
            },
            req.replaces_slug.as_deref(),
            folder_hint_dir,
        )?;
        staged_details.push(detail);
    }

    // Clean raw_dir once staged copies are created
    let _ = remove_materialized_path(&raw_dir);

    Ok(IngestOutcome::Staged {
        items: staged_details,
    })
}

#[allow(clippy::too_many_arguments)]
fn stage_and_scan_item(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    engine: &RuleEngine,
    item_id: &str,
    staged_dir: &Path,
    source_type: &str,
    source_locator: &str,
    source_url: Option<&str>,
    source_ref: Option<&str>,
    source_commit: Option<&str>,
    source_skill_path: Option<String>,
    replaces_slug: Option<&str>,
    original_abs_dir: Option<&Path>,
) -> Result<QuarantineDetail> {
    let md_path = staged_dir.join("SKILL.md");
    let raw_md = std::fs::read_to_string(&md_path)?;
    let parsed = parse_skill_md(&raw_md)?;
    let folder_hint = original_abs_dir.and_then(|p| p.file_name()).and_then(|n| n.to_str());
    let (slug, _) = SkillSlug::parse_lenient(&parsed.frontmatter.name, folder_hint)?;

    let proposed_slug = replaces_slug
        .map(str::to_string)
        .unwrap_or_else(|| slug.to_string());

    let baselines = db.list_baselines_for_skill(&proposed_slug)?;
    let scan_report = scan_skill_dir(staged_dir, engine, &baselines)?;
    let resolved_targets = registry.resolve_all();
    let lint_issues = lint_single_skill(&proposed_slug, staged_dir, &[], &resolved_targets, config);
    let staged_hash = compute_skill_hash(staged_dir)?;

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

    build_quarantine_detail(db, layout, config, registry, record, Some(scan_report), Some(lint_issues))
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
    build_quarantine_detail(db, layout, config, registry, record, None, None)
}

fn build_quarantine_detail(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    record: QuarantineItemRecord,
    pre_scan: Option<ScanReport>,
    pre_lint: Option<Vec<LintIssue>>,
) -> Result<QuarantineDetail> {
    let staged_dir = layout.quarantine_item_dir(&record.id).join("staged");
    let scan_report = match pre_scan {
        Some(s) => s,
        None => serde_json::from_str(&record.scan_report_json)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
    };
    let lint_issues = match pre_lint {
        Some(l) => l,
        None => {
            let resolved = registry.resolve_all();
            lint_single_skill(&record.proposed_slug, &staged_dir, &[], &resolved, config)
        }
    };
    let files: Vec<String> = if staged_dir.exists() {
        collect_regular_files_sorted(&staged_dir)?
            .into_iter()
            .map(|(rel, _)| rel)
            .collect()
    } else {
        Vec::new()
    };

    let (update_diff, token_delta, new_findings) = if let Some(rep_slug) = &record.replaces_slug {
        let vault_dir = layout.skill_dir(rep_slug);
        if vault_dir.exists() && staged_dir.exists() {
            let diff = diff_skill_dirs(&vault_dir, &staged_dir, "vault", "quarantine")?;
            let old_skill = db.get_skill(rep_slug)?;
            let new_tokens = std::fs::read_to_string(staged_dir.join("SKILL.md"))
                .ok()
                .and_then(|s| parse_skill_md(&s).ok())
                .map(|p| p.body_tokens_est)
                .unwrap_or(0);
            let delta = old_skill.map(|old| new_tokens as isize - old.body_tokens_est as isize);

            let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
            let baselines = db.list_baselines_for_skill(rep_slug)?;
            let old_scan = scan_skill_dir(&vault_dir, &engine, &baselines)?;
            let old_fps: BTreeSet<&str> = old_scan
                .findings
                .iter()
                .map(|f| f.fingerprint.as_str())
                .collect();
            let added_findings: Vec<SecurityFinding> = scan_report
                .findings
                .iter()
                .filter(|f| !f.suppressed && !old_fps.contains(f.fingerprint.as_str()))
                .cloned()
                .collect();

            (Some(diff), delta, added_findings)
        } else {
            (None, None, Vec::new())
        }
    } else {
        (None, None, Vec::new())
    };

    Ok(QuarantineDetail {
        item: record,
        scan_report,
        lint_issues,
        files,
        update_diff,
        token_delta,
        new_findings,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct BaselineAcceptance {
    pub rule_id: String,
    pub fingerprint: String,
    #[serde(default)]
    pub reason: String,
}

/// Approves a quarantined skill into `~/.skilldeck/store/<slug>/`, writes baselines,
/// creates requested global projections, and cleans the quarantine directory.
#[allow(clippy::too_many_arguments)]
pub fn approve_quarantine_item(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    id: &str,
    target_ids: &[String],
    accept_baselines: &[BaselineAcceptance],
    override_slug: Option<&str>,
    confirm_high_risk: bool,
) -> Result<SkillRecord> {
    validate_single_segment_id(id)?;
    let record = db
        .get_quarantine_item(id)?
        .ok_or_else(|| SkillError::NotFound(format!("quarantine item '{}'", id)))?;

    let final_slug = override_slug.unwrap_or(&record.proposed_slug);
    let validated_slug = SkillSlug::parse_strict(final_slug)?;
    let staged_dir = layout.quarantine_item_dir(id).join("staged");
    if !staged_dir.is_dir() {
        return Err(SkillError::NotFound(format!(
            "staged directory for quarantine '{}' missing",
            id
        )));
    }

    // Re-evaluate baselines + scan report
    let now = now_rfc3339();
    let existing_skill = db.get_skill(validated_slug.as_str())?;

    // Check risk grade before persisting baselines if high/critical and not confirmed
    let mut all_baselines = db.list_baselines_for_skill(validated_slug.as_str())?;
    for acc in accept_baselines {
        all_baselines.push(ScanBaselineRecord {
            id: new_uuid_v7(),
            skill_slug: validated_slug.to_string(),
            rule_id: acc.rule_id.clone(),
            fingerprint: acc.fingerprint.clone(),
            reason: acc.reason.clone(),
            accepted_at: now.clone(),
        });
    }

    let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
    let report = scan_skill_dir(&staged_dir, &engine, &all_baselines)?;
    if (report.risk_grade == Severity::High || report.risk_grade == Severity::Critical)
        && !confirm_high_risk
    {
        return Err(SkillError::BlockedByPolicy(format!(
            "quarantine '{}' has unsuppressed {} findings; explicit confirmation required",
            id,
            report.risk_grade.as_str()
        )));
    }

    let vault_dir = layout.skill_dir(validated_slug.as_str());
    if vault_dir.exists() {
        backup_directory(
            &vault_dir,
            &layout.backups_dir(),
            validated_slug.as_str(),
            config.sync.max_backups,
        )?;
    }

    materialize_copy(&staged_dir, &vault_dir, &record.staged_hash)?;

    let raw_md = std::fs::read_to_string(vault_dir.join("SKILL.md"))?;
    let parsed = parse_skill_md(&raw_md)?;
    let resolved_targets = registry.resolve_all();
    let lint_issues = lint_single_skill(
        validated_slug.as_str(),
        &vault_dir,
        target_ids,
        &resolved_targets,
        config,
    );

    let skill_rec = SkillRecord {
        slug: validated_slug.to_string(),
        display_name: parsed.frontmatter.name.clone(),
        description: parsed.frontmatter.description.clone(),
        description_chars: parsed.description_chars,
        body_tokens_est: parsed.body_tokens_est,
        frontmatter_json: serde_json::to_string(&parsed.frontmatter)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
        has_scripts: vault_dir.join("scripts").is_dir(),
        has_openai_yaml: vault_dir.join("agents/openai.yaml").is_file(),
        source_type: record.source_type.clone(),
        source_locator: Some(record.source_locator.clone()),
        source_url: record.source_url.clone(),
        source_ref: record.source_ref.clone(),
        source_commit: record.source_commit.clone(),
        source_skill_path: record.source_skill_path.clone(),
        vault_hash: record.staged_hash.clone(),
        lint_status: lint_status_from_issues(&lint_issues).to_string(),
        risk_grade: report.risk_grade.as_str().to_string(),
        created_at: existing_skill
            .as_ref()
            .map(|s| s.created_at.clone())
            .unwrap_or_else(|| now.clone()),
        updated_at: now.clone(),
    };
    db.upsert_skill(&skill_rec)?;

    for b in all_baselines {
        db.upsert_baseline(&b)?;
    }

    for tid in target_ids {
        if registry.resolve_by_id(tid).is_some() {
            let mut proj = db
                .find_projection(validated_slug.as_str(), tid, "global", None)?
                .unwrap_or_else(|| ProjectionRecord {
                    id: new_uuid_v7(),
                    skill_slug: validated_slug.to_string(),
                    target_id: tid.clone(),
                    scope: "global".into(),
                    project_id: None,
                    enabled: true,
                    sync_mode: config.default_sync_mode().to_string(),
                    git_exclude: false,
                    last_synced_hash: None,
                    live_hash: None,
                    drift_state: "pending".into(),
                    last_synced_at: None,
                });
            proj.enabled = true;
            db.upsert_projection(&proj)?;
            sync_single_projection(db, layout, config, registry, &mut proj)?;
        }
    }

    db.delete_quarantine_item(id)?;
    let _ = remove_materialized_path(&layout.quarantine_item_dir(id));
    db.log_activity(
        "approve",
        Some(validated_slug.as_str()),
        None,
        &format!(
            "approved '{}' from {} (risk: {})",
            validated_slug, record.source_locator, skill_rec.risk_grade
        ),
    )?;

    Ok(skill_rec)
}

pub fn reject_quarantine_item(db: &VaultDb, layout: &VaultLayout, id: &str) -> Result<bool> {
    validate_single_segment_id(id)?;
    let deleted = db.delete_quarantine_item(id)?;
    if deleted {
        let item_dir = layout.quarantine_item_dir(id);
        if item_dir.exists() {
            remove_materialized_path(&item_dir)?;
        }
    }
    Ok(deleted)
}

/// Checks git-sourced skills for newer commits and stages updates into quarantine (without mutating store/).
pub fn check_updates_into_quarantine(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    slug_filter: Option<&str>,
) -> Result<Vec<QuarantineDetail>> {
    let skills = match slug_filter {
        Some(slug) => vec![
            db.get_skill(slug)?
                .ok_or_else(|| SkillError::NotFound(format!("skill '{}'", slug)))?,
        ],
        None => db.list_skills()?,
    };

    let mut staged_updates = Vec::new();
    for skill in skills {
        if skill.source_type != "github" && skill.source_type != "git" {
            continue;
        }
        let Some(url) = skill.source_url.clone() else {
            continue;
        };
        let req = IngestRequest {
            source: url,
            source_type: Some("git".into()),
            ref_name: skill.source_ref.clone(),
            skill_path: skill
                .source_skill_path
                .as_deref()
                .and_then(|p| p.strip_suffix("/SKILL.md"))
                .map(str::to_string),
            replaces_slug: Some(skill.slug.clone()),
            allow_multi: false,
        };
        if let Ok(IngestOutcome::Staged { mut items }) =
            ingest_into_quarantine(db, layout, config, registry, &req)
            && let Some(item) = items.pop()
        {
            if item.item.staged_hash == skill.vault_hash {
                // Identical to vault: discard no-op quarantine entry
                let _ = reject_quarantine_item(db, layout, &item.item.id);
            } else {
                staged_updates.push(item);
            }
        }
    }
    Ok(staged_updates)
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
        let rel = validate_skill_rel_path(&raw_rel)
            .map_err(|_| SkillError::ZipSecurity(format!("tar path traversal '{}' rejected", raw_rel)))?;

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
fn discover_skill_dirs(root: &Path, requested_subpath: Option<&str>) -> Result<Vec<(String, PathBuf)>> {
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
            zw.start_file("../../evil.txt", SimpleFileOptions::default()).unwrap();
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
            zw.start_file("SKILL.md", SimpleFileOptions::default()).unwrap();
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
    fn root_skill_allowlist_strips_repo_scaffolding() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let config = GlobalConfig::default();
        let registry = AdaptersRegistry { targets: vec![] };

        let repo = tmp.path().join("mock-repo");
        std::fs::create_dir_all(repo.join("scripts")).unwrap();
        std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        std::fs::write(repo.join("SKILL.md"), "---\nname: clean-root\ndescription: ok\n---\nhi\n").unwrap();
        std::fs::write(repo.join("scripts/helper.py"), "print('ok')\n").unwrap();
        std::fs::write(repo.join("node_modules/pkg/index.js"), "module.exports = 1;\n").unwrap();
        std::fs::write(repo.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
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
        assert!(files.contains(&"scripts/helper.py".to_string()));
        assert!(!files.iter().any(|f| f.contains("node_modules")));
        assert!(!files.iter().any(|f| f.contains(".github")));
        assert!(!files.contains(&"README.md".to_string()));
    }

    #[test]
    fn reject_quarantine_item_blocks_path_traversal() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();

        let sentinel = layout.store_dir().join("keep-me.txt");
        std::fs::write(&sentinel, "precious").unwrap();

        for bad_id in ["../store", "..", ".", "a/b", r"..\store"] {
            let err = reject_quarantine_item(&db, &layout, bad_id).unwrap_err();
            assert!(matches!(err, SkillError::InvalidArgs(_)));
        }
        assert!(sentinel.is_file());
    }
}
