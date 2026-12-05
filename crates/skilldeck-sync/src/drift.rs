use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

use skilldeck_core::{
    AdaptersRegistry, GlobalConfig, ProjectionRecord, ResolvedTarget, Result, SkillError,
    VaultDb, VaultLayout, now_rfc3339, parse_skill_md,
};

use crate::codex::apply_codex_config_toggle;
use crate::fs_ops::{
    backup_directory, copy_skill_dir, materialize_copy, materialize_symlink,
    remove_materialized_path,
};
use crate::git_exclude::sync_managed_git_exclude;
use crate::hash::compute_skill_hash;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolveAction {
    Promote,
    Revert,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileSummary {
    pub checked: usize,
    pub synced: usize,
    pub pending: usize,
    pub vault_ahead: usize,
    pub target_modified: usize,
    pub conflict: usize,
    pub missing: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncBlockedItem {
    pub projection_id: String,
    pub skill_slug: String,
    pub target_id: String,
    pub scope: String,
    pub drift_state: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSummary {
    pub dry_run: bool,
    pub pushed: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub blocked_conflicts: Vec<SyncBlockedItem>,
    pub warnings: Vec<String>,
}

/// Evaluates the 9-row Three-Way Drift Reconciliation State Machine (Part 2 §4).
pub fn compute_drift_state(
    enabled: bool,
    vault_hash: &str,
    last_synced_hash: Option<&str>,
    target_hash: Option<&str>,
) -> &'static str {
    match (enabled, target_hash, last_synced_hash) {
        (true, None, None) => "pending",
        (true, None, Some(_)) => "missing",
        (true, Some(t), Some(l)) => {
            if vault_hash == l && t == l {
                "synced"
            } else if vault_hash != l && t == l {
                "vault_ahead"
            } else if vault_hash == l && t != l {
                "target_modified"
            } else {
                "conflict"
            }
        }
        (true, Some(t), None) => {
            if t == vault_hash {
                "synced"
            } else {
                "target_modified"
            }
        }
        (false, Some(t), Some(l)) if t == l => "pending",
        (false, Some(_), None) => "pending",
        (false, Some(_), Some(_)) => "target_modified",
        (false, None, _) => "synced",
    }
}

pub fn resolve_target_skill_dir(
    db: &VaultDb,
    proj: &ProjectionRecord,
    target: &ResolvedTarget,
) -> Result<PathBuf> {
    if proj.scope == "global" {
        Ok(target.resolved_global_dir.join(&proj.skill_slug))
    } else {
        let project_id = proj.project_id.as_deref().ok_or_else(|| {
            SkillError::InvalidArgs("project-scoped projection missing project_id".into())
        })?;
        let project = db
            .get_project(project_id)?
            .ok_or_else(|| SkillError::NotFound(format!("project '{}'", project_id)))?;
        Ok(target
            .project_skills_dir(std::path::Path::new(&project.display_path))
            .join(&proj.skill_slug))
    }
}

/// Read-only reconciliation of hash states (`V`, `L`, `T`) across projections. Never mutates skill files.
pub fn reconcile_all(
    db: &VaultDb,
    layout: &VaultLayout,
    registry: &AdaptersRegistry,
    scope: Option<&str>,
    project_id: Option<&str>,
) -> Result<ReconcileSummary> {
    let mut projections = db.list_projections(scope, project_id)?;
    let mut summary = ReconcileSummary {
        checked: 0,
        synced: 0,
        pending: 0,
        vault_ahead: 0,
        target_modified: 0,
        conflict: 0,
        missing: 0,
    };

    for proj in &mut projections {
        let Some(skill) = db.get_skill(&proj.skill_slug)? else {
            continue;
        };
        let Some(target) = registry.resolve_by_id(&proj.target_id) else {
            continue;
        };

        let vault_skill_dir = layout.skill_dir(&skill.slug);
        let live_vault_hash = if vault_skill_dir.exists() {
            compute_skill_hash(&vault_skill_dir)?
        } else {
            skill.vault_hash.clone()
        };

        let target_skill_dir = resolve_target_skill_dir(db, proj, &target)?;
        let live_target_hash = if target_skill_dir.exists() {
            Some(compute_skill_hash(&target_skill_dir)?)
        } else {
            None
        };

        let new_state = if proj.sync_mode == "codex_config" {
            if live_target_hash.is_none() && proj.enabled {
                "missing"
            } else {
                compute_drift_state(
                    true,
                    &live_vault_hash,
                    proj.last_synced_hash.as_deref(),
                    live_target_hash.as_deref(),
                )
            }
        } else {
            compute_drift_state(
                proj.enabled,
                &live_vault_hash,
                proj.last_synced_hash.as_deref(),
                live_target_hash.as_deref(),
            )
        };

        proj.live_hash = live_target_hash;
        proj.drift_state = new_state.to_string();
        db.upsert_projection(proj)?;

        summary.checked += 1;
        match new_state {
            "synced" => summary.synced += 1,
            "pending" => summary.pending += 1,
            "vault_ahead" => summary.vault_ahead += 1,
            "target_modified" => summary.target_modified += 1,
            "conflict" => summary.conflict += 1,
            "missing" => summary.missing += 1,
            _ => {}
        }
    }

    Ok(summary)
}

/// Synchronizes all safe projections, blocking `target_modified` and `conflict` without silent overwrites.
#[allow(clippy::too_many_arguments)]
pub fn sync_all(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    scope: Option<&str>,
    project_id: Option<&str>,
    target_filter: Option<&str>,
    dry_run: bool,
) -> Result<SyncSummary> {
    reconcile_all(db, layout, registry, scope, project_id)?;

    let projections = db.list_projections(scope, project_id)?;
    let mut summary = SyncSummary {
        dry_run,
        pushed: 0,
        removed: 0,
        unchanged: 0,
        blocked_conflicts: Vec::new(),
        warnings: Vec::new(),
    };
    let mut touched_projects: BTreeSet<String> = BTreeSet::new();

    for mut proj in projections {
        if let Some(tf) = target_filter
            && proj.target_id != tf
        {
            continue;
        }
        let Some(target) = registry.resolve_by_id(&proj.target_id) else {
            summary
                .warnings
                .push(format!("unknown target_id '{}' skipped", proj.target_id));
            continue;
        };

        match proj.drift_state.as_str() {
            "synced" => {
                summary.unchanged += 1;
            }
            "target_modified" | "conflict" => {
                summary.blocked_conflicts.push(SyncBlockedItem {
                    projection_id: proj.id.clone(),
                    skill_slug: proj.skill_slug.clone(),
                    target_id: proj.target_id.clone(),
                    scope: proj.scope.clone(),
                    drift_state: proj.drift_state.clone(),
                    reason: if proj.enabled {
                        "target has unsaved local edits; choose promote or revert".into()
                    } else {
                        "target has unsaved local edits; resolve before removing".into()
                    },
                });
            }
            "pending" | "missing" | "vault_ahead" => {
                if !dry_run {
                    apply_safe_projection_sync(db, layout, config, &target, &mut proj)?;
                    if let Some(pid) = &proj.project_id {
                        touched_projects.insert(pid.clone());
                    }
                }
                if proj.enabled {
                    summary.pushed += 1;
                } else {
                    summary.removed += 1;
                }
            }
            _ => {}
        }
    }

    if !dry_run {
        for pid in touched_projects {
            refresh_project_git_exclude(db, registry, &pid)?;
        }
        db.log_activity(
            "sync",
            None,
            target_filter,
            &format!(
                "sync {} (pushed: {}, removed: {}, blocked: {})",
                if dry_run { "dry-run" } else { "completed" },
                summary.pushed,
                summary.removed,
                summary.blocked_conflicts.len()
            ),
        )?;
    }

    Ok(summary)
}

pub fn sync_single_projection(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    proj: &mut ProjectionRecord,
) -> Result<()> {
    let target = registry
        .resolve_by_id(&proj.target_id)
        .ok_or_else(|| SkillError::NotFound(format!("target '{}'", proj.target_id)))?;

    let vault_dir = layout.skill_dir(&proj.skill_slug);
    let vault_hash = compute_skill_hash(&vault_dir)?;
    let target_dir = resolve_target_skill_dir(db, proj, &target)?;
    let live_target = if target_dir.exists() {
        Some(compute_skill_hash(&target_dir)?)
    } else {
        None
    };

    let state = compute_drift_state(
        proj.enabled,
        &vault_hash,
        proj.last_synced_hash.as_deref(),
        live_target.as_deref(),
    );
    proj.live_hash = live_target;
    proj.drift_state = state.to_string();
    db.upsert_projection(proj)?;

    if state == "target_modified" || state == "conflict" {
        return Err(SkillError::BlockedByPolicy(format!(
            "projection for '{}' on '{}' is in '{}' state; run resolve --promote or --revert",
            proj.skill_slug, proj.target_id, state
        )));
    }

    if state != "synced" {
        apply_safe_projection_sync(db, layout, config, &target, proj)?;
    }
    if let Some(pid) = &proj.project_id {
        refresh_project_git_exclude(db, registry, pid)?;
    }
    Ok(())
}

fn apply_safe_projection_sync(
    db: &VaultDb,
    layout: &VaultLayout,
    _config: &GlobalConfig,
    target: &ResolvedTarget,
    proj: &mut ProjectionRecord,
) -> Result<()> {
    let vault_dir = layout.skill_dir(&proj.skill_slug);
    let vault_hash = compute_skill_hash(&vault_dir)?;
    let target_dir = resolve_target_skill_dir(db, proj, target)?;

    if proj.sync_mode == "codex_config" {
        let codex_cfg = target.resolved_codex_config_path.as_ref().ok_or_else(|| {
            SkillError::Config(format!(
                "target '{}' does not declare codex_config_path",
                target.def.id
            ))
        })?;
        if !target_dir.exists()
            || (compute_skill_hash(&target_dir)? != vault_hash && proj.drift_state == "vault_ahead")
        {
            materialize_copy(&vault_dir, &target_dir, &vault_hash)?;
        }
        apply_codex_config_toggle(codex_cfg, &target_dir.join("SKILL.md"), proj.enabled)?;
        proj.last_synced_hash = Some(vault_hash.clone());
        proj.live_hash = Some(vault_hash);
        proj.drift_state = "synced".into();
        proj.last_synced_at = Some(now_rfc3339());
        db.upsert_projection(proj)?;
        return Ok(());
    }

    if proj.enabled {
        match proj.sync_mode.as_str() {
            "copy" => materialize_copy(&vault_dir, &target_dir, &vault_hash)?,
            "symlink" => materialize_symlink(&vault_dir, &target_dir, false)?,
            other => {
                return Err(SkillError::InvalidArgs(format!(
                    "unsupported sync_mode '{}'",
                    other
                )));
            }
        }
        proj.last_synced_hash = Some(vault_hash.clone());
        proj.live_hash = Some(vault_hash);
        proj.drift_state = "synced".into();
        proj.last_synced_at = Some(now_rfc3339());
    } else {
        remove_materialized_path(&target_dir)?;
        proj.last_synced_hash = None;
        proj.live_hash = None;
        proj.drift_state = "synced".into();
        proj.last_synced_at = Some(now_rfc3339());
    }
    db.upsert_projection(proj)?;
    Ok(())
}

/// Explicitly resolves a `target_modified` or `conflict` projection via Promote (`T -> V`) or Revert (`V -> T`).
pub fn resolve_drift(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    projection_id: &str,
    action: ResolveAction,
) -> Result<ProjectionRecord> {
    let mut proj = db
        .get_projection(projection_id)?
        .ok_or_else(|| SkillError::NotFound(format!("projection '{}'", projection_id)))?;
    let target = registry
        .resolve_by_id(&proj.target_id)
        .ok_or_else(|| SkillError::NotFound(format!("target '{}'", proj.target_id)))?;

    let vault_dir = layout.skill_dir(&proj.skill_slug);
    let target_dir = resolve_target_skill_dir(db, &proj, &target)?;

    match action {
        ResolveAction::Promote => {
            if !target_dir.exists() {
                return Err(SkillError::NotFound(format!(
                    "target skill directory '{}' missing; cannot promote",
                    target_dir.display()
                )));
            }
            backup_directory(
                &vault_dir,
                &layout.backups_dir(),
                &format!("{}-vault", proj.skill_slug),
                config.sync.max_backups,
            )?;
            let target_hash = compute_skill_hash(&target_dir)?;
            let tmp_vault = layout
                .quarantine_dir()
                .join(format!("promote-{}", skilldeck_core::new_uuid_v7()));
            copy_skill_dir(&target_dir, &tmp_vault, false)?;
            materialize_copy(&tmp_vault, &vault_dir, &target_hash)?;
            let _ = remove_materialized_path(&tmp_vault);

            // Re-parse SKILL.md to refresh vault metadata
            if let Ok(raw) = std::fs::read_to_string(vault_dir.join("SKILL.md"))
                && let Ok(parsed) = parse_skill_md(&raw)
                && let Some(mut rec) = db.get_skill(&proj.skill_slug)?
            {
                rec.display_name = parsed.frontmatter.name.clone();
                rec.description = parsed.frontmatter.description.clone();
                rec.description_chars = parsed.description_chars;
                rec.body_tokens_est = parsed.body_tokens_est;
                rec.frontmatter_json = serde_json::to_string(&parsed.frontmatter)
                    .map_err(|e| SkillError::Serialization(e.to_string()))?;
                rec.has_scripts = vault_dir.join("scripts").is_dir();
                rec.has_openai_yaml = vault_dir.join("agents/openai.yaml").is_file();
                rec.vault_hash = target_hash.clone();
                rec.updated_at = now_rfc3339();
                db.upsert_skill(&rec)?;
            }

            proj.last_synced_hash = Some(target_hash.clone());
            proj.live_hash = Some(target_hash);
            proj.drift_state = "synced".into();
            proj.last_synced_at = Some(now_rfc3339());
            db.upsert_projection(&proj)?;
            db.log_activity(
                "promote",
                Some(&proj.skill_slug),
                Some(&proj.target_id),
                &format!("promoted target edits to vault for '{}'", proj.skill_slug),
            )?;
        }
        ResolveAction::Revert => {
            if target_dir.exists() {
                backup_directory(
                    &target_dir,
                    &layout.backups_dir(),
                    &format!("{}-{}", proj.skill_slug, proj.target_id),
                    config.sync.max_backups,
                )?;
            }
            if proj.enabled {
                let vault_hash = compute_skill_hash(&vault_dir)?;
                materialize_copy(&vault_dir, &target_dir, &vault_hash)?;
                proj.last_synced_hash = Some(vault_hash.clone());
                proj.live_hash = Some(vault_hash);
            } else {
                remove_materialized_path(&target_dir)?;
                proj.last_synced_hash = None;
                proj.live_hash = None;
            }
            proj.drift_state = "synced".into();
            proj.last_synced_at = Some(now_rfc3339());
            db.upsert_projection(&proj)?;
            db.log_activity(
                "revert",
                Some(&proj.skill_slug),
                Some(&proj.target_id),
                &format!("reverted target '{}' to vault state", proj.target_id),
            )?;
        }
    }

    reconcile_all(db, layout, registry, None, None)?;
    db.get_projection(projection_id)?
        .ok_or_else(|| SkillError::NotFound(format!("projection '{}'", projection_id)))
}

/// Rewrites `<git-common-dir>/info/exclude` for a registered project based on its `git_exclude = 1` projections.
pub fn refresh_project_git_exclude(
    db: &VaultDb,
    registry: &AdaptersRegistry,
    project_id: &str,
) -> Result<bool> {
    let Some(project) = db.get_project(project_id)? else {
        return Ok(false);
    };
    let projections = db.list_projections(Some("project"), Some(project_id))?;
    let mut excluded = BTreeSet::new();
    for proj in projections {
        if proj.git_exclude && proj.enabled
            && let Some(target) = registry.resolve_by_id(&proj.target_id)
        {
            let dir = format!("{}/{}", target.def.project_dir.trim_end_matches('/'), proj.skill_slug);
            excluded.insert(dir);
        }
    }
    sync_managed_git_exclude(std::path::Path::new(&project.display_path), &excluded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use skilldeck_core::{SkillRecord, new_uuid_v7};
    use tempfile::tempdir;

    #[test]
    fn three_way_drift_blocks_silent_overwrite() {
        // Test all 9 rows of the truth table
        assert_eq!(compute_drift_state(true, "V1", None, None), "pending");
        assert_eq!(compute_drift_state(true, "V1", Some("V1"), None), "missing");
        assert_eq!(compute_drift_state(true, "V1", Some("V1"), Some("V1")), "synced");
        assert_eq!(compute_drift_state(true, "V2", Some("V1"), Some("V1")), "vault_ahead");
        assert_eq!(compute_drift_state(true, "V1", Some("V1"), Some("T2")), "target_modified");
        assert_eq!(compute_drift_state(true, "V2", Some("V1"), Some("T2")), "conflict");
        assert_eq!(compute_drift_state(false, "V1", Some("V1"), Some("V1")), "pending");
        assert_eq!(compute_drift_state(false, "V1", Some("V1"), Some("T2")), "target_modified");
        assert_eq!(compute_drift_state(false, "V1", None, None), "synced");

        // End-to-end blocked policy check on real directories
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let config = GlobalConfig::default();

        let target_skills_dir = tmp.path().join("claude-skills");
        let adapters_toml = layout.adapters_toml();
        std::fs::write(
            &adapters_toml,
            format!(
                "version = 1\n[[targets]]\nid = \"claude\"\nglobal_dir = \"{}\"\n",
                target_skills_dir.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();
        let registry = AdaptersRegistry::load(&adapters_toml).unwrap();

        let vault_skill = layout.skill_dir("demo");
        std::fs::create_dir_all(&vault_skill).unwrap();
        std::fs::write(vault_skill.join("SKILL.md"), "---\nname: demo\ndescription: v1\n---\nv1").unwrap();
        let v1_hash = compute_skill_hash(&vault_skill).unwrap();
        let now = now_rfc3339();
        db.upsert_skill(&SkillRecord {
            slug: "demo".into(),
            display_name: "demo".into(),
            description: "v1".into(),
            description_chars: 2,
            body_tokens_est: 1,
            frontmatter_json: "{}".into(),
            has_scripts: false,
            has_openai_yaml: false,
            source_type: "local".into(),
            source_locator: None,
            source_url: None,
            source_ref: None,
            source_commit: None,
            source_skill_path: None,
            vault_hash: v1_hash.clone(),
            lint_status: "clean".into(),
            risk_grade: "clean".into(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();

        let mut proj = ProjectionRecord {
            id: new_uuid_v7(),
            skill_slug: "demo".into(),
            target_id: "claude".into(),
            scope: "global".into(),
            project_id: None,
            enabled: true,
            sync_mode: "copy".into(),
            git_exclude: false,
            last_synced_hash: None,
            live_hash: None,
            drift_state: "pending".into(),
            last_synced_at: None,
        };
        db.upsert_projection(&proj).unwrap();

        // First sync materializes V1 -> target
        let s1 = sync_all(&db, &layout, &config, &registry, None, None, None, false).unwrap();
        assert_eq!(s1.pushed, 1);

        // User edits target directly on disk
        std::fs::write(
            target_skills_dir.join("demo/SKILL.md"),
            "---\nname: demo\ndescription: local-edit\n---\nlocal-edit",
        )
        .unwrap();

        // Sync must block without overwriting!
        let s2 = sync_all(&db, &layout, &config, &registry, None, None, None, false).unwrap();
        assert_eq!(s2.blocked_conflicts.len(), 1);
        assert_eq!(s2.blocked_conflicts[0].drift_state, "target_modified");

        proj = db.get_projection(&proj.id).unwrap().unwrap();
        let single_err = sync_single_projection(&db, &layout, &config, &registry, &mut proj).unwrap_err();
        assert!(matches!(single_err, SkillError::BlockedByPolicy(_)));

        // Resolve via promote -> vault receives local-edit
        let resolved = resolve_drift(&db, &layout, &config, &registry, &proj.id, ResolveAction::Promote).unwrap();
        assert_eq!(resolved.drift_state, "synced");
        let vault_md = std::fs::read_to_string(vault_skill.join("SKILL.md")).unwrap();
        assert!(vault_md.contains("local-edit"));
    }
}
