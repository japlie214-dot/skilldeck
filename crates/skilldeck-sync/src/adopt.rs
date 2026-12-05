use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use skilldeck_core::{
    AdaptersRegistry, GlobalConfig, ProjectionRecord, ResolvedTarget, Result, SkillError,
    SkillRecord, SkillSlug, SlugWarning, VaultDb, VaultLayout, expand_tilde, new_uuid_v7,
    normalize_path_key, now_rfc3339, parse_skill_md,
};
use skilldeck_lint::{RuleEngine, SecurityFinding, Severity, scan_skill_dir};

use crate::diff::{DirectoryDiff, diff_skill_dirs};
use crate::fs_ops::copy_skill_dir;
use crate::hash::compute_skill_hash;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredInstance {
    pub target_id: String,
    pub target_label: String,
    pub scope: String,
    pub project_id: Option<String>,
    pub folder_name: String,
    pub path: String,
    pub hash: String,
    pub display_name: String,
    pub description: String,
    #[serde(default)]
    pub description_chars: usize,
    pub body_tokens_est: usize,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub risk_grade: Severity,
    #[serde(default)]
    pub findings: Vec<SecurityFinding>,
    pub warnings: Vec<SlugWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdoptReadyGroup {
    pub slug: String,
    pub canonical_hash: String,
    pub instances: Vec<DiscoveredInstance>,
    pub already_in_vault: bool,
    pub overlap_warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdoptConflictGroup {
    pub slug: String,
    pub instances: Vec<DiscoveredInstance>,
    pub diffs: Vec<DirectoryDiff>,
    pub overlap_warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdoptScanResult {
    pub ready: Vec<AdoptReadyGroup>,
    pub conflicts: Vec<AdoptConflictGroup>,
    pub skipped_invalid: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdoptSelection {
    pub slug: String,
    pub chosen_path: String,
    pub target_slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdoptApplyResult {
    pub adopted_slugs: Vec<String>,
    pub created_projections: usize,
}

/// Crawls detected global targets (and optional registered projects) to find unmanaged skills (Part 2 §5).
pub fn scan_adoptable(
    db: &VaultDb,
    registry: &AdaptersRegistry,
    include_projects: bool,
) -> Result<AdoptScanResult> {
    let resolved = registry.resolve_all();
    let engine = RuleEngine::load_with_user_dir(None)?;
    let mut grouped: BTreeMap<String, Vec<DiscoveredInstance>> = BTreeMap::new();
    let mut skipped_invalid = Vec::new();

    let mut seen_global_dirs: BTreeSet<(String, String)> = BTreeSet::new();
    for target in &resolved {
        let mut dirs = Vec::new();
        if target.resolved_global_dir.is_dir() {
            dirs.push(target.resolved_global_dir.clone());
        }
        if !target.def.user_overrode_global_dir {
            for fb in &target.def.fallback_global_dirs {
                let fb_path = expand_tilde(fb);
                if fb_path.is_dir() {
                    dirs.push(fb_path);
                }
            }
        }
        for dir in dirs {
            let norm = normalize_path_key(&dir);
            if seen_global_dirs.insert((target.def.id.clone(), norm)) {
                crawl_target_root(
                    &dir,
                    target,
                    "global",
                    None,
                    &engine,
                    &mut grouped,
                    &mut skipped_invalid,
                )?;
            }
        }
    }

    if include_projects {
        for project in db.list_projects()? {
            let proj_root = Path::new(&project.display_path);
            if !proj_root.is_dir() {
                continue;
            }
            let mut seen_proj_dirs = BTreeSet::new();
            for target in &resolved {
                let dir = target.project_skills_dir(proj_root);
                if dir.is_dir() && seen_proj_dirs.insert((target.def.id.clone(), dir.clone())) {
                    crawl_target_root(
                        &dir,
                        target,
                        "project",
                        Some(project.id.clone()),
                        &engine,
                        &mut grouped,
                        &mut skipped_invalid,
                    )?;
                }
            }
        }
    }

    let mut ready = Vec::new();
    let mut conflicts = Vec::new();

    for (slug, instances) in grouped {
        let overlap_warnings = compute_overlap_warnings(&slug, &instances, &resolved);
        let unique_hashes: BTreeSet<&str> = instances.iter().map(|i| i.hash.as_str()).collect();
        let existing_vault = db.get_skill(&slug)?;

        let matches_vault = existing_vault
            .as_ref()
            .is_some_and(|v| unique_hashes.len() == 1 && unique_hashes.contains(v.vault_hash.as_str()));

        // Filter out already-tracked projections if vault already has identical copy
        if matches_vault {
            let all_tracked = instances.iter().all(|inst| {
                db.find_projection(&slug, &inst.target_id, &inst.scope, inst.project_id.as_deref())
                    .ok()
                    .flatten()
                    .is_some()
            });
            if all_tracked {
                continue;
            }
        }

        if unique_hashes.len() == 1
            && existing_vault
                .as_ref()
                .is_none_or(|v| unique_hashes.contains(v.vault_hash.as_str()))
        {
            ready.push(AdoptReadyGroup {
                slug,
                canonical_hash: instances[0].hash.clone(),
                instances,
                already_in_vault: existing_vault.is_some(),
                overlap_warnings,
            });
        } else {
            let mut diffs = Vec::new();
            if instances.len() >= 2 {
                let base = &instances[0];
                for other in &instances[1..] {
                    if other.hash != base.hash {
                        diffs.push(diff_skill_dirs(
                            Path::new(&base.path),
                            Path::new(&other.path),
                            &format!("{}:{}", base.target_id, base.folder_name),
                            &format!("{}:{}", other.target_id, other.folder_name),
                        )?);
                    }
                }
            }
            conflicts.push(AdoptConflictGroup {
                slug,
                instances,
                diffs,
                overlap_warnings,
            });
        }
    }

    Ok(AdoptScanResult {
        ready,
        conflicts,
        skipped_invalid,
    })
}

fn crawl_target_root(
    root: &Path,
    target: &ResolvedTarget,
    scope: &str,
    project_id: Option<String>,
    engine: &RuleEngine,
    grouped: &mut BTreeMap<String, Vec<DiscoveredInstance>>,
    skipped_invalid: &mut Vec<String>,
) -> Result<()> {
    let entries = std::fs::read_dir(root)?;
    for entry in entries.flatten() {
        let folder_name = entry.file_name().to_string_lossy().to_string();
        if target.is_ignored_subdir(&folder_name)
            || folder_name.starts_with(".skilldeck-tmp-")
            || folder_name.starts_with(".skilldeck-old-")
            || folder_name.starts_with('.')
        {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }

        let raw = match std::fs::read_to_string(&skill_md) {
            Ok(s) => s,
            Err(e) => {
                skipped_invalid.push(format!("{}: read error ({})", path.display(), e));
                continue;
            }
        };
        let parsed = match parse_skill_md(&raw) {
            Ok(p) => p,
            Err(e) => {
                skipped_invalid.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };
        let (slug, warnings) = match SkillSlug::parse_lenient(&parsed.frontmatter.name, Some(&folder_name)) {
            Ok(res) => res,
            Err(e) => {
                skipped_invalid.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };
        let hash = match compute_skill_hash(&path) {
            Ok(h) => h,
            Err(e) => {
                skipped_invalid.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };

        let (risk_grade, findings) = match scan_skill_dir(&path, engine, &[]) {
            Ok(rep) => (rep.risk_grade, rep.findings),
            Err(_) => (Severity::Clean, Vec::new()),
        };
        let creator = parsed
            .frontmatter
            .creator_hint()
            .unwrap_or_else(|| "You (Local)".into());

        grouped.entry(slug.to_string()).or_default().push(DiscoveredInstance {
            target_id: target.def.id.clone(),
            target_label: target.def.label.clone(),
            scope: scope.to_string(),
            project_id: project_id.clone(),
            folder_name,
            path: path.to_string_lossy().to_string(),
            hash,
            display_name: parsed.frontmatter.name,
            description: parsed.frontmatter.description,
            description_chars: parsed.description_chars,
            body_tokens_est: parsed.body_tokens_est,
            creator,
            risk_grade,
            findings,
            warnings,
        });
    }
    Ok(())
}

fn compute_overlap_warnings(
    slug: &str,
    instances: &[DiscoveredInstance],
    resolved: &[ResolvedTarget],
) -> Vec<String> {
    let active_targets: BTreeSet<&str> = instances.iter().map(|i| i.target_id.as_str()).collect();
    let mut warnings = Vec::new();
    for t in resolved {
        if !t.detected {
            continue;
        }
        let mut sources = Vec::new();
        if active_targets.contains(t.def.id.as_str()) {
            sources.push(t.def.id.as_str());
        }
        for also in &t.def.also_reads_targets {
            if active_targets.contains(also.as_str()) {
                sources.push(also.as_str());
            }
        }
        if sources.len() >= 2 {
            warnings.push(format!(
                "target '{}' reads multiple active locations ({}) for '{}'",
                t.def.id,
                sources.join(" + "),
                slug
            ));
        }
    }
    warnings
}

/// Imports selected discovered skills into `~/.skilldeck/store/` and links synced projections.
pub fn apply_adopt(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    scan: &AdoptScanResult,
    selections: &[AdoptSelection],
) -> Result<AdoptApplyResult> {
    layout.ensure_dirs()?;
    let mut adopted_slugs = Vec::new();
    let mut created_projections = 0;

    // Auto-import all ready groups if selections is empty or explicitly matched
    for group in &scan.ready {
        let explicit = selections.iter().find(|s| s.slug == group.slug);
        if !selections.is_empty() && explicit.is_none() {
            continue;
        }
        let target_slug = explicit
            .and_then(|s| s.target_slug.as_deref())
            .unwrap_or(&group.slug);
        let validated = SkillSlug::parse_strict(target_slug)?;
        let src = PathBuf::from(&group.instances[0].path);
        import_into_vault_and_project(db, layout, config, &validated, &src, &group.instances)?;
        adopted_slugs.push(validated.to_string());
        created_projections += group.instances.len();
    }

    // Apply explicit conflict resolutions
    for sel in selections {
        let Some(conflict) = scan.conflicts.iter().find(|c| c.slug == sel.slug) else {
            continue;
        };
        let chosen = conflict
            .instances
            .iter()
            .find(|i| i.path == sel.chosen_path)
            .ok_or_else(|| {
                SkillError::NotFound(format!("chosen instance path '{}'", sel.chosen_path))
            })?;
        let final_slug = sel.target_slug.as_deref().unwrap_or(&conflict.slug);
        let validated = SkillSlug::parse_strict(final_slug)?;

        let matching_instances: Vec<DiscoveredInstance> = conflict
            .instances
            .iter()
            .filter(|i| i.hash == chosen.hash)
            .cloned()
            .collect();

        import_into_vault_and_project(
            db,
            layout,
            config,
            &validated,
            Path::new(&chosen.path),
            &matching_instances,
        )?;
        adopted_slugs.push(validated.to_string());
        created_projections += matching_instances.len();
    }

    Ok(AdoptApplyResult {
        adopted_slugs,
        created_projections,
    })
}

fn import_into_vault_and_project(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    slug: &SkillSlug,
    src_dir: &Path,
    instances: &[DiscoveredInstance],
) -> Result<()> {
    let vault_dir = layout.skill_dir(slug.as_str());
    if !vault_dir.exists() {
        copy_skill_dir(src_dir, &vault_dir, false)?;
    }

    let raw = std::fs::read_to_string(vault_dir.join("SKILL.md"))?;
    let parsed = parse_skill_md(&raw)?;
    let hash = compute_skill_hash(&vault_dir)?;
    let now = now_rfc3339();

    let existing = db.get_skill(slug.as_str())?;
    let created_at = existing
        .as_ref()
        .map(|s| s.created_at.clone())
        .unwrap_or_else(|| now.clone());

    db.upsert_skill(&SkillRecord {
        slug: slug.to_string(),
        display_name: parsed.frontmatter.name.clone(),
        description: parsed.frontmatter.description.clone(),
        description_chars: parsed.description_chars,
        body_tokens_est: parsed.body_tokens_est,
        frontmatter_json: serde_json::to_string(&parsed.frontmatter)
            .map_err(|e| SkillError::Serialization(e.to_string()))?,
        has_scripts: vault_dir.join("scripts").is_dir(),
        has_openai_yaml: vault_dir.join("agents/openai.yaml").is_file(),
        source_type: "adopted".into(),
        source_locator: Some(src_dir.to_string_lossy().to_string()),
        source_url: None,
        source_ref: None,
        source_commit: None,
        source_skill_path: None,
        vault_hash: hash.clone(),
        lint_status: "clean".into(),
        risk_grade: "clean".into(),
        created_at,
        updated_at: now.clone(),
    })?;

    for inst in instances {
        db.upsert_projection(&ProjectionRecord {
            id: new_uuid_v7(),
            skill_slug: slug.to_string(),
            target_id: inst.target_id.clone(),
            scope: inst.scope.clone(),
            project_id: inst.project_id.clone(),
            enabled: true,
            sync_mode: config.default_sync_mode().to_string(),
            git_exclude: false,
            last_synced_hash: Some(hash.clone()),
            live_hash: Some(inst.hash.clone()),
            drift_state: if inst.hash == hash {
                "synced".into()
            } else {
                "target_modified".into()
            },
            last_synced_at: Some(now.clone()),
        })?;
    }

    db.log_activity(
        "adopt",
        Some(slug.as_str()),
        None,
        &format!("adopted '{}' from {} target(s)", slug, instances.len()),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn adopt_deduplicates_identical_and_flags_divergent() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let config = GlobalConfig::default();

        let t_claude = tmp.path().join("claude");
        let t_agents = tmp.path().join("agents");
        std::fs::create_dir_all(t_claude.join("shared-skill")).unwrap();
        std::fs::create_dir_all(t_agents.join("shared-skill")).unwrap();
        std::fs::write(
            t_claude.join("shared-skill/SKILL.md"),
            "---\nname: shared-skill\ndescription: same\n---\nsame",
        )
        .unwrap();
        std::fs::write(
            t_agents.join("shared-skill/SKILL.md"),
            "---\nname: shared-skill\ndescription: same\n---\nsame",
        )
        .unwrap();

        // Ignored subdir must be skipped
        std::fs::create_dir_all(t_claude.join("synced/ignored")).unwrap();
        std::fs::write(
            t_claude.join("synced/ignored/SKILL.md"),
            "---\nname: ignored\ndescription: cloud\n---\n",
        )
        .unwrap();

        // Divergent copy
        std::fs::create_dir_all(t_claude.join("divergent")).unwrap();
        std::fs::create_dir_all(t_agents.join("divergent")).unwrap();
        std::fs::write(
            t_claude.join("divergent/SKILL.md"),
            "---\nname: divergent\ndescription: A\n---\nalpha",
        )
        .unwrap();
        std::fs::write(
            t_agents.join("divergent/SKILL.md"),
            "---\nname: divergent\ndescription: B\n---\nbeta",
        )
        .unwrap();

        let adapters_toml = layout.adapters_toml();
        std::fs::write(
            &adapters_toml,
            format!(
                r#"version = 1
[[targets]]
id = "claude"
global_dir = "{}"
ignored_subdirs = ["synced"]

[[targets]]
id = "universal_agents"
global_dir = "{}"
"#,
                t_claude.to_string_lossy().replace('\\', "/"),
                t_agents.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();

        let mut registry = AdaptersRegistry { targets: Vec::new() };
        let parsed_reg = AdaptersRegistry::load(&adapters_toml).unwrap();
        registry.targets = parsed_reg
            .targets
            .into_iter()
            .filter(|t| t.id == "claude" || t.id == "universal_agents")
            .collect();
        let scan = scan_adoptable(&db, &registry, false).unwrap();

        assert_eq!(scan.ready.len(), 1);
        assert_eq!(scan.ready[0].slug, "shared-skill");
        assert_eq!(scan.ready[0].instances.len(), 2);

        assert_eq!(scan.conflicts.len(), 1);
        assert_eq!(scan.conflicts[0].slug, "divergent");
        assert_eq!(scan.conflicts[0].diffs.len(), 1);

        let res = apply_adopt(&db, &layout, &config, &scan, &[]).unwrap();
        assert_eq!(res.adopted_slugs, vec!["shared-skill"]);
        assert_eq!(res.created_projections, 2);
    }
}
