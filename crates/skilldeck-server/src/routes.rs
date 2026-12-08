use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{Method, Request},
    middleware::Next,
    response::Response,
    routing::{delete, get, post, put},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use skilldeck_core::{
    LlmConfig, ProjectRecord, QuarantineEntryRecord, ResolvedTarget, ScanBaselineRecord,
    ScanFindingRecord, ScanRunRecord, SkillError, SkillFrontmatter, SkillGroupRecord, SkillSlug,
    ToolVersionRecord, new_uuid_v7, normalize_path_key, now_rfc3339, parse_skill_md,
    validate_single_segment_id, validate_skill_rel_path,
};
use skilldeck_lint::{
    LintIssue, RuleEngine, ScanReport, TargetBudgetStatus, TriggerOverlap, compute_target_budgets,
    detect_trigger_overlaps, lint_single_skill, scan_skill_dir,
};
use skilldeck_sync::{
    ApiProviderOption, CliHarnessStatus, CompatibleHarnessOption, DirectoryDiff,
    IndependentDiscoveryResult, IngestOutcome, IngestRequest, LlmVerdictReport,
    MarketplaceOpResponse, MarketplacesOverview, McpDiscoveryResult, PluginDiscoveryResult,
    QuarantineDetail, Stage1ScanOutcome, ToolsOverview, build_install_commands,
    build_tools_overview, build_uninstall_command, build_update_commands, check_tool_versions,
    collect_regular_files_sorted, detect_api_providers, detect_cli_harnesses,
    detect_compatible_harnesses, diff_skill_dirs, enforce_quarantine_verdict_gate,
    ensure_native_cli_supported, get_quarantine_detail, ingest_into_quarantine,
    ingest_markdown_into_quarantine, purge_expired_quarantine, reject_quarantine_item,
    resolve_default_marketplace_plugin, resolve_marketplace_cli, run_cli_specs, run_stage1_scan,
    run_stage2_llm_review, scan_independent_skills, scan_mcp_servers, scan_plugin_skills,
    sync_marketplaces_from_disk, update_tools,
};
use skilldeck_sync::{
    MarketplaceUpdatesResult, UpdateCheck, build_marketplace_add_command,
    check_marketplace_updates, ls_remote_head, marketplace_add_support,
};
use skilldeck_sync::{
    CliExecutionResult, InstallerRoots, McpUpdateCheck, McpUpdatesResult, build_mcp_upgrade_command,
    check_mcp_updates, fetch_latest_version, probe_entry_point,
};

use crate::state::{ApiEnvelope, ApiError, AppState, ok_json, run_blocking, workbench_cache_key};

pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/workbench", get(get_workbench))
        .route("/api/v1/workbench/refresh", post(post_workbench_refresh))
        .route("/api/v1/inventory", get(get_inventory))
        .route("/api/v1/inventory/diff", get(get_inventory_diff))
        .route("/api/v1/groups", put(put_skill_group))
        .route("/api/v1/groups/{*item_key}", delete(delete_skill_group))
        .route("/api/v1/inspect", get(inspect_skill_path))
        .route("/api/v1/inspect/file", get(inspect_skill_file))
        .route("/api/v1/targets", get(get_targets))
        .route("/api/v1/quarantine", get(list_quarantine))
        .route("/api/v1/quarantine/ingest", post(post_quarantine_ingest))
        .route("/api/v1/quarantine/git", post(post_quarantine_git))
        .route(
            "/api/v1/quarantine/markdown",
            post(post_quarantine_markdown),
        )
        .route("/api/v1/quarantine/purge", post(post_quarantine_purge))
        .route(
            "/api/v1/quarantine/{id}",
            get(get_quarantine_item).delete(delete_quarantine_item),
        )
        .route(
            "/api/v1/quarantine/{id}/files/{*rel_path}",
            get(get_quarantine_file),
        )
        .route(
            "/api/v1/quarantine/{id}/compatible",
            get(get_quarantine_compatible),
        )
        .route("/api/v1/marketplaces", get(get_marketplaces))
        .route(
            "/api/v1/marketplace/install",
            post(post_marketplace_install),
        )
        .route("/api/v1/marketplace/update", post(post_marketplace_update))
        .route("/api/v1/marketplace/add", post(post_marketplace_add))
        .route("/api/v1/mcp/add", post(post_mcp_add))
        .route(
            "/api/v1/marketplace/uninstall",
            post(post_marketplace_uninstall),
        )
        .route("/api/v1/projects", get(list_projects).post(create_project))
        .route("/api/v1/projects/{id}", delete(delete_project))
        .route("/api/v1/baselines", post(create_baseline))
        .route("/api/v1/baselines/{id}", delete(delete_baseline))
        .route("/api/v1/tools/status", get(get_tools_status))
        .route("/api/v1/tools/check", post(post_tools_check))
        .route("/api/v1/tools/update", post(post_tools_update))
        .route("/api/v1/security/overview", get(get_security_overview))
        .route("/api/v1/security/scan", post(post_security_scan))
        .route(
            "/api/v1/settings/llm",
            get(get_llm_settings).put(put_llm_settings),
        )
        .route("/api/v1/plugins", get(list_plugins))
        .route("/api/v1/mcp-servers", get(list_mcp_servers))
        .route("/api/v1/mcp-servers/updates", get(get_mcp_updates))
        .route("/api/v1/mcp-servers/update", post(post_mcp_update))
        .route("/api/v1/marketplaces/updates", get(get_marketplace_updates))
        .route("/api/v1/activity", get(list_activity))
}

#[derive(Clone, Serialize, Deserialize)]
struct HealthResponse {
    version: String,
    home: String,
    db_status: String,
    quarantine_count: usize,
    legacy_vault_present: bool,
    bound_port: u16,
}

fn build_health_data(
    state: &AppState,
    db: &skilldeck_core::VaultDb,
) -> Result<HealthResponse, SkillError> {
    let q_entries = db.quarantine_entry_count()?;
    let q_legacy = db.quarantine_count()?;
    Ok(HealthResponse {
        version: env!("CARGO_PKG_VERSION").to_string(),
        home: state.home.to_string_lossy().to_string(),
        db_status: "ok".to_string(),
        quarantine_count: q_entries.max(q_legacy),
        legacy_vault_present: state.layout.has_legacy_vault_store(),
        bound_port: state.bound_port,
    })
}

async fn get_health(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<HealthResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let db = st.db.lock().expect("db mutex poisoned");
        build_health_data(&st, &db)
    })
    .await?;

    Ok(ok_json(res))
}

#[derive(Clone, Serialize, Deserialize)]
struct TargetInfo {
    #[serde(flatten)]
    resolved: ResolvedTarget,
    budget: TargetBudgetStatus,
}

fn runtime_to_target_id(runtime: &str) -> &str {
    match runtime {
        "claude-desktop" | "claude-code" => "claude",
        "antigravity" => "antigravity",
        "codex" => "universal_agents",
        "cursor" => "cursor",
        "github-copilot" => "copilot",
        other => other,
    }
}

fn build_target_infos(
    resolved: Vec<ResolvedTarget>,
    independent: &IndependentDiscoveryResult,
    plugins: &PluginDiscoveryResult,
    warn_total_index_chars: usize,
) -> Vec<TargetInfo> {
    let mut active_by_target: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
    for s in &independent.skills {
        active_by_target
            .entry(s.target_id.clone())
            .or_default()
            .push((s.slug.clone(), s.description_chars));
    }
    for p in &plugins.skills {
        if p.enabled {
            let tid = runtime_to_target_id(&p.runtime);
            active_by_target
                .entry(tid.to_string())
                .or_default()
                .push((p.skill_slug.clone(), p.description_chars));
        }
    }
    let budgets = compute_target_budgets(&resolved, &active_by_target, warn_total_index_chars);
    resolved
        .into_iter()
        .zip(budgets)
        .map(|(resolved, budget)| TargetInfo { resolved, budget })
        .collect()
}

fn compute_inventory_overlaps(
    independent: &IndependentDiscoveryResult,
    plugins: &PluginDiscoveryResult,
) -> Vec<TriggerOverlap> {
    let mut map: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for s in &independent.skills {
        let entry = map
            .entry(s.slug.clone())
            .or_insert_with(|| (s.description.clone(), Vec::new()));
        if !entry.1.contains(&s.target_id) {
            entry.1.push(s.target_id.clone());
        }
    }
    for p in &plugins.skills {
        if !p.enabled {
            continue;
        }
        let tid = runtime_to_target_id(&p.runtime).to_string();
        let entry = map
            .entry(p.skill_slug.clone())
            .or_insert_with(|| (p.description.clone(), Vec::new()));
        if !entry.1.contains(&tid) {
            entry.1.push(tid);
        }
    }
    let items: Vec<(String, String, Vec<String>)> = map
        .into_iter()
        .map(|(slug, (desc, targets))| (slug, desc, targets))
        .collect();
    detect_trigger_overlaps(&items, 0.45)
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
        let independent = scan_independent_skills(&db, &registry, "global", None)?;
        let plugins = scan_plugin_skills(&db, &st.layout)?;
        Ok(build_target_infos(
            resolved,
            &independent,
            &plugins,
            config.budgets.warn_total_index_chars,
        ))
    })
    .await?;
    Ok(ok_json(infos))
}

#[derive(Deserialize)]
struct InventoryQuery {
    scope: Option<String>,
    project_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct InventoryResponse {
    scope: String,
    project_id: Option<String>,
    targets: Vec<TargetInfo>,
    independent: IndependentDiscoveryResult,
    plugins: PluginDiscoveryResult,
    groups: Vec<SkillGroupRecord>,
    trigger_overlaps: Vec<TriggerOverlap>,
}

async fn get_inventory(
    State(state): State<AppState>,
    Query(q): Query<InventoryQuery>,
) -> Result<Json<ApiEnvelope<InventoryResponse>>, ApiError> {
    let (scope, project_id) = validate_workbench_scope(q.scope, q.project_id)?;
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let resolved = registry.resolve_all();
        let db = st.db.lock().expect("db mutex");
        let independent = scan_independent_skills(&db, &registry, &scope, project_id.as_deref())?;
        let plugins = scan_plugin_skills(&db, &st.layout)?;
        let groups = db.list_skill_groups()?;
        let trigger_overlaps = compute_inventory_overlaps(&independent, &plugins);
        let targets = build_target_infos(
            resolved,
            &independent,
            &plugins,
            config.budgets.warn_total_index_chars,
        );
        Ok(InventoryResponse {
            scope,
            project_id,
            targets,
            independent,
            plugins,
            groups,
            trigger_overlaps,
        })
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Deserialize)]
struct InventoryDiffQuery {
    left: String,
    right: String,
    left_label: Option<String>,
    right_label: Option<String>,
}

async fn get_inventory_diff(
    State(state): State<AppState>,
    Query(q): Query<InventoryDiffQuery>,
) -> Result<Json<ApiEnvelope<DirectoryDiff>>, ApiError> {
    let st = state.clone();
    let diff = run_blocking(move || {
        let left_dir = is_allowed_skill_dir(&st, std::path::Path::new(&q.left))?;
        let right_dir = is_allowed_skill_dir(&st, std::path::Path::new(&q.right))?;
        let l_lbl = q.left_label.as_deref().unwrap_or("Copy A");
        let r_lbl = q.right_label.as_deref().unwrap_or("Copy B");
        diff_skill_dirs(&left_dir, &right_dir, l_lbl, r_lbl)
    })
    .await?;
    Ok(ok_json(diff))
}

#[derive(Clone, Serialize, Deserialize)]
struct ProjectSummary {
    #[serde(flatten)]
    project: ProjectRecord,
    is_worktree: bool,
}

fn build_projects_data(db: &skilldeck_core::VaultDb) -> Result<Vec<ProjectSummary>, SkillError> {
    let projects = db.list_projects()?;
    let mut out = Vec::new();
    for project in projects {
        let is_worktree = std::path::Path::new(&project.display_path)
            .join(".git")
            .is_file();
        out.push(ProjectSummary {
            project,
            is_worktree,
        });
    }
    Ok(out)
}

// === Unified Workbench Snapshot & Stale-While-Revalidate Cache ===

#[derive(Deserialize)]
struct WorkbenchQuery {
    scope: Option<String>,
    project_id: Option<String>,
    cache_only: Option<String>,
}

#[derive(Deserialize, Default)]
struct WorkbenchRefreshReq {
    scope: Option<String>,
    project_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct WorkbenchPayload {
    scope: String,
    project_id: Option<String>,
    cached_at: Option<String>,
    health: HealthResponse,
    targets: Vec<TargetInfo>,
    independent: IndependentDiscoveryResult,
    plugins: PluginDiscoveryResult,
    quarantine: Vec<QuarantineSummary>,
    projects: Vec<ProjectSummary>,
    groups: Vec<SkillGroupRecord>,
    trigger_overlaps: Vec<TriggerOverlap>,
    scan_runs: Vec<ScanRunRecord>,
    tool_versions: Vec<ToolVersionRecord>,
    llm_config: LlmConfig,
}

#[derive(Clone, Serialize, Deserialize)]
struct QuarantineSummary {
    #[serde(flatten)]
    item: skilldeck_core::QuarantineItemRecord,
    #[serde(default)]
    input_kind: Option<String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    latest_scan_run_id: Option<String>,
    #[serde(default)]
    size_bytes: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct WorkbenchResponse {
    #[serde(flatten)]
    payload: WorkbenchPayload,
    from_cache: bool,
    refreshing: bool,
    refresh_error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct WorkbenchRefreshResponse {
    refreshing: bool,
    started: bool,
    cached_at: Option<String>,
}

fn empty_independent_discovery() -> IndependentDiscoveryResult {
    IndependentDiscoveryResult {
        skills: Vec::new(),
        skipped_invalid: Vec::new(),
    }
}

fn empty_plugin_discovery() -> PluginDiscoveryResult {
    PluginDiscoveryResult {
        skills: Vec::new(),
        bundles: Vec::new(),
        plugin_count: 0,
        enabled_skill_count: 0,
        total_description_chars: 0,
        scanned_sources: Vec::new(),
        warnings: Vec::new(),
    }
}

fn build_quarantine_summaries(
    db: &skilldeck_core::VaultDb,
) -> Result<Vec<QuarantineSummary>, SkillError> {
    let items = db.list_quarantine_items()?;
    let entries: BTreeMap<String, QuarantineEntryRecord> = db
        .list_quarantine_entries()?
        .into_iter()
        .map(|e| (e.id.clone(), e))
        .collect();
    Ok(items
        .into_iter()
        .map(|item| {
            let meta = entries.get(&item.id);
            QuarantineSummary {
                input_kind: meta.map(|m| m.input_kind.clone()),
                expires_at: meta.map(|m| m.expires_at.clone()),
                latest_scan_run_id: meta.and_then(|m| m.latest_scan_run_id.clone()),
                size_bytes: meta.map(|m| m.size_bytes),
                item,
            }
        })
        .collect())
}

fn validate_workbench_scope(
    scope: Option<String>,
    project_id: Option<String>,
) -> Result<(String, Option<String>), ApiError> {
    let sc = scope.unwrap_or_else(|| "global".into());
    match sc.as_str() {
        "global" => Ok((sc, None)),
        "project" => {
            let pid = project_id
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    ApiError(SkillError::InvalidArgs(
                        "project_id is required when scope is 'project'".into(),
                    ))
                })?;
            Ok((sc, Some(pid)))
        }
        other => Err(ApiError(SkillError::InvalidArgs(format!(
            "Invalid workbench scope '{}': expected 'global' or 'project'",
            other
        )))),
    }
}

fn build_fast_workbench_payload(
    state: &AppState,
    db: &skilldeck_core::VaultDb,
    scope: &str,
    project_id: Option<String>,
    existing: Option<WorkbenchPayload>,
) -> Result<WorkbenchPayload, SkillError> {
    let config = state.load_config()?;
    let registry = state.load_registry()?;
    let resolved = registry.resolve_all();
    let health = build_health_data(state, db)?;
    let quarantine = build_quarantine_summaries(db)?;
    let projects = build_projects_data(db)?;
    let groups = db.list_skill_groups()?;
    let scan_runs = db.list_latest_scan_runs()?;
    let tool_versions = db.list_tool_versions()?;

    let (independent, plugins, trigger_overlaps, cached_at) = if let Some(prev) = existing {
        (
            prev.independent,
            prev.plugins,
            prev.trigger_overlaps,
            prev.cached_at,
        )
    } else {
        (
            empty_independent_discovery(),
            empty_plugin_discovery(),
            Vec::new(),
            None,
        )
    };
    let targets = build_target_infos(
        resolved,
        &independent,
        &plugins,
        config.budgets.warn_total_index_chars,
    );

    Ok(WorkbenchPayload {
        scope: scope.to_string(),
        project_id,
        cached_at,
        health,
        targets,
        independent,
        plugins,
        quarantine,
        projects,
        groups,
        trigger_overlaps,
        scan_runs,
        tool_versions,
        llm_config: config.llm,
    })
}

fn build_full_workbench_payload(
    state: &AppState,
    db: &skilldeck_core::VaultDb,
    scope: &str,
    project_id: Option<String>,
) -> Result<WorkbenchPayload, SkillError> {
    let _ = purge_expired_quarantine(db, &state.layout);
    let config = state.load_config()?;
    let registry = state.load_registry()?;
    let resolved = registry.resolve_all();
    let independent = scan_independent_skills(db, &registry, scope, project_id.as_deref())?;
    let plugins = scan_plugin_skills(db, &state.layout)?;
    let targets = build_target_infos(
        resolved,
        &independent,
        &plugins,
        config.budgets.warn_total_index_chars,
    );
    let trigger_overlaps = compute_inventory_overlaps(&independent, &plugins);
    let health = build_health_data(state, db)?;
    let quarantine = build_quarantine_summaries(db)?;
    let projects = build_projects_data(db)?;
    let groups = db.list_skill_groups()?;
    let scan_runs = db.list_latest_scan_runs()?;
    let tool_versions = db.list_tool_versions()?;

    Ok(WorkbenchPayload {
        scope: scope.to_string(),
        project_id,
        cached_at: Some(now_rfc3339()),
        health,
        targets,
        independent,
        plugins,
        quarantine,
        projects,
        groups,
        trigger_overlaps,
        scan_runs,
        tool_versions,
        llm_config: config.llm,
    })
}

fn spawn_workbench_refresh(
    state: AppState,
    scope: String,
    project_id: Option<String>,
) -> (bool, Option<String>) {
    let key = workbench_cache_key(&scope, project_id.as_deref());
    let cached_at = {
        let mut cache = state.workbench_cache.lock().expect("workbench cache mutex");
        let entry = cache.entries.entry(key.clone()).or_default();
        if entry.refreshing {
            return (false, entry.cached_at.clone());
        }
        entry.refreshing = true;
        entry.last_error = None;
        entry.cached_at.clone()
    };

    tokio::spawn(async move {
        let _sync_guard = state.sync_lock.lock().await;
        let st = state.clone();
        let sc = scope.clone();
        let pid = project_id.clone();
        let cache_key = key.clone();

        let res =
            tokio::task::spawn_blocking(move || -> Result<(String, Option<String>), SkillError> {
                let db = st.db.lock().expect("db mutex");
                let payload = build_full_workbench_payload(&st, &db, &sc, pid)?;
                let updated_at = payload.cached_at.clone().unwrap_or_else(now_rfc3339);
                let json = serde_json::to_string(&payload)
                    .map_err(|e| SkillError::Serialization(e.to_string()))?;
                db.set_workbench_cache(&cache_key, &json, &updated_at)?;
                Ok((json, Some(updated_at)))
            })
            .await;

        let mut cache = state.workbench_cache.lock().expect("workbench cache mutex");
        let entry = cache.entries.entry(key).or_default();
        entry.refreshing = false;
        match res {
            Ok(Ok((json, updated_at))) => {
                entry.snapshot_json = Some(json);
                entry.cached_at = updated_at;
                entry.db_dirty = false;
                entry.last_error = None;
            }
            Ok(Err(err)) => {
                entry.last_error = Some(err.to_string());
            }
            Err(join_err) => {
                entry.last_error = Some(join_err.to_string());
            }
        }
    });

    (true, cached_at)
}

pub async fn workbench_dirty_middleware(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let res = next.run(req).await;

    let is_mutation = matches!(method, Method::POST | Method::PUT | Method::DELETE)
        && path.starts_with("/api/v1/")
        && path != "/api/v1/workbench/refresh";

    if is_mutation
        && res.status().is_success()
        && let Ok(mut cache) = state.workbench_cache.lock()
    {
        for entry in cache.entries.values_mut() {
            entry.db_dirty = true;
        }
    }

    res
}

async fn get_workbench(
    State(state): State<AppState>,
    Query(q): Query<WorkbenchQuery>,
) -> Result<Json<ApiEnvelope<WorkbenchResponse>>, ApiError> {
    let (scope, project_id) = validate_workbench_scope(q.scope, q.project_id)?;
    let cache_only = matches!(
        q.cache_only.as_deref(),
        Some(v) if v.eq_ignore_ascii_case("true") || v == "1"
    );
    let key = workbench_cache_key(&scope, project_id.as_deref());

    let (mem_json, db_dirty) = {
        let cache = state.workbench_cache.lock().expect("workbench cache mutex");
        if let Some(entry) = cache.entries.get(&key) {
            (entry.snapshot_json.clone(), entry.db_dirty)
        } else {
            (None, false)
        }
    };

    let mut parsed_cached: Option<WorkbenchPayload> = None;
    let mut from_cache = false;

    if let Some(raw) = mem_json
        && let Ok(p) = serde_json::from_str::<WorkbenchPayload>(&raw)
    {
        from_cache = p.cached_at.is_some();
        parsed_cached = Some(p);
    }

    if parsed_cached.is_none() {
        let st = state.clone();
        let k = key.clone();
        if let Some((raw, updated_at)) = run_blocking(move || {
            let db = st.db.lock().expect("db mutex");
            db.get_workbench_cache(&k)
        })
        .await?
            && let Ok(p) = serde_json::from_str::<WorkbenchPayload>(&raw)
        {
            from_cache = p.cached_at.is_some();
            parsed_cached = Some(p);
            let mut cache = state.workbench_cache.lock().expect("workbench cache mutex");
            let entry = cache.entries.entry(key.clone()).or_default();
            entry.snapshot_json = Some(raw);
            entry.cached_at = Some(updated_at);
        }
    }

    let payload = match parsed_cached {
        Some(cached) if !db_dirty => cached,
        existing => {
            let st = state.clone();
            let sc = scope.clone();
            let pid = project_id.clone();
            let k = key.clone();
            let had_scan_cache = existing.as_ref().is_some_and(|e| e.cached_at.is_some());
            let rebuilt = run_blocking(move || {
                let db = st.db.lock().expect("db mutex");
                let payload = build_fast_workbench_payload(&st, &db, &sc, pid, existing)?;
                let json = serde_json::to_string(&payload)
                    .map_err(|e| SkillError::Serialization(e.to_string()))?;
                if let Some(ts) = payload.cached_at.as_deref() {
                    db.set_workbench_cache(&k, &json, ts)?;
                }
                Ok((payload, json))
            })
            .await?;
            let mut cache = state.workbench_cache.lock().expect("workbench cache mutex");
            let entry = cache.entries.entry(key.clone()).or_default();
            entry.snapshot_json = Some(rebuilt.1);
            entry.db_dirty = false;
            from_cache = had_scan_cache;
            rebuilt.0
        }
    };

    if !cache_only {
        spawn_workbench_refresh(state.clone(), scope, project_id);
    }

    let (refreshing, refresh_error) = {
        let cache = state.workbench_cache.lock().expect("workbench cache mutex");
        cache
            .entries
            .get(&key)
            .map(|e| (e.refreshing, e.last_error.clone()))
            .unwrap_or((false, None))
    };

    Ok(ok_json(WorkbenchResponse {
        payload,
        from_cache,
        refreshing,
        refresh_error,
    }))
}

async fn post_workbench_refresh(
    State(state): State<AppState>,
    Json(req): Json<WorkbenchRefreshReq>,
) -> Result<Json<ApiEnvelope<WorkbenchRefreshResponse>>, ApiError> {
    let (scope, project_id) = validate_workbench_scope(req.scope, req.project_id)?;
    let (started, cached_at) = spawn_workbench_refresh(state, scope, project_id);
    Ok(ok_json(WorkbenchRefreshResponse {
        refreshing: true,
        started,
        cached_at,
    }))
}

#[derive(Deserialize)]
struct SetGroupReq {
    item_key: String,
    group_name: String,
    color_key: Option<String>,
}

async fn put_skill_group(
    State(state): State<AppState>,
    Json(req): Json<SetGroupReq>,
) -> Result<Json<ApiEnvelope<SkillGroupRecord>>, ApiError> {
    let db_arc = state.db.clone();
    let rec = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.set_skill_group(&req.item_key, &req.group_name, req.color_key.as_deref())
    })
    .await?;
    Ok(ok_json(rec))
}

async fn delete_skill_group(
    State(state): State<AppState>,
    Path(item_key): Path<String>,
) -> Result<Json<ApiEnvelope<bool>>, ApiError> {
    let db_arc = state.db.clone();
    let deleted = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        db.delete_skill_group(&item_key)
    })
    .await?;
    Ok(ok_json(deleted))
}

#[derive(Deserialize)]
struct InspectPathQuery {
    path: String,
}

#[derive(Deserialize)]
struct InspectFileQuery {
    path: String,
    rel_path: String,
}

#[derive(Serialize)]
struct SkillFileEntry {
    rel_path: String,
    size_bytes: u64,
}

#[derive(Serialize)]
struct FileContentResponse {
    rel_path: String,
    content: String,
}

#[derive(Serialize)]
struct PathInspectResponse {
    path: String,
    slug_hint: String,
    frontmatter: SkillFrontmatter,
    body_markdown: String,
    description_chars: usize,
    body_tokens_est: usize,
    creator: String,
    declared_version: Option<String>,
    files: Vec<SkillFileEntry>,
    scan_report: ScanReport,
    lint_issues: Vec<LintIssue>,
}

fn cache_allows_dir(p: &WorkbenchPayload, norm_cand: &str) -> bool {
    if p.plugins.skills.iter().any(|s| {
        normalize_path_key(std::path::Path::new(&s.skill_dir)) == norm_cand
            || (!s.plugin_root.is_empty()
                && normalize_path_key(std::path::Path::new(&s.plugin_root)) == norm_cand)
    }) {
        return true;
    }
    if p.plugins
        .bundles
        .iter()
        .any(|b| normalize_path_key(std::path::Path::new(&b.root_path)) == norm_cand)
    {
        return true;
    }
    p.independent
        .skills
        .iter()
        .any(|i| normalize_path_key(std::path::Path::new(&i.path)) == norm_cand)
}

fn is_allowed_skill_dir(
    state: &AppState,
    candidate: &std::path::Path,
) -> Result<PathBuf, SkillError> {
    let norm_cand = normalize_path_key(candidate);
    if let Ok(cache) = state.workbench_cache.lock() {
        for entry in cache.entries.values() {
            if let Some(raw) = &entry.snapshot_json
                && let Ok(p) = serde_json::from_str::<WorkbenchPayload>(raw)
                && cache_allows_dir(&p, &norm_cand)
            {
                return Ok(candidate.to_path_buf());
            }
        }
    }

    if let Ok(q_canon) = std::fs::canonicalize(state.layout.quarantine_dir())
        && let Ok(cand_canon) = std::fs::canonicalize(candidate)
        && cand_canon.starts_with(&q_canon)
        && cand_canon != q_canon
    {
        return Ok(cand_canon);
    }

    let registry = state.load_registry()?;
    let db = state.db.lock().expect("db mutex");
    let plugins = scan_plugin_skills(&db, &state.layout)?;
    if plugins.skills.iter().any(|s| {
        normalize_path_key(std::path::Path::new(&s.skill_dir)) == norm_cand
            || (!s.plugin_root.is_empty()
                && normalize_path_key(std::path::Path::new(&s.plugin_root)) == norm_cand)
    }) || plugins
        .bundles
        .iter()
        .any(|b| normalize_path_key(std::path::Path::new(&b.root_path)) == norm_cand)
    {
        return Ok(candidate.to_path_buf());
    }

    let global_ind = scan_independent_skills(&db, &registry, "global", None)?;
    if global_ind
        .skills
        .iter()
        .any(|i| normalize_path_key(std::path::Path::new(&i.path)) == norm_cand)
    {
        return Ok(candidate.to_path_buf());
    }
    for proj in db.list_projects()? {
        let proj_ind = scan_independent_skills(&db, &registry, "project", Some(&proj.id))?;
        if proj_ind
            .skills
            .iter()
            .any(|i| normalize_path_key(std::path::Path::new(&i.path)) == norm_cand)
        {
            return Ok(candidate.to_path_buf());
        }
    }

    Err(SkillError::BlockedByPolicy(
        "path is not a recognized harness skill or plugin directory".into(),
    ))
}

async fn inspect_skill_path(
    State(state): State<AppState>,
    Query(q): Query<InspectPathQuery>,
) -> Result<Json<ApiEnvelope<PathInspectResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let dir = is_allowed_skill_dir(&st, std::path::Path::new(&q.path))?;
        let skill_md = dir.join("SKILL.md");
        let engine = RuleEngine::load_with_user_dir(Some(&st.layout.rules_dir()))?;
        let scan_report = scan_skill_dir(&dir, &engine, &[])?;
        let mut files = Vec::new();
        for (rel_path, abs) in collect_regular_files_sorted(&dir)? {
            let size_bytes = std::fs::metadata(abs).map(|m| m.len()).unwrap_or(0);
            files.push(SkillFileEntry {
                rel_path,
                size_bytes,
            });
        }

        if skill_md.is_file() {
            let raw = std::fs::read_to_string(&skill_md)?;
            let parsed = parse_skill_md(&raw)?;
            let creator = parsed
                .frontmatter
                .creator_hint()
                .unwrap_or_else(|| "Discovered".into());
            let declared_version = parsed.frontmatter.version_hint();
            let registry = st.load_registry()?;
            let resolved = registry.resolve_all();
            let config = st.load_config()?;
            let slug_hint = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| parsed.frontmatter.name.clone());
            let lint_issues = lint_single_skill(&slug_hint, &dir, &[], &resolved, &config);
            return Ok(PathInspectResponse {
                path: dir.to_string_lossy().to_string(),
                slug_hint,
                frontmatter: parsed.frontmatter,
                body_markdown: parsed.body,
                description_chars: parsed.description_chars,
                body_tokens_est: parsed.body_tokens_est,
                creator,
                declared_version,
                files,
                scan_report,
                lint_issues,
            });
        }

        // Plugin bundle inspection without root SKILL.md (manifest + bundled skills/hooks/assets)
        let manifest_candidates = [
            ".claude-plugin/plugin.json",
            ".cursor-plugin/plugin.json",
            ".codex-plugin/plugin.json",
            "plugin.json",
            "gemini-extension.json",
        ];
        let manifest_rel = manifest_candidates
            .iter()
            .find(|rel| dir.join(rel).is_file())
            .copied();

        let norm_dir = normalize_path_key(&dir);
        let is_known_bundle =
            manifest_rel.is_some() || files.iter().any(|f| f.rel_path.ends_with("/SKILL.md")) || {
                let db = st.db.lock().expect("db mutex");
                scan_plugin_skills(&db, &st.layout)
                    .map(|p| {
                        p.bundles.iter().any(|b| {
                            normalize_path_key(std::path::Path::new(&b.root_path)) == norm_dir
                        })
                    })
                    .unwrap_or(false)
            };

        if !is_known_bundle {
            return Err(SkillError::NotFound(
                "SKILL.md or plugin manifest not found".into(),
            ));
        }

        let dir_slug = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "plugin-bundle".into());

        let mut name = dir_slug.clone();
        let mut description = "Plugin bundle directory (read-only inspection)".to_string();
        let mut declared_version: Option<String> = None;
        let mut creator = "Plugin author".to_string();
        let mut license: Option<String> = None;

        if let Some(rel) = manifest_rel
            && let Ok(raw) = std::fs::read_to_string(dir.join(rel))
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        {
            if let Some(n) = val.get("name").and_then(|v| v.as_str()) {
                let t = n.trim();
                if !t.is_empty() {
                    name = t.to_string();
                }
            }
            if let Some(d) = val.get("description").and_then(|v| v.as_str()) {
                let t = d.trim();
                if !t.is_empty() {
                    description = t.to_string();
                }
            }
            if let Some(v) = val.get("version").and_then(|v| v.as_str()) {
                let t = v.trim();
                if !t.is_empty() {
                    declared_version = Some(t.to_string());
                }
            }
            if let Some(l) = val.get("license").and_then(|v| v.as_str()) {
                let t = l.trim();
                if !t.is_empty() {
                    license = Some(t.to_string());
                }
            }
            let author_val = val
                .get("author")
                .or_else(|| val.get("creator"))
                .or_else(|| val.get("publisher"));
            if let Some(a) = author_val {
                if let Some(s) = a.as_str() {
                    let t = s.trim();
                    if !t.is_empty() {
                        creator = t.to_string();
                    }
                } else if let Some(s) = a.get("name").and_then(|v| v.as_str()) {
                    let t = s.trim();
                    if !t.is_empty() {
                        creator = t.to_string();
                    }
                }
            }
        }

        let mut metadata = BTreeMap::new();
        metadata.insert(
            "author".into(),
            skilldeck_core::YamlValue::String(creator.clone()),
        );
        if let Some(ver) = &declared_version {
            metadata.insert(
                "version".into(),
                skilldeck_core::YamlValue::String(ver.clone()),
            );
        }

        let skill_paths: Vec<&str> = files
            .iter()
            .filter(|f| f.rel_path.ends_with("SKILL.md"))
            .map(|f| f.rel_path.as_str())
            .collect();
        let mut body_lines = vec![format!("# {} (Plugin Bundle)", name)];
        body_lines.push(String::new());
        body_lines.push(description.clone());
        body_lines.push(String::new());
        if let Some(rel) = manifest_rel {
            body_lines.push(format!("- **Manifest**: `{}`", rel));
        }
        body_lines.push(format!("- **Files discovered**: {}", files.len()));
        if !skill_paths.is_empty() {
            body_lines.push(format!("- **Bundled skills ({})**:", skill_paths.len()));
            for sp in skill_paths.iter().take(20) {
                body_lines.push(format!("  - `{}`", sp));
            }
        }
        let body_markdown = body_lines.join("\n");
        let description_chars = description.chars().count();
        let body_tokens_est = body_markdown.split_whitespace().count();

        let frontmatter = SkillFrontmatter {
            name,
            description,
            license,
            compatibility: None,
            allowed_tools: None,
            metadata,
            extra: BTreeMap::new(),
        };

        Ok(PathInspectResponse {
            path: dir.to_string_lossy().to_string(),
            slug_hint: dir_slug,
            frontmatter,
            body_markdown,
            description_chars,
            body_tokens_est,
            creator,
            declared_version,
            files,
            scan_report,
            lint_issues: Vec::new(),
        })
    })
    .await?;
    Ok(ok_json(res))
}

async fn inspect_skill_file(
    State(state): State<AppState>,
    Query(q): Query<InspectFileQuery>,
) -> Result<Json<ApiEnvelope<FileContentResponse>>, ApiError> {
    let rel_display = q.rel_path.clone();
    let rel = validate_skill_rel_path(&q.rel_path)?;
    let st = state.clone();
    let res = run_blocking(move || {
        let dir = is_allowed_skill_dir(&st, std::path::Path::new(&q.path))?;
        let full = dir.join(&rel);
        if !full.is_file() {
            return Err(SkillError::NotFound(format!(
                "file '{}' not found",
                rel_display
            )));
        }
        let content = std::fs::read_to_string(&full)
            .map_err(|e| SkillError::InvalidArgs(format!("file is not valid UTF-8 text: {}", e)))?;
        Ok(FileContentResponse {
            rel_path: rel.to_string_lossy().replace('\\', "/"),
            content,
        })
    })
    .await?;
    Ok(ok_json(res))
}

async fn list_quarantine(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<QuarantineSummary>>>, ApiError> {
    let db_arc = state.db.clone();
    let list = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        build_quarantine_summaries(&db)
    })
    .await?;
    Ok(ok_json(list))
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

#[derive(Deserialize)]
struct QuarantineGitReq {
    url: String,
    ref_name: Option<String>,
    skill_path: Option<String>,
    #[serde(default)]
    allow_multi: bool,
}

async fn post_quarantine_git(
    State(state): State<AppState>,
    Json(req): Json<QuarantineGitReq>,
) -> Result<Json<ApiEnvelope<IngestOutcome>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let outcome = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        let ingest_req = IngestRequest {
            source: req.url,
            source_type: None,
            ref_name: req.ref_name,
            skill_path: req.skill_path,
            replaces_slug: None,
            allow_multi: req.allow_multi,
        };
        ingest_into_quarantine(&db, &st.layout, &config, &registry, &ingest_req)
    })
    .await?;
    Ok(ok_json(outcome))
}

#[derive(Deserialize)]
struct QuarantineMarkdownReq {
    #[serde(default = "default_md_name")]
    filename: String,
    content: String,
}

fn default_md_name() -> String {
    "SKILL.md".to_string()
}

async fn post_quarantine_markdown(
    State(state): State<AppState>,
    Json(req): Json<QuarantineMarkdownReq>,
) -> Result<Json<ApiEnvelope<QuarantineDetail>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let detail = run_blocking(move || {
        let config = st.load_config()?;
        let registry = st.load_registry()?;
        let db = st.db.lock().expect("db mutex");
        ingest_markdown_into_quarantine(
            &db,
            &st.layout,
            &config,
            &registry,
            &req.filename,
            &req.content,
        )
    })
    .await?;
    Ok(ok_json(detail))
}

async fn post_quarantine_purge(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<usize>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let st = state.clone();
    let purged = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        purge_expired_quarantine(&db, &st.layout)
    })
    .await?;
    Ok(ok_json(purged))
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
        let abs = st.layout.resolve_quarantine_content_dir(&id).join(&rel);
        if !abs.is_file() {
            return Err(SkillError::NotFound(format!(
                "quarantine file '{}'",
                rel_path
            )));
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

async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<Vec<ProjectSummary>>>, ApiError> {
    let db_arc = state.db.clone();
    let list = run_blocking(move || {
        let db = db_arc.lock().expect("db mutex");
        build_projects_data(&db)
    })
    .await?;
    Ok(ok_json(list))
}

#[derive(Deserialize)]
struct CreateProjectReq {
    path: String,
    name: Option<String>,
}

fn resolve_git_common_dir(project_root: &std::path::Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let p = PathBuf::from(&raw);
    Some(if p.is_absolute() {
        p
    } else {
        project_root.join(p)
    })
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

async fn list_mcp_servers() -> Result<Json<ApiEnvelope<McpDiscoveryResult>>, ApiError> {
    let res = run_blocking(|| Ok(scan_mcp_servers())).await?;
    Ok(ok_json(res))
}

/// Version, health and update status for each MCP registration. PyPI / npm are asked at most
/// once a day unless `force`; entry points are run with `--version` once a day, and again
/// as soon as the program file changes.
async fn get_mcp_updates(
    State(state): State<AppState>,
    Query(q): Query<MarketplaceUpdatesQuery>,
) -> Result<Json<ApiEnvelope<McpUpdatesResult>>, ApiError> {
    let cache_path = state.home.join("mcp-updates.json");
    let handle = tokio::runtime::Handle::current();
    let res = run_blocking(move || {
        let servers = scan_mcp_servers().servers;
        let roots = InstallerRoots::detect();
        let client = reqwest::Client::builder()
            .user_agent("skilldeck")
            .build()
            .map_err(|e| SkillError::NetworkOrGit(e.to_string()))?;
        let latest = |reg: &str, pkg: &str| handle.block_on(fetch_latest_version(&client, reg, pkg));
        Ok(check_mcp_updates(
            &McpUpdateCheck {
                servers: &servers,
                roots: &roots,
                cache_path: &cache_path,
                now: time::OffsetDateTime::now_utc(),
                force: q.force,
            },
            &latest,
            &probe_entry_point,
        ))
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Deserialize)]
struct McpUpdateReq {
    runtime: String,
    name: String,
    #[serde(default)]
    scope: Option<String>,
}

/// Runs the installer's own upgrade command for one registration. The command comes from what
/// Skilldeck finds on disk for that registration, never from the request.
async fn post_mcp_update(
    State(state): State<AppState>,
    Json(req): Json<McpUpdateReq>,
) -> Result<Json<ApiEnvelope<Vec<CliExecutionResult>>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let spec = run_blocking(move || {
        let entry = scan_mcp_servers()
            .servers
            .into_iter()
            .find(|e| {
                e.runtime == req.runtime
                    && e.name == req.name
                    && req.scope.as_deref().is_none_or(|s| s == e.scope)
            })
            .ok_or_else(|| SkillError::NotFound(format!("MCP server {} for {}", req.name, req.runtime)))?;
        build_mcp_upgrade_command(&entry, &InstallerRoots::detect())
    })
    .await?;
    let (spec, env) = spec;
    let results = vec![skilldeck_sync::execute_cli_spec_env(&spec, &env).await?];
    Ok(ok_json(results))
}

#[derive(Deserialize)]
struct MarketplaceUpdatesQuery {
    #[serde(default)]
    force: bool,
}

/// Read-only update check: offline catalog comparison every call, remote HEADs at most once a day.
async fn get_marketplace_updates(
    State(state): State<AppState>,
    Query(q): Query<MarketplaceUpdatesQuery>,
) -> Result<Json<ApiEnvelope<MarketplaceUpdatesResult>>, ApiError> {
    let cache_path = state.home.join("marketplace-updates.json");
    let res = run_blocking(move || {
        let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| skilldeck_core::user_home_dir().map(|h| h.join(".claude")));
        let codex_home = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| skilldeck_core::user_home_dir().map(|h| h.join(".codex")))
            .filter(|p| p.is_dir());
        let gemini_home = skilldeck_core::user_home_dir()
            .map(|h| h.join(".gemini"))
            .filter(|p| p.is_dir());
        Ok(match claude_dir {
            Some(dir) => check_marketplace_updates(
                &UpdateCheck {
                    claude_dir: &dir,
                    codex_home: codex_home.as_deref(),
                    gemini_home: gemini_home.as_deref(),
                    cache_path: &cache_path,
                    now: time::OffsetDateTime::now_utc(),
                    force_remote: q.force,
                },
                &ls_remote_head,
            ),
            None => MarketplaceUpdatesResult {
                marketplaces: vec![],
                remote_checked_at: None,
                remote_checked_now: false,
                warnings: vec!["Couldn't find your home folder.".into()],
            },
        })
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

static TOOLS_CHECK_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

async fn get_tools_status(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<ToolsOverview>>, ApiError> {
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        build_tools_overview(&db, &st.layout)
    })
    .await?;

    if overview.check_stale
        && state.layout.vault_db().is_file()
        && !TOOLS_CHECK_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        let db_arc = state.db.clone();
        let layout = state.layout.clone();
        tokio::spawn(async move {
            let _ = check_tool_versions(&db_arc, &layout).await;
            TOOLS_CHECK_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    Ok(ok_json(overview))
}

async fn post_tools_check(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<ToolsOverview>>, ApiError> {
    let overview = check_tool_versions(&state.db, &state.layout).await?;
    Ok(ok_json(overview))
}

#[derive(Deserialize, Default)]
struct ToolsUpdateReq {
    #[serde(default)]
    tool: Option<String>,
}

async fn post_tools_update(
    State(state): State<AppState>,
    Json(req): Json<ToolsUpdateReq>,
) -> Result<Json<ApiEnvelope<ToolsOverview>>, ApiError> {
    let _guard = state.sync_lock.lock().await;
    let target = req.tool.unwrap_or_else(|| "all".into());
    let overview = update_tools(&state.db, &state.layout, &target).await?;
    Ok(ok_json(overview))
}

#[derive(Clone, Serialize)]
struct ScanRunWithFindings {
    #[serde(flatten)]
    run: ScanRunRecord,
    findings: Vec<ScanFindingRecord>,
}

#[derive(Clone, Serialize)]
struct SecurityOverviewResponse {
    tools: ToolsOverview,
    llm: LlmConfig,
    cli_harnesses: Vec<CliHarnessStatus>,
    api_providers: Vec<ApiProviderOption>,
    scan_runs: Vec<ScanRunWithFindings>,
}

async fn get_security_overview(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<SecurityOverviewResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        let cli_harnesses = detect_cli_harnesses();
        let api_providers = detect_api_providers();
        let db = st.db.lock().expect("db mutex");
        let tools = build_tools_overview(&db, &st.layout)?;
        let runs = db.list_latest_scan_runs()?;
        let mut scan_runs = Vec::with_capacity(runs.len());
        for run in runs {
            let findings = db.list_scan_findings(&run.id)?;
            scan_runs.push(ScanRunWithFindings { run, findings });
        }
        Ok(SecurityOverviewResponse {
            tools,
            llm: config.llm,
            cli_harnesses,
            api_providers,
            scan_runs,
        })
    })
    .await?;
    Ok(ok_json(res))
}

#[derive(Clone, Serialize)]
struct LlmSettingsResponse {
    config: LlmConfig,
    cli_harnesses: Vec<CliHarnessStatus>,
    api_providers: Vec<ApiProviderOption>,
}

fn validate_llm_config(cfg: &LlmConfig) -> Result<(), SkillError> {
    match cfg.mode.trim().to_ascii_lowercase().as_str() {
        "off" | "cli" | "api" => {}
        other => {
            return Err(SkillError::InvalidArgs(format!(
                "invalid llm mode '{}'; expected off, cli, or api",
                other
            )));
        }
    }
    match cfg.cli_harness.trim().to_ascii_lowercase().as_str() {
        "cc" | "agy" | "codex" => {}
        other => {
            return Err(SkillError::InvalidArgs(format!(
                "invalid cli_harness '{}'; expected cc, agy, or codex",
                other
            )));
        }
    }
    match cfg.api_provider.trim().to_ascii_lowercase().as_str() {
        "openai" | "anthropic" | "gemini" | "nv_build" | "ollama" | "openai_compatible" => {}
        other => {
            return Err(SkillError::InvalidArgs(format!(
                "invalid api_provider '{}'",
                other
            )));
        }
    }
    match cfg.reasoning_effort.trim().to_ascii_lowercase().as_str() {
        "low" | "medium" | "high" => {}
        other => {
            return Err(SkillError::InvalidArgs(format!(
                "invalid reasoning_effort '{}'; expected low, medium, or high",
                other
            )));
        }
    }
    Ok(())
}

async fn get_llm_settings(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<LlmSettingsResponse>>, ApiError> {
    let st = state.clone();
    let res = run_blocking(move || {
        let config = st.load_config()?;
        Ok(LlmSettingsResponse {
            config: config.llm,
            cli_harnesses: detect_cli_harnesses(),
            api_providers: detect_api_providers(),
        })
    })
    .await?;
    Ok(ok_json(res))
}

async fn put_llm_settings(
    State(state): State<AppState>,
    Json(mut req): Json<LlmConfig>,
) -> Result<Json<ApiEnvelope<LlmSettingsResponse>>, ApiError> {
    req.mode = req.mode.trim().to_ascii_lowercase();
    req.cli_harness = req.cli_harness.trim().to_ascii_lowercase();
    req.api_provider = req.api_provider.trim().to_ascii_lowercase();
    req.reasoning_effort = req.reasoning_effort.trim().to_ascii_lowercase();
    req.model = req
        .model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    validate_llm_config(&req)?;

    let st = state.clone();
    let saved = run_blocking(move || {
        let mut config = st.load_config()?;
        config.llm = req.clone();
        config.save(&st.layout.config_toml())?;
        Ok(LlmSettingsResponse {
            config: config.llm,
            cli_harnesses: detect_cli_harnesses(),
            api_providers: detect_api_providers(),
        })
    })
    .await?;
    Ok(ok_json(saved))
}

#[derive(Deserialize)]
struct SecurityScanReq {
    path: String,
    #[serde(default)]
    target_kind: Option<String>,
    #[serde(default)]
    target_ref: Option<String>,
    #[serde(default)]
    quarantine_id: Option<String>,
    #[serde(default)]
    llm_mode: Option<String>,
    #[serde(default)]
    llm_cli_harness: Option<String>,
    #[serde(default)]
    llm_api_provider: Option<String>,
    #[serde(default)]
    llm_model: Option<String>,
    #[serde(default)]
    llm_effort: Option<String>,
}

#[derive(Serialize)]
struct FullSecurityScanResponse {
    #[serde(flatten)]
    stage1: Stage1ScanOutcome,
    llm_report: Option<LlmVerdictReport>,
    llm_error: Option<String>,
}

async fn post_security_scan(
    State(state): State<AppState>,
    Json(req): Json<SecurityScanReq>,
) -> Result<Json<ApiEnvelope<FullSecurityScanResponse>>, ApiError> {
    let st = state.clone();
    let raw_path = req.path.clone();
    let qid_for_resolve = req.quarantine_id.clone();
    let (allowed_dir, saved_llm) = run_blocking(move || {
        let dir = if let Some(qid) = qid_for_resolve.as_deref()
            && !std::path::Path::new(&raw_path).is_dir()
        {
            validate_single_segment_id(qid)?;
            let resolved_q = st.layout.resolve_quarantine_content_dir(qid);
            is_allowed_skill_dir(&st, &resolved_q)?
        } else {
            is_allowed_skill_dir(&st, std::path::Path::new(&raw_path))?
        };
        let cfg = st.load_config()?;
        Ok((dir, cfg.llm))
    })
    .await?;

    let effective_llm = LlmConfig {
        mode: req
            .llm_mode
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| saved_llm.mode.clone()),
        cli_harness: req
            .llm_cli_harness
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| saved_llm.cli_harness.clone()),
        api_provider: req
            .llm_api_provider
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| saved_llm.api_provider.clone()),
        model: req
            .llm_model
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| saved_llm.model.clone()),
        reasoning_effort: req
            .llm_effort
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| saved_llm.reasoning_effort.clone()),
    };
    validate_llm_config(&effective_llm)?;

    let target_kind = req.target_kind.unwrap_or_else(|| "local".into());
    let target_ref = req
        .target_ref
        .unwrap_or_else(|| allowed_dir.to_string_lossy().to_string());

    let mut outcome = run_stage1_scan(
        &state.db,
        &state.layout,
        &target_kind,
        &target_ref,
        &allowed_dir,
    )
    .await?;

    let mut llm_report = None;
    let mut llm_error = None;
    if effective_llm.mode != "off" {
        match run_stage2_llm_review(
            &state.layout,
            &effective_llm,
            &outcome,
            &target_ref,
            &allowed_dir,
        )
        .await
        {
            Ok(Some(report)) => {
                let provider_label = report.provider_or_harness.clone();
                let details_json = serde_json::to_string(&report).unwrap_or_else(|_| "{}".into());
                let final_verdict = if outcome.run.verdict == "REJECT" || report.verdict == "REJECT"
                {
                    "REJECT".to_string()
                } else {
                    report.verdict.clone()
                };
                let updated_summary = format!("{} · LLM: {}", outcome.run.summary, report.summary);
                let updated_score = match final_verdict.as_str() {
                    "REJECT" => outcome.run.risk_score.max(75),
                    "CAUTION" => outcome.run.risk_score.max(35),
                    _ => outcome.run.risk_score,
                };
                if let Ok(db) = state.db.lock() {
                    let _ = db.update_scan_run_llm(
                        &outcome.run.id,
                        &effective_llm.mode,
                        Some(&provider_label),
                        report.model.as_deref(),
                        Some(&report.effort),
                        &final_verdict,
                        updated_score,
                        &updated_summary,
                        &details_json,
                    );
                }
                outcome.run.llm_mode = effective_llm.mode.clone();
                outcome.run.llm_provider = Some(provider_label);
                outcome.run.llm_model = report.model.clone();
                outcome.run.llm_effort = Some(report.effort.clone());
                outcome.run.verdict = final_verdict;
                outcome.run.risk_score = updated_score;
                outcome.run.summary = updated_summary;
                outcome.run.llm_details_json = details_json;
                llm_report = Some(report);
            }
            Ok(None) => {}
            Err(e) => {
                llm_error = Some(e.to_string());
                outcome
                    .warnings
                    .push(format!("Stage 2 LLM triage failed: {}", e));
            }
        }
    }

    if let Some(qid) = req.quarantine_id
        && let Ok(db) = state.db.lock()
        && let Ok(Some(mut entry)) = db.get_quarantine_entry(&qid)
    {
        entry.latest_scan_run_id = Some(outcome.run.id.clone());
        let _ = db.upsert_quarantine_entry(&entry);
    }

    Ok(ok_json(FullSecurityScanResponse {
        stage1: outcome,
        llm_report,
        llm_error,
    }))
}

#[derive(Serialize)]
struct QuarantineCompatibleResponse {
    quarantine_id: String,
    verdict: String,
    source_hint: String,
    default_plugin: Option<String>,
    compatible_harnesses: Vec<CompatibleHarnessOption>,
    /// What the scanned source is: any of "marketplace", "plugin", "mcp_server", "skills".
    kinds: Vec<String>,
    marketplace_name: Option<String>,
    marketplace_plugins: Vec<String>,
    skills: Vec<String>,
    /// Launch command read from the source's server.json, when it has one.
    mcp: Option<skilldeck_sync::McpProposal>,
    /// Agents whose command-line tool is on PATH.
    agents_with_cli: Vec<String>,
}

fn effective_quarantine_verdict(
    db: &skilldeck_core::VaultDb,
    id: &str,
) -> Result<String, SkillError> {
    if let Ok(Some(entry)) = db.get_quarantine_entry(id)
        && let Some(run_id) = entry.latest_scan_run_id
        && let Ok(Some(run)) = db.get_scan_run(&run_id)
    {
        return Ok(run.verdict);
    }
    let item = db
        .get_quarantine_item(id)?
        .ok_or_else(|| SkillError::NotFound(format!("quarantine item '{}'", id)))?;
    let v = match item.risk_grade.as_str() {
        "critical" | "high" => "REJECT",
        "medium" => "CAUTION",
        _ => "APPROVE",
    };
    Ok(v.to_string())
}

async fn get_quarantine_compatible(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiEnvelope<QuarantineCompatibleResponse>>, ApiError> {
    validate_single_segment_id(&id)?;
    let st = state.clone();
    let res = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        let item = db
            .get_quarantine_item(&id)?
            .ok_or_else(|| SkillError::NotFound(format!("quarantine item '{}'", id)))?;
        let verdict = effective_quarantine_verdict(&db, &id)?;
        let content_dir = st.layout.resolve_quarantine_content_dir(&id);
        let source_hint = item
            .source_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| content_dir.to_string_lossy().to_string());
        let default_plugin = resolve_default_marketplace_plugin(&content_dir);
        let compatible_harnesses = detect_compatible_harnesses(&content_dir, &source_hint);
        let inv = skilldeck_sync::ingest::classify_repo(&content_dir, false);
        let mcp = skilldeck_sync::mcp_proposal(&content_dir);
        let is_marketplace = content_dir.join(".claude-plugin/marketplace.json").is_file()
            || content_dir.join(".agents/plugins/marketplace.json").is_file();
        let mut kinds = Vec::new();
        if is_marketplace {
            kinds.push("marketplace".to_string());
        }
        if inv.detected_kind == "plugin" && !is_marketplace {
            kinds.push("plugin".to_string());
        }
        if mcp.is_some() {
            kinds.push("mcp_server".to_string());
        }
        if !inv.skills_found.is_empty() {
            kinds.push("skills".to_string());
        }
        let agents_with_cli = ["claude-code", "codex", "antigravity-cli"]
            .iter()
            .filter(|h| resolve_marketplace_cli(h).is_some())
            .map(|h| h.to_string())
            .collect();
        Ok(QuarantineCompatibleResponse {
            quarantine_id: id,
            verdict,
            source_hint,
            default_plugin,
            compatible_harnesses,
            kinds,
            marketplace_name: inv.marketplace_name.clone(),
            marketplace_plugins: inv.marketplace_plugins.clone(),
            skills: inv.skills_found.clone(),
            mcp,
            agents_with_cli,
        })
    })
    .await?;
    Ok(ok_json(res))
}

async fn get_marketplaces(
    State(state): State<AppState>,
) -> Result<Json<ApiEnvelope<MarketplacesOverview>>, ApiError> {
    let st = state.clone();
    let ov = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;
    Ok(ok_json(ov))
}

#[derive(Deserialize)]
struct MarketplaceInstallReq {
    harness_ids: Vec<String>,
    plugin_or_source: String,
    #[serde(default)]
    marketplace: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    quarantine_id: Option<String>,
    #[serde(default)]
    confirm_caution: bool,
}

async fn post_marketplace_install(
    State(state): State<AppState>,
    Json(req): Json<MarketplaceInstallReq>,
) -> Result<Json<ApiEnvelope<MarketplaceOpResponse>>, ApiError> {
    if req.harness_ids.is_empty() {
        return Err(ApiError(SkillError::InvalidArgs(
            "select at least one target harness".into(),
        )));
    }
    for h in &req.harness_ids {
        ensure_native_cli_supported(h)?;
    }

    let _guard = state.sync_lock.lock().await;

    if let Some(ref qid) = req.quarantine_id {
        validate_single_segment_id(qid)?;
        let db = state.db.lock().expect("db mutex");
        let verdict = effective_quarantine_verdict(&db, qid)?;
        enforce_quarantine_verdict_gate(&verdict, req.confirm_caution)?;
    }

    let mut all_specs = Vec::new();
    for h in &req.harness_ids {
        let bin = resolve_marketplace_cli(h).ok_or_else(|| {
            SkillError::NotFound(format!(
                "native CLI for harness '{}' is not installed on PATH",
                h
            ))
        })?;
        let specs = build_install_commands(
            h,
            bin,
            &req.plugin_or_source,
            req.marketplace.as_deref(),
            req.scope.as_deref(),
        )?;
        all_specs.extend(specs);
    }

    let results = run_cli_specs(&all_specs).await?;
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;

    Ok(ok_json(MarketplaceOpResponse { results, overview }))
}

#[derive(Deserialize)]
struct MarketplaceUpdateReq {
    harness_id: String,
    #[serde(default)]
    plugin: Option<String>,
    #[serde(default)]
    marketplace: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

async fn post_marketplace_update(
    State(state): State<AppState>,
    Json(req): Json<MarketplaceUpdateReq>,
) -> Result<Json<ApiEnvelope<MarketplaceOpResponse>>, ApiError> {
    ensure_native_cli_supported(&req.harness_id)?;
    let _guard = state.sync_lock.lock().await;
    let bin = resolve_marketplace_cli(&req.harness_id).ok_or_else(|| {
        SkillError::NotFound(format!(
            "native CLI for harness '{}' is not installed on PATH",
            req.harness_id
        ))
    })?;
    let specs = build_update_commands(
        &req.harness_id,
        bin,
        req.plugin.as_deref(),
        req.marketplace.as_deref(),
        req.scope.as_deref(),
    )?;
    let results = run_cli_specs(&specs).await?;
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;

    Ok(ok_json(MarketplaceOpResponse { results, overview }))
}

#[derive(Deserialize)]
struct MarketplaceAddReq {
    harness_ids: Vec<String>,
    /// The scanned source to add. Its Git URL is taken from the Quarantine record, not the request.
    quarantine_id: String,
    #[serde(default)]
    confirm_caution: bool,
}

/// The scanned item's verdict must allow installing, and returns its recorded source.
fn vetted_source(state: &AppState, qid: &str, confirm_caution: bool) -> Result<(String, std::path::PathBuf), SkillError> {
    validate_single_segment_id(qid)?;
    let db = state.db.lock().expect("db mutex");
    let item = db
        .get_quarantine_item(qid)?
        .ok_or_else(|| SkillError::NotFound(format!("quarantine item '{}'", qid)))?;
    let verdict = effective_quarantine_verdict(&db, qid)?;
    enforce_quarantine_verdict_gate(&verdict, confirm_caution)?;
    let dir = state.layout.resolve_quarantine_content_dir(qid);
    Ok((item.source_url.unwrap_or_default().trim().to_string(), dir))
}

/// Registers a marketplace (catalog) with each chosen agent through that agent's own CLI.
/// Adding a catalog installs nothing; plugins are still installed (and vetted) separately.
async fn post_marketplace_add(
    State(state): State<AppState>,
    Json(req): Json<MarketplaceAddReq>,
) -> Result<Json<ApiEnvelope<MarketplaceOpResponse>>, ApiError> {
    if req.harness_ids.is_empty() {
        return Err(ApiError(SkillError::InvalidArgs(
            "choose at least one agent".into(),
        )));
    }
    // Only something scanned in Quarantine, with a verdict that allows it, can be added.
    let (source, _) = vetted_source(&state, &req.quarantine_id, req.confirm_caution)?;
    if source.is_empty() {
        return Err(ApiError(SkillError::InvalidArgs(
            "this item wasn't imported from a Git URL, so there's no marketplace source to add".into(),
        )));
    }
    // Refuse the whole request up front if any agent can't do it; never run half a plan.
    let mut specs = Vec::new();
    for h in &req.harness_ids {
        marketplace_add_support(h).map_err(|why| ApiError(SkillError::InvalidArgs(why.into())))?;
        let bin = resolve_marketplace_cli(h).ok_or_else(|| {
            SkillError::NotFound(format!("{h}'s command-line tool isn't installed on PATH"))
        })?;
        specs.push(build_marketplace_add_command(h, bin, &source)?);
    }
    let _guard = state.sync_lock.lock().await;
    // Every agent gets its own result line, even if an earlier one fails to start.
    let results = skilldeck_sync::run_cli_specs_all(&specs).await;
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;
    Ok(ok_json(MarketplaceOpResponse { results, overview }))
}

#[derive(Deserialize)]
struct McpAddReq {
    harness_ids: Vec<String>,
    quarantine_id: String,
    #[serde(default)]
    confirm_caution: bool,
}

/// Registers a scanned MCP server with each chosen agent through its own CLI. The launch
/// command comes from the scanned server.json, never from the request.
async fn post_mcp_add(
    State(state): State<AppState>,
    Json(req): Json<McpAddReq>,
) -> Result<Json<ApiEnvelope<MarketplaceOpResponse>>, ApiError> {
    if req.harness_ids.is_empty() {
        return Err(ApiError(SkillError::InvalidArgs("choose at least one agent".into())));
    }
    let (_, dir) = vetted_source(&state, &req.quarantine_id, req.confirm_caution)?;
    let proposal = skilldeck_sync::mcp_proposal(&dir).ok_or_else(|| {
        SkillError::InvalidArgs("this source has no server.json describing an MCP server".into())
    })?;
    let mut specs = Vec::new();
    for h in &req.harness_ids {
        skilldeck_sync::mcp_add_support(h)
            .map_err(|why| ApiError(SkillError::InvalidArgs(why.into())))?;
        let bin = resolve_marketplace_cli(h).ok_or_else(|| {
            SkillError::NotFound(format!("{h}'s command-line tool isn't installed on PATH"))
        })?;
        specs.push(skilldeck_sync::build_mcp_add_command(h, bin, &proposal)?);
    }
    let _guard = state.sync_lock.lock().await;
    let results = skilldeck_sync::run_cli_specs_all(&specs).await;
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;
    Ok(ok_json(MarketplaceOpResponse { results, overview }))
}

#[derive(Deserialize)]
struct MarketplaceUninstallReq {
    harness_id: String,
    plugin: String,
    #[serde(default)]
    scope: Option<String>,
}

async fn post_marketplace_uninstall(
    State(state): State<AppState>,
    Json(req): Json<MarketplaceUninstallReq>,
) -> Result<Json<ApiEnvelope<MarketplaceOpResponse>>, ApiError> {
    ensure_native_cli_supported(&req.harness_id)?;
    let _guard = state.sync_lock.lock().await;
    let bin = resolve_marketplace_cli(&req.harness_id).ok_or_else(|| {
        SkillError::NotFound(format!(
            "native CLI for harness '{}' is not installed on PATH",
            req.harness_id
        ))
    })?;
    let spec = build_uninstall_command(&req.harness_id, bin, &req.plugin, req.scope.as_deref())?;
    let results = run_cli_specs(&[spec]).await?;
    let st = state.clone();
    let overview = run_blocking(move || {
        let db = st.db.lock().expect("db mutex");
        sync_marketplaces_from_disk(&db)
    })
    .await?;

    Ok(ok_json(MarketplaceOpResponse { results, overview }))
}
