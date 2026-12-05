use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{delete, get, post, put},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use skilldeck_core::{
    LockEntry, ProfileRecord, ProjectRecord, ProjectionRecord, ResolvedTarget, ScanBaselineRecord,
    SkillError, SkillFrontmatter, SkillLockfile, SkillRecord, SkillSlug, new_uuid_v7,
    normalize_path_key, now_rfc3339, parse_skill_md, serialize_skill_md,
    validate_single_segment_id, validate_skill_rel_path,
};
use skilldeck_lint::{
    LintIssue, RuleEngine, ScanReport, TargetBudgetStatus, TriggerOverlap, compute_target_budgets,
    detect_trigger_overlaps, lint_single_skill, lint_status_from_issues, scan_skill_dir,
};
use skilldeck_sync::{
    AdoptApplyResult, AdoptScanResult, AdoptSelection, BaselineAcceptance, DirectoryDiff,
    IngestOutcome, IngestRequest, PluginDiscoveryResult, QuarantineDetail, ReconcileSummary,
    ResolveAction, SyncSummary, apply_adopt, approve_quarantine_item, backup_directory,
    check_updates_into_quarantine, collect_regular_files_sorted, compute_skill_hash,
    diff_skill_dirs, get_quarantine_detail, ingest_into_quarantine, reconcile_all,
    refresh_project_git_exclude, reject_quarantine_item, remove_materialized_path, resolve_drift,
    resolve_git_common_dir, resolve_target_skill_dir, scan_adoptable, scan_plugin_skills, sync_all,
    sync_single_projection,
};

use crate::state::{ApiEnvelope, ApiError, AppState, ok_json, run_blocking};

pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/targets", get(get_targets))
        .route("/api/v1/matrix", get(get_matrix))
        .route("/api/v1/reconcile", post(post_reconcile))
        .route("/api/v1/skills", get(list_skills).post(create_skill))
        .route("/api/v1/skills/{slug}", get(get_skill_detail).delete(delete_skill))
        .route(
            "/api/v1/skills/{slug}/files/{*rel_path}",
            get(get_skill_file).put(put_skill_file),
        )
        .route("/api/v1/projections", put(put_projection))
        .route("/api/v1/sync", post(post_sync))
        .route("/api/v1/projections/{id}/diff", get(get_projection_diff))
        .route("/api/v1/projections/{id}/resolve", post(post_projection_resolve))
        .route("/api/v1/quarantine", get(list_quarantine))
        .route("/api/v1/quarantine/ingest", post(post_quarantine_ingest))
        .route(
            "/api/v1/quarantine/{id}",
            get(get_quarantine_item).delete(delete_quarantine_item),
        )
        .route(
            "/api/v1/quarantine/{id}/files/{*rel_path}",
            get(get_quarantine_file),
        )
        .route("/api/v1/quarantine/{id}/approve", post(post_quarantine_approve))
        .route("/api/v1/updates/check", post(post_updates_check))
        .route("/api/v1/adopt/scan", post(post_adopt_scan))
        .route("/api/v1/adopt/apply", post(post_adopt_apply))
        .route("/api/v1/projects", get(list_projects).post(create_project))
        .route("/api/v1/projects/{id}", delete(delete_project))
        .route("/api/v1/projects/{id}/lockfile", get(export_project_lockfile))
        .route(
            "/api/v1/projects/{id}/lockfile/install",
            post(install_project_lockfile),
        )
        .route("/api/v1/profiles", get(list_profiles).post(upsert_profile))
        .route("/api/v1/profiles/{id}", delete(delete_profile))
        .route("/api/v1/profiles/{id}/apply", post(apply_profile))
        .route("/api/v1/baselines", post(create_baseline))
        .route("/api/v1/baselines/{id}", delete(delete_baseline))
        .route("/api/v1/plugins", get(list_plugins))
        .route("/api/v1/activity", get(list_activity))
}

#[derive(Serialize)]
struct HealthResponse {
    version: &'static str,
    home: String,
    db_status: &'static str,
    quarantine_count: usize,
    skills_count: usize,
    bound_port: u16,
}

async fn get_health(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<HealthResponse>>, ApiError> {
    let home = state.home.to_string_lossy().to_string();
    let bound_port = state.bound_port;
    let db_arc = state.db.clone();
    let (q_count, s_count) = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex poisoned");
        Ok((db.quarantine_count()?, db.list_skills()?.len()))
    })
    .await?;

    Ok(ok_json(HealthResponse {
        version: env!("CARGO_PKG_VERSION"),
        home,
        db_status: "ok",
        quarantine_count: q_count,
        skills_count: s_count,
        bound_port,
    }))
}

#[derive(Serialize)]
struct TargetInfo {
    #[serde(flatten)]
    resolved: ResolvedTarget,
    budget: TargetBudgetStatus,
}

async fn get_targets(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<TargetInfo>>>, ApiError> {
    let st = state.clone();
    let infos = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let db = st.db.lock().expect("db mutex");
        let skills: BTreeMap<String, SkillRecord> = db
            .list_skills()?
            .into_iter()
            .map(|s| (s.slug.clone(), s))
            .collect();
        let projections = db.list_projections(Some("global"), None)?;
        let mut active_by_target: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
        for p in projections {
            if p.enabled
                && let Some(s) = skills.get(&p.skill_slug)
            {
                active_by_target
                    .entry(p.target_id)
                    .or_default()
                    .push((s.slug.clone(), s.description_chars));
            }
        }
        let budgets =
            compute_target_budgets(&resolved, &active_by_target, config.budgets.warn_total_index_chars);
        Ok(resolved
            .into_iter()
            .zip(budgets)
            .map(|(resolved, budget)| TargetInfo { resolved, budget })
            .collect())
    })
    .await?;
    Ok(ok_json(infos))
}

#[derive(Deserialize)]
struct MatrixQuery {
    scope: Option<String>,
    project_id: Option<String>,
}

#[derive(Serialize)]
struct MatrixSkillRow {
    skill: SkillRecord,
    projections: BTreeMap<String, ProjectionRecord>,
    overlap_warnings: Vec<String>,
}

#[derive(Serialize)]
struct MatrixResponse {
    scope: String,
    project_id: Option<String>,
    targets: Vec<TargetInfo>,
    rows: Vec<MatrixSkillRow>,
    pending_count: usize,
    conflict_count: usize,
    trigger_overlaps: Vec<TriggerOverlap>,
}

async fn get_matrix(
    State(state): State<AppState>,
    Query(q): Query<MatrixQuery>,
) -> Result<Json<ApiEnvelope<MatrixResponse>>, ApiError> {
    let scope = q.scope.unwrap_or_else(|| "global".into());
    let project_id = q.project_id;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let db = st.db.lock().expect("db mutex");
        let skills = db.list_skills()?;
        let projections = db.list_projections(Some(&scope), project_id.as_deref())?;

        let mut by_skill: BTreeMap<String, BTreeMap<String, ProjectionRecord>> = BTreeMap::new();
        let mut active_by_target: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
        let mut pending_count = 0usize;
        let mut conflict_count = 0usize;

        for p in projections {
            if matches!(p.drift_state.as_str(), "pending" | "missing" | "vault_ahead") {
                pending_count += 1;
            } else if matches!(p.drift_state.as_str(), "target_modified" | "conflict") {
                conflict_count += 1;
            }
            if p.enabled
                && let Some(sk) = skills.iter().find(|s| s.slug == p.skill_slug)
            {
                active_by_target
                    .entry(p.target_id.clone())
                    .or_default()
                    .push((sk.slug.clone(), sk.description_chars));
            }
            by_skill
                .entry(p.skill_slug.clone())
                .or_default()
                .insert(p.target_id.clone(), p);
        }

        let budgets =
            compute_target_budgets(&resolved, &active_by_target, config.budgets.warn_total_index_chars);
        let targets: Vec<TargetInfo> = resolved
            .iter()
            .cloned()
            .zip(budgets)
            .map(|(resolved, budget)| TargetInfo { resolved, budget })
            .collect();

        let mut overlap_inputs = Vec::new();
        let mut rows = Vec::new();
        for skill in skills {
            let proj_map = by_skill.remove(&skill.slug).unwrap_or_default();
            let active_targets: Vec<String> = proj_map
                .values()
                .filter(|p| p.enabled)
                .map(|p| p.target_id.clone())
                .collect();
            let active_set: BTreeSet<&str> = active_targets.iter().map(String::as_str).collect();
            let mut overlap_warnings = Vec::new();
            for t in &resolved {
                if !t.detected {
                    continue;
                }
                let mut readers = Vec::new();
                if active_set.contains(t.def.id.as_str()) {
                    readers.push(t.def.id.as_str());
                }
                for also in &t.def.also_reads_targets {
                    if active_set.contains(also.as_str()) {
                        readers.push(also.as_str());
                    }
                }
                if readers.len() >= 2 {
                    overlap_warnings.push(format!(
                        "{} reads both {}",
                        t.def.label,
                        readers.join(" & ")
                    ));
                }
            }
            overlap_inputs.push((skill.slug.clone(), skill.description.clone(), active_targets));
            rows.push(MatrixSkillRow {
                skill,
                projections: proj_map,
                overlap_warnings,
            });
        }

        let trigger_overlaps = detect_trigger_overlaps(&overlap_inputs, 0.45);
        Ok(MatrixResponse {
            scope,
            project_id,
            targets,
            rows,
            pending_count,
            conflict_count,
            trigger_overlaps,
        })
    })
    .await?;

    Ok(ok_json(res))
}

#[derive(Deserialize, Default)]
struct ReconcileReq {
    scope: Option<String>,
    project_id: Option<String>,
}

async fn post_reconcile(
    State(state): State<AppState>,
    Json(req): Json<ReconcileReq>,
) -> Result<Json<ApiEnvelope<ReconcileSummary>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        reconcile_all(&db, &st.layout, &registry, req.scope.as_deref(), req.project_id.as_deref())
    })
    .await?;
    Ok(ok_json(res))
}

async fn list_skills(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<SkillRecord>>>, ApiError> {
    let db_arc = state.db.clone();
    let list = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.list_skills()
    })
    .await?;
    Ok(ok_json(list))
}

#[derive(Deserialize)]
struct CreateSkillReq {
    name: String,
    description: String,
    #[serde(default)]
    create_scripts: bool,
    #[serde(default)]
    create_references: bool,
    #[serde(default)]
    target_ids: Vec<String>,
}

async fn create_skill(
    State(state): State<AppState>,
    Json(req): Json<CreateSkillReq>,
) -> Result<Json<ApiEnvelope<SkillRecord>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let rec = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&req.name)?;
        if req.description.trim().is_empty() {
            return Err(SkillError::InvalidArgs("description cannot be empty".into()));
        }
        st.layout.ensure_dirs()?;
        let vault_dir = st.layout.skill_dir(slug.as_str());
        if vault_dir.exists() {
            return Err(SkillError::BlockedByPolicy(format!(
                "skill '{}' already exists in vault",
                slug
            )));
        }
        std::fs::create_dir_all(&vault_dir)?;
        if req.create_scripts {
            std::fs::create_dir_all(vault_dir.join("scripts"))?;
        }
        if req.create_references {
            std::fs::create_dir_all(vault_dir.join("references"))?;
        }

        let fm = SkillFrontmatter {
            name: slug.to_string(),
            description: req.description.trim().to_string(),
            license: None,
            compatibility: None,
            allowed_tools: None,
            metadata: BTreeMap::new(),
            extra: BTreeMap::new(),
        };
        let body = format!("# {}\n\nDescribe step-by-step instructions here.\n", slug);
        let md = serialize_skill_md(&fm, &body)?;
        std::fs::write(vault_dir.join("SKILL.md"), md)?;

        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let engine = RuleEngine::load_with_user_dir(Some(&st.layout.rules_dir()))?;
        let scan = scan_skill_dir(&vault_dir, &engine, &[])?;
        let lint = lint_single_skill(slug.as_str(), &vault_dir, &req.target_ids, &resolved, &config);
        let vault_hash = compute_skill_hash(&vault_dir)?;
        let parsed = parse_skill_md(&std::fs::read_to_string(vault_dir.join("SKILL.md"))?)?;
        let now = now_rfc3339();

        let rec = SkillRecord {
            slug: slug.to_string(),
            display_name: parsed.frontmatter.name.clone(),
            description: parsed.frontmatter.description.clone(),
            description_chars: parsed.description_chars,
            body_tokens_est: parsed.body_tokens_est,
            frontmatter_json: serde_json::to_string(&parsed.frontmatter)
                .map_err(|e| SkillError::Serialization(e.to_string()))?,
            has_scripts: req.create_scripts,
            has_openai_yaml: false,
            source_type: "local".into(),
            source_locator: Some("created-in-skilldeck".into()),
            source_url: None,
            source_ref: None,
            source_commit: None,
            source_skill_path: None,
            vault_hash,
            lint_status: lint_status_from_issues(&lint).into(),
            risk_grade: scan.risk_grade.as_str().into(),
            created_at: now.clone(),
            updated_at: now,
        };

        let db = st.db.lock().expect("db mutex");
        db.upsert_skill(&rec)?;
        for tid in &req.target_ids {
            if registry.resolve_by_id(tid).is_some() {
                let mut proj = ProjectionRecord {
                    id: new_uuid_v7(),
                    skill_slug: slug.to_string(),
                    target_id: tid.clone(),
                    scope: "global".into(),
                    project_id: None,
                    enabled: true,
                    sync_mode: config.default_sync_mode().into(),
                    git_exclude: false,
                    last_synced_hash: None,
                    live_hash: None,
                    drift_state: "pending".into(),
                    last_synced_at: None,
                };
                db.upsert_projection(&proj)?;
                sync_single_projection(&db, &st.layout, &config, &registry, &mut proj)?;
            }
        }
        db.log_activity("create", Some(slug.as_str()), None, &format!("scaffolded skill '{}'", slug))?;
        Ok(rec)
    })
    .await?;

    Ok(ok_json(rec))
}

#[derive(Serialize)]
struct ProjectionWithPath {
    #[serde(flatten)]
    projection: ProjectionRecord,
    resolved_path: String,
    target_label: String,
}

#[derive(Serialize)]
struct SkillFileEntry {
    rel_path: String,
    size_bytes: u64,
}

#[derive(Serialize)]
struct SkillDetailResponse {
    skill: SkillRecord,
    frontmatter: SkillFrontmatter,
    body_markdown: String,
    files: Vec<SkillFileEntry>,
    projections: Vec<ProjectionWithPath>,
    scan_report: ScanReport,
    lint_issues: Vec<LintIssue>,
    baselines: Vec<ScanBaselineRecord>,
    trigger_overlaps: Vec<TriggerOverlap>,
}

async fn get_skill_detail(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<ApiEnvelope<SkillDetailResponse>>, ApiError> {
    let st = state.clone();
    let detail = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&slug)?;
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let db = st.db.lock().expect("db mutex");
        let skill = db
            .get_skill(slug.as_str())?
            .ok_or_else(|| SkillError::NotFound(format!("skill '{}'", slug)))?;
        let vault_dir = st.layout.skill_dir(slug.as_str());
        let raw_md = std::fs::read_to_string(vault_dir.join("SKILL.md"))?;
        let parsed = parse_skill_md(&raw_md)?;

        let files_raw = collect_regular_files_sorted(&vault_dir)?;
        let mut files = Vec::new();
        for (rel_path, abs) in files_raw {
            let size_bytes = std::fs::metadata(abs).map(|m| m.len()).unwrap_or(0);
            files.push(SkillFileEntry { rel_path, size_bytes });
        }

        let raw_projs = db.list_projections_for_skill(slug.as_str())?;
        let mut projections = Vec::new();
        let mut active_targets = Vec::new();
        for p in raw_projs {
            if p.enabled {
                active_targets.push(p.target_id.clone());
            }
            if let Some(t) = registry.resolve_by_id(&p.target_id) {
                let path = resolve_target_skill_dir(&db, &p, &t)?;
                projections.push(ProjectionWithPath {
                    projection: p,
                    resolved_path: path.to_string_lossy().to_string(),
                    target_label: t.def.label,
                });
            }
        }

        let baselines = db.list_baselines_for_skill(slug.as_str())?;
        let engine = RuleEngine::load_with_user_dir(Some(&st.layout.rules_dir()))?;
        let scan_report = scan_skill_dir(&vault_dir, &engine, &baselines)?;
        let lint_issues =
            lint_single_skill(slug.as_str(), &vault_dir, &active_targets, &resolved, &config);

        let all_skills = db.list_skills()?;
        let all_projs = db.list_projections(None, None)?;
        let overlap_inputs: Vec<(String, String, Vec<String>)> = all_skills
            .into_iter()
            .map(|s| {
                let t_ids = all_projs
                    .iter()
                    .filter(|pr| pr.skill_slug == s.slug && pr.enabled)
                    .map(|pr| pr.target_id.clone())
                    .collect();
                (s.slug, s.description, t_ids)
            })
            .collect();
        let trigger_overlaps: Vec<TriggerOverlap> = detect_trigger_overlaps(&overlap_inputs, 0.45)
            .into_iter()
            .filter(|o| o.skill_a == slug.as_str() || o.skill_b == slug.as_str())
            .collect();

        Ok(SkillDetailResponse {
            skill,
            frontmatter: parsed.frontmatter,
            body_markdown: parsed.body,
            files,
            projections,
            scan_report,
            lint_issues,
            baselines,
            trigger_overlaps,
        })
    })
    .await?;

    Ok(ok_json(detail))
}

#[derive(Serialize)]
struct FileContentResponse {
    rel_path: String,
    content: String,
}

async fn get_skill_file(
    State(state): State<AppState>,
    Path((slug, rel_path)): Path<(String, String)>,
) -> Result<Json<ApiEnvelope<FileContentResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&slug)?;
        let rel = validate_skill_rel_path(&rel_path)?;
        let abs = st.layout.skill_dir(slug.as_str()).join(&rel);
        if !abs.is_file() {
            return Err(SkillError::NotFound(format!("file '{}'", rel_path)));
        }
        let content = std::fs::read_to_string(&abs)
            .map_err(|e| SkillError::InvalidArgs(format!("file is not valid UTF-8 text: {}", e)))?;
        Ok(FileContentResponse {
            rel_path: rel.to_string_lossy().replace('\\', "/"),
            content,
        })
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Deserialize)]
struct PutFileReq {
    content: String,
}

async fn put_skill_file(
    State(state): State<AppState>,
    Path((slug, rel_path)): Path<(String, String)>,
    Json(req): Json<PutFileReq>,
) -> Result<Json<ApiEnvelope<SkillRecord>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let updated = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&slug)?;
        let rel = validate_skill_rel_path(&rel_path)?;
        let vault_dir = st.layout.skill_dir(slug.as_str());
        if !vault_dir.is_dir() {
            return Err(SkillError::NotFound(format!("skill '{}'", slug)));
        }
        let rel_posix = rel.to_string_lossy().replace('\\', "/");
        if rel_posix.eq_ignore_ascii_case("SKILL.md") {
            // Validate frontmatter before writing
            parse_skill_md(&req.content)?;
        }

        let target_file = vault_dir.join(&rel);
        if let Some(parent) = target_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target_file, &req.content)?;

        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let db = st.db.lock().expect("db mutex");
        let mut skill = db
            .get_skill(slug.as_str())?
            .ok_or_else(|| SkillError::NotFound(format!("skill '{}'", slug)))?;

        let raw_md = std::fs::read_to_string(vault_dir.join("SKILL.md"))?;
        let parsed = parse_skill_md(&raw_md)?;
        let baselines = db.list_baselines_for_skill(slug.as_str())?;
        let engine = RuleEngine::load_with_user_dir(Some(&st.layout.rules_dir()))?;
        let scan = scan_skill_dir(&vault_dir, &engine, &baselines)?;

        let projs = db.list_projections_for_skill(slug.as_str())?;
        let active_targets: Vec<String> = projs
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.target_id.clone())
            .collect();
        let lint = lint_single_skill(slug.as_str(), &vault_dir, &active_targets, &resolved, &config);

        skill.display_name = parsed.frontmatter.name.clone();
        skill.description = parsed.frontmatter.description.clone();
        skill.description_chars = parsed.description_chars;
        skill.body_tokens_est = parsed.body_tokens_est;
        skill.frontmatter_json = serde_json::to_string(&parsed.frontmatter)
            .map_err(|e| SkillError::Serialization(e.to_string()))?;
        skill.has_scripts = vault_dir.join("scripts").is_dir();
        skill.has_openai_yaml = vault_dir.join("agents/openai.yaml").is_file();
        skill.vault_hash = compute_skill_hash(&vault_dir)?;
        skill.lint_status = lint_status_from_issues(&lint).into();
        skill.risk_grade = scan.risk_grade.as_str().into();
        skill.updated_at = now_rfc3339();
        db.upsert_skill(&skill)?;

        reconcile_all(&db, &st.layout, &registry, None, None)?;
        Ok(skill)
    })
    .await?;
    Ok(ok_json(updated))
}

#[derive(Deserialize, Default)]
struct DeleteSkillQuery {
    remove_projections: Option<bool>,
}

async fn delete_skill(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<DeleteSkillQuery>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let remove_projs = q.remove_projections.unwrap_or(true);
    let ok = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&slug)?;
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let Some(_) = db.get_skill(slug.as_str())? else {
            return Err(SkillError::NotFound(format!("skill '{}'", slug)));
        };

        if remove_projs {
            for proj in db.list_projections_for_skill(slug.as_str())? {
                if let Some(t) = registry.resolve_by_id(&proj.target_id) {
                    let target_dir = resolve_target_skill_dir(&db, &proj, &t)?;
                    let _ = remove_materialized_path(&target_dir);
                }
            }
        }

        let vault_dir = st.layout.skill_dir(slug.as_str());
        backup_directory(
            &vault_dir,
            &st.layout.backups_dir(),
            slug.as_str(),
            config.sync.max_backups,
        )?;
        remove_materialized_path(&vault_dir)?;
        let deleted = db.delete_skill(slug.as_str())?;
        db.log_activity("remove", Some(slug.as_str()), None, &format!("removed skill '{}' from vault", slug))?;
        Ok(deleted)
    })
    .await?;
    Ok(ok_json(ok))
}

#[derive(Deserialize)]
struct PutProjectionReq {
    skill_slug: String,
    target_id: String,
    #[serde(default = "default_global")]
    scope: String,
    project_id: Option<String>,
    enabled: bool,
    sync_mode: Option<String>,
    #[serde(default)]
    git_exclude: bool,
}

fn default_global() -> String {
    "global".into()
}

async fn put_projection(
    State(state): State<AppState>,
    Json(req): Json<PutProjectionReq>,
) -> Result<Json<ApiEnvelope<ProjectionRecord>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let proj = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&req.skill_slug)?;
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        if registry.resolve_by_id(&req.target_id).is_none() {
            return Err(SkillError::NotFound(format!("target '{}'", req.target_id)));
        }
        let db = st.db.lock().expect("db mutex");
        if db.get_skill(slug.as_str())?.is_none() {
            return Err(SkillError::NotFound(format!("skill '{}'", slug)));
        }

        let mut proj = db
            .find_projection(
                slug.as_str(),
                &req.target_id,
                &req.scope,
                req.project_id.as_deref(),
            )?
            .unwrap_or_else(|| ProjectionRecord {
                id: new_uuid_v7(),
                skill_slug: slug.to_string(),
                target_id: req.target_id.clone(),
                scope: req.scope.clone(),
                project_id: req.project_id.clone(),
                enabled: req.enabled,
                sync_mode: req
                    .sync_mode
                    .clone()
                    .unwrap_or_else(|| config.default_sync_mode().into()),
                git_exclude: if req.scope == "project" {
                    req.git_exclude
                } else {
                    false
                },
                last_synced_hash: None,
                live_hash: None,
                drift_state: "pending".into(),
                last_synced_at: None,
            });

        proj.enabled = req.enabled;
        if let Some(mode) = req.sync_mode {
            proj.sync_mode = mode;
        }
        if req.scope == "project" {
            proj.git_exclude = req.git_exclude;
        }
        db.upsert_projection(&proj)?;
        sync_single_projection(&db, &st.layout, &config, &registry, &mut proj)?;
        Ok(proj)
    })
    .await?;

    Ok(ok_json(proj))
}

#[derive(Deserialize, Default)]
struct SyncReq {
    scope: Option<String>,
    project_id: Option<String>,
    target_id: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

async fn post_sync(
    State(state): State<AppState>,
    Json(req): Json<SyncReq>,
) -> Result<Json<ApiEnvelope<SyncSummary>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        sync_all(
            &db,
            &st.layout,
            &config,
            &registry,
            req.scope.as_deref(),
            req.project_id.as_deref(),
            req.target_id.as_deref(),
            req.dry_run,
        )
    })
    .await?;
    Ok(ok_json(res))
}

async fn get_projection_diff(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<DirectoryDiff>>, ApiError> {
    let st = state.clone();
    let diff = run_blocking(move || {
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let proj = db
            .get_projection(&id)?
            .ok_or_else(|| SkillError::NotFound(format!("projection '{}'", id)))?;
        let target = registry
            .resolve_by_id(&proj.target_id)
            .ok_or_else(|| SkillError::NotFound(format!("target '{}'", proj.target_id)))?;
        let vault_dir = st.layout.skill_dir(&proj.skill_slug);
        let target_dir = resolve_target_skill_dir(&db, &proj, &target)?;
        diff_skill_dirs(&vault_dir, &target_dir, "vault", &proj.target_id)
    })
    .await?;
    Ok(ok_json(diff))
}

#[derive(Deserialize)]
struct ResolveReq {
    action: ResolveAction,
}

async fn post_projection_resolve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ResolveReq>,
) -> Result<Json<ApiEnvelope<ProjectionRecord>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        resolve_drift(&db, &st.layout, &config, &registry, &id, req.action)
    })
    .await?;
    Ok(ok_json(res))
}

async fn list_quarantine(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<skilldeck_core::QuarantineItemRecord>>>, ApiError> {
    let db_arc = state.db.clone();
    let items = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.list_quarantine_items()
    })
    .await?;
    Ok(ok_json(items))
}

async fn post_quarantine_ingest(
    State(state): State<AppState>,
    Json(req): Json<IngestRequest>,
) -> Result<Json<ApiEnvelope<IngestOutcome>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let outcome = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        ingest_into_quarantine(&db, &st.layout, &config, &registry, &req)
    })
    .await?;
    Ok(ok_json(outcome))
}

async fn get_quarantine_item(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<QuarantineDetail>>, ApiError> {
    let st = state.clone();
    let detail = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        get_quarantine_detail(&db, &st.layout, &config, &registry, &id)
    })
    .await?;
    Ok(ok_json(detail))
}

async fn get_quarantine_file(
    State(state): State<AppState>,
    Path((id, rel_path)): Path<(String, String)>,
) -> Result<Json<ApiEnvelope<FileContentResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        validate_single_segment_id(&id)?;
        let rel = validate_skill_rel_path(&rel_path)?;
        {
            let db = st.db.lock().expect("db mutex");
            if db.get_quarantine_item(&id)?.is_none() {
                return Err(SkillError::NotFound(format!("quarantine item '{}'", id)));
            }
        }
        let abs = st.layout.quarantine_item_dir(&id).join("staged").join(&rel);
        if !abs.is_file() {
            return Err(SkillError::NotFound(format!("quarantine file '{}'", rel_path)));
        }
        let content = std::fs::read_to_string(&abs)
            .map_err(|e| SkillError::InvalidArgs(format!("file is not UTF-8 text: {}", e)))?;
        Ok(FileContentResponse {
            rel_path: rel.to_string_lossy().replace('\\', "/"),
            content,
        })
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Deserialize)]
struct ApproveReq {
    #[serde(default)]
    target_ids: Vec<String>,
    #[serde(default)]
    accept_baselines: Vec<BaselineAcceptance>,
    override_slug: Option<String>,
    #[serde(default)]
    confirm_high_risk: bool,
}

async fn post_quarantine_approve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ApproveReq>,
) -> Result<Json<ApiEnvelope<SkillRecord>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let skill = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        approve_quarantine_item(
            &db,
            &st.layout,
            &config,
            &registry,
            &id,
            &req.target_ids,
            &req.accept_baselines,
            req.override_slug.as_deref(),
            req.confirm_high_risk,
        )
    })
    .await?;
    Ok(ok_json(skill))
}

async fn delete_quarantine_item(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let deleted = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        reject_quarantine_item(&db, &st.layout, &id)
    })
    .await?;
    Ok(ok_json(deleted))
}

#[derive(Deserialize, Default)]
struct CheckUpdatesReq {
    slug: Option<String>,
}

async fn post_updates_check(
    State(state): State<AppState>,
    Json(req): Json<CheckUpdatesReq>,
) -> Result<Json<ApiEnvelope<Vec<QuarantineDetail>>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let updates = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        check_updates_into_quarantine(&db, &st.layout, &config, &registry, req.slug.as_deref())
    })
    .await?;
    Ok(ok_json(updates))
}

#[derive(Deserialize, Default)]
struct AdoptScanReq {
    #[serde(default)]
    include_projects: bool,
}

async fn post_adopt_scan(
    State(state): State<AppState>,
    Json(req): Json<AdoptScanReq>,
) -> Result<Json<ApiEnvelope<AdoptScanResult>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        scan_adoptable(&db, &registry, req.include_projects)
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Deserialize, Default)]
struct AdoptApplyReq {
    #[serde(default)]
    selections: Vec<AdoptSelection>,
    #[serde(default)]
    include_projects: bool,
}

async fn post_adopt_apply(
    State(state): State<AppState>,
    Json(req): Json<AdoptApplyReq>,
) -> Result<Json<ApiEnvelope<AdoptApplyResult>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let scan = scan_adoptable(&db, &registry, req.include_projects)?;
        apply_adopt(&db, &st.layout, &config, &scan, &req.selections)
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Serialize)]
struct ProjectSummary {
    #[serde(flatten)]
    project: ProjectRecord,
    committed_count: usize,
    git_excluded_count: usize,
    is_worktree: bool,
}

async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<ProjectSummary>>>, ApiError> {
    let db_arc = state.db.clone();
    let list = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        let projects = db.list_projects()?;
        let mut out = Vec::new();
        for project in projects {
            let projs = db.list_projections(Some("project"), Some(&project.id))?;
            let committed_count = projs.iter().filter(|p| p.enabled && !p.git_exclude).count();
            let git_excluded_count = projs.iter().filter(|p| p.enabled && p.git_exclude).count();
            let is_worktree = std::path::Path::new(&project.display_path)
                .join(".git")
                .is_file();
            out.push(ProjectSummary {
                project,
                committed_count,
                git_excluded_count,
                is_worktree,
            });
        }
        Ok(out)
    })
    .await?;
    Ok(ok_json(list))
}

#[derive(Deserialize)]
struct CreateProjectReq {
    path: String,
    name: Option<String>,
}

async fn create_project(
    State(state): State<AppState>,
    Json(req): Json<CreateProjectReq>,
) -> Result<Json<ApiEnvelope<ProjectRecord>>, ApiError> {
    let db_arc = state.db.clone();
    let rec = run_blocking(move || {
        let raw_path = PathBuf::from(req.path.trim());
        if !raw_path.is_dir() {
            return Err(SkillError::NotFound(format!(
                "project directory '{}' not found",
                raw_path.display()
            )));
        }
        let canon = std::fs::canonicalize(&raw_path).unwrap_or(raw_path.clone());
        let norm_path = normalize_path_key(&canon);
        let db = db_arc.lock().expect("db mutex");
        if let Some(existing) = db.get_project_by_norm_path(&norm_path)? {
            return Ok(existing);
        }
        let display_path = raw_path.to_string_lossy().to_string();
        let name = req.name.unwrap_or_else(|| {
            raw_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "project".into())
        });
        let git_common_dir =
            resolve_git_common_dir(&raw_path).map(|p| p.to_string_lossy().to_string());
        let rec = ProjectRecord {
            id: new_uuid_v7(),
            name,
            display_path,
            norm_path,
            git_common_dir,
            active_profile_id: None,
            created_at: now_rfc3339(),
        };
        db.insert_project(&rec)?;
        Ok(rec)
    })
    .await?;
    Ok(ok_json(rec))
}

async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let db_arc = state.db.clone();
    let deleted = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.delete_project(&id)
    })
    .await?;
    Ok(ok_json(deleted))
}

async fn export_project_lockfile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<SkillLockfile>>, ApiError> {
    let st = state.clone();
    let lockfile = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        let _proj = db
            .get_project(&id)?
            .ok_or_else(|| SkillError::NotFound(format!("project '{}'", id)))?;
        let projections = db.list_projections(Some("project"), Some(&id))?;
        let mut lf = SkillLockfile::default();

        // Group committed (git_exclude == false) enabled projections by skill_slug
        let mut grouped: BTreeMap<String, Vec<ProjectionRecord>> = BTreeMap::new();
        for p in projections {
            if p.enabled && !p.git_exclude {
                grouped.entry(p.skill_slug.clone()).or_default().push(p);
            }
        }
        for (slug, list) in grouped {
            let Some(skill) = db.get_skill(&slug)? else {
                continue;
            };
            let targets: BTreeSet<String> = list.iter().map(|p| p.target_id.clone()).collect();
            let sync_mode = list
                .first()
                .map(|p| p.sync_mode.clone())
                .unwrap_or_else(|| "copy".into());
            lf.skills.insert(
                slug,
                LockEntry {
                    source_type: if skill.source_type == "adopted" {
                        "local".into()
                    } else {
                        skill.source_type.clone()
                    },
                    source: skill
                        .source_locator
                        .unwrap_or_else(|| format!("./skills/{}", skill.slug)),
                    ref_name: skill.source_ref,
                    commit: skill.source_commit,
                    skill_path: if skill.source_type == "local" || skill.source_type == "adopted" {
                        None
                    } else {
                        skill.source_skill_path
                    },
                    computed_hash: skill.vault_hash,
                    sync_mode,
                    targets,
                },
            );
        }
        Ok(lf)
    })
    .await?;
    Ok(ok_json(lockfile))
}

#[derive(Deserialize, Default)]
struct InstallLockfileReq {
    #[serde(default)]
    dry_run: bool,
}

#[derive(Serialize)]
struct LockfileInstallPreview {
    dry_run: bool,
    planned: Vec<String>,
    missing_from_vault: Vec<String>,
}

async fn install_project_lockfile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<InstallLockfileReq>,
) -> Result<Json<ApiEnvelope<LockfileInstallPreview>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let project = db
            .get_project(&id)?
            .ok_or_else(|| SkillError::NotFound(format!("project '{}'", id)))?;
        let lock_path = PathBuf::from(&project.display_path).join("skilldeck.lock.json");
        if !lock_path.is_file() {
            return Err(SkillError::NotFound(format!(
                "lockfile '{}' not found",
                lock_path.display()
            )));
        }
        let lf = SkillLockfile::load(&lock_path)?;
        let mut planned = Vec::new();
        let mut missing_from_vault = Vec::new();

        for (slug, entry) in lf.skills {
            if db.get_skill(&slug)?.is_none() {
                missing_from_vault.push(slug);
                continue;
            }
            for target_id in entry.targets {
                planned.push(format!("{} -> {}", slug, target_id));
                if !req.dry_run {
                    let mut proj = db
                        .find_projection(&slug, &target_id, "project", Some(&id))?
                        .unwrap_or_else(|| ProjectionRecord {
                            id: new_uuid_v7(),
                            skill_slug: slug.clone(),
                            target_id: target_id.clone(),
                            scope: "project".into(),
                            project_id: Some(id.clone()),
                            enabled: true,
                            sync_mode: entry.sync_mode.clone(),
                            git_exclude: false,
                            last_synced_hash: None,
                            live_hash: None,
                            drift_state: "pending".into(),
                            last_synced_at: None,
                        });
                    proj.enabled = true;
                    proj.sync_mode = entry.sync_mode.clone();
                    db.upsert_projection(&proj)?;
                    sync_single_projection(&db, &st.layout, &config, &registry, &mut proj)?;
                }
            }
        }

        if !req.dry_run {
            refresh_project_git_exclude(&db, &registry, &id)?;
        }

        Ok(LockfileInstallPreview {
            dry_run: req.dry_run,
            planned,
            missing_from_vault,
        })
    })
    .await?;
    Ok(ok_json(res))
}

async fn list_profiles(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<ProfileRecord>>>, ApiError> {
    let db_arc = state.db.clone();
    let list = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.list_profiles()
    })
    .await?;
    Ok(ok_json(list))
}

#[derive(Deserialize)]
struct UpsertProfileReq {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    skill_slugs: Vec<String>,
}

async fn upsert_profile(
    State(state): State<AppState>,
    Json(req): Json<UpsertProfileReq>,
) -> Result<Json<ApiEnvelope<ProfileRecord>>, ApiError> {
    let db_arc = state.db.clone();
    let rec = run_blocking(move || {
        if req.name.trim().is_empty() {
            return Err(SkillError::InvalidArgs("profile name cannot be empty".into()));
        }
        let db = db_arc.lock().expect("db mutex");
        db.upsert_profile(&new_uuid_v7(), req.name.trim(), &req.description, &req.skill_slugs)
    })
    .await?;
    Ok(ok_json(rec))
}

async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let db_arc = state.db.clone();
    let deleted = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.delete_profile(&id)
    })
    .await?;
    Ok(ok_json(deleted))
}

#[derive(Deserialize)]
struct ApplyProfileReq {
    #[serde(default = "default_global")]
    scope: String,
    project_id: Option<String>,
    #[serde(default)]
    target_ids: Vec<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Serialize)]
struct ApplyProfilePreview {
    dry_run: bool,
    profile_name: String,
    to_enable: Vec<String>,
    to_disable: Vec<String>,
}

async fn apply_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ApplyProfileReq>,
) -> Result<Json<ApiEnvelope<ApplyProfilePreview>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let profile = db
            .get_profile(&id)?
            .ok_or_else(|| SkillError::NotFound(format!("profile '{}'", id)))?;
        let target_set: BTreeSet<String> = if req.target_ids.is_empty() {
            registry
                .resolve_all()
                .into_iter()
                .filter(|t| t.detected)
                .map(|t| t.def.id)
                .collect()
        } else {
            req.target_ids.into_iter().collect()
        };
        let desired_skills: BTreeSet<String> = profile.skill_slugs.iter().cloned().collect();
        let existing = db.list_projections(Some(&req.scope), req.project_id.as_deref())?;

        let mut to_enable = Vec::new();
        let mut to_disable = Vec::new();

        for proj in &existing {
            if !target_set.contains(&proj.target_id) {
                continue;
            }
            let should_enable = desired_skills.contains(&proj.skill_slug);
            if proj.enabled && !should_enable {
                to_disable.push(format!("{} ({})", proj.skill_slug, proj.target_id));
                if !req.dry_run {
                    let mut p = proj.clone();
                    p.enabled = false;
                    db.upsert_projection(&p)?;
                    sync_single_projection(&db, &st.layout, &config, &registry, &mut p)?;
                }
            }
        }

        for slug in &desired_skills {
            for tid in &target_set {
                let current = existing
                    .iter()
                    .find(|p| p.skill_slug == *slug && p.target_id == *tid);
                if !current.is_some_and(|p| p.enabled) {
                    to_enable.push(format!("{} ({})", slug, tid));
                    if !req.dry_run {
                        let mut p = current.cloned().unwrap_or_else(|| ProjectionRecord {
                            id: new_uuid_v7(),
                            skill_slug: slug.clone(),
                            target_id: tid.clone(),
                            scope: req.scope.clone(),
                            project_id: req.project_id.clone(),
                            enabled: true,
                            sync_mode: config.default_sync_mode().into(),
                            git_exclude: false,
                            last_synced_hash: None,
                            live_hash: None,
                            drift_state: "pending".into(),
                            last_synced_at: None,
                        });
                        p.enabled = true;
                        db.upsert_projection(&p)?;
                        sync_single_projection(&db, &st.layout, &config, &registry, &mut p)?;
                    }
                }
            }
        }

        if !req.dry_run
            && req.scope == "project"
            && let Some(pid) = &req.project_id
        {
            db.set_project_active_profile(pid, Some(&profile.id))?;
        }

        Ok(ApplyProfilePreview {
            dry_run: req.dry_run,
            profile_name: profile.name,
            to_enable,
            to_disable,
        })
    })
    .await?;

    Ok(ok_json(res))
}

#[derive(Deserialize)]
struct CreateBaselineReq {
    skill_slug: String,
    rule_id: String,
    fingerprint: String,
    #[serde(default)]
    reason: String,
}

async fn create_baseline(
    State(state): State<AppState>,
    Json(req): Json<CreateBaselineReq>,
) -> Result<Json<ApiEnvelope<ScanBaselineRecord>>, ApiError> {
    let st = state.clone();
    let rec = run_blocking(move || {
        let slug = SkillSlug::parse_strict(&req.skill_slug)?;
        let db = st.db.lock().expect("db mutex");
        let rec = ScanBaselineRecord {
            id: new_uuid_v7(),
            skill_slug: slug.to_string(),
            rule_id: req.rule_id,
            fingerprint: req.fingerprint,
            reason: req.reason,
            accepted_at: now_rfc3339(),
        };
        db.upsert_baseline(&rec)?;

        // Refresh skill risk_grade
        if let Some(mut skill) = db.get_skill(slug.as_str())? {
            let baselines = db.list_baselines_for_skill(slug.as_str())?;
            let engine = RuleEngine::load_with_user_dir(Some(&st.layout.rules_dir()))?;
            let report = scan_skill_dir(&st.layout.skill_dir(slug.as_str()), &engine, &baselines)?;
            skill.risk_grade = report.risk_grade.as_str().into();
            db.upsert_skill(&skill)?;
        }
        Ok(rec)
    })
    .await?;
    Ok(ok_json(rec))
}

async fn delete_baseline(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let db_arc = state.db.clone();
    let deleted = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.delete_baseline(&id)
    })
    .await?;
    Ok(ok_json(deleted))
}

async fn list_plugins(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<PluginDiscoveryResult>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        scan_plugin_skills(&db, &st.layout)
    })
    .await?;
    Ok(ok_json(res))
}

async fn list_activity(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<skilldeck_core::ActivityRecord>>>, ApiError> {
    let db_arc = state.db.clone();
    let items = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.list_activity(50)
    })
    .await?;
    Ok(ok_json(items))
}
