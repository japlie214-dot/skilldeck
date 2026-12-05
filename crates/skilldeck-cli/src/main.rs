use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use skilldeck_core::{
    AdaptersRegistry, ExitCode, GlobalConfig, LockEntry, ProjectRecord, ProjectionRecord,
    Result, SkillError, SkillLockfile, SkillSlug, VaultDb, VaultLayout, new_uuid_v7,
    normalize_path_key, now_rfc3339,
};
use skilldeck_lint::{
    RuleEngine, Severity, detect_trigger_overlaps, lint_single_skill, sanitize_terminal_text,
    scan_skill_dir,
};
use skilldeck_sync::{
    IngestOutcome, IngestRequest, ResolveAction, apply_adopt, approve_quarantine_item,
    backup_directory, check_updates_into_quarantine, diff_skill_dirs, get_quarantine_detail,
    ingest_into_quarantine, reconcile_all, refresh_project_git_exclude, remove_materialized_path,
    resolve_drift, resolve_git_common_dir, resolve_target_skill_dir, scan_adoptable,
    scan_plugin_skills, sync_all, sync_single_projection,
};

#[derive(Parser)]
#[command(
    name = "skilldeck",
    version,
    about = "Local-first AI agent skill manager, security preflight workbench, and sync matrix"
)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start local server on 127.0.0.1 and open the Skilldeck Webapp
    Ui {
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        no_open: bool,
    },
    /// Scan detected local targets, deduplicate identical skills, and import into vault
    Adopt {
        #[arg(long)]
        project: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Fetch an external or local skill into quarantine, scan, and approve
    Add {
        source: String,
        #[arg(long = "ref")]
        ref_name: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        trust_local: bool,
        #[arg(long = "target")]
        targets: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
    /// List canonical vault skills with status, risk grade, budgets, and targets
    List {
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        drifted: bool,
    },
    /// Enable or disable a skill on a target (global or project scope)
    Toggle {
        slug: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long, conflicts_with = "off")]
        on: bool,
        #[arg(long, conflicts_with = "on")]
        off: bool,
        #[arg(long)]
        sync_mode: Option<String>,
        #[arg(long)]
        git_exclude: bool,
    },
    /// Reconcile all safe projections without overwriting target conflicts
    Sync {
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Show unified diff for drifted targets or staged quarantine updates
    Diff {
        slug: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        quarantine: Option<String>,
    },
    /// Resolve a target_modified or conflict projection explicitly
    Resolve {
        slug: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long, conflicts_with = "revert")]
        promote: bool,
        #[arg(long, conflicts_with = "promote")]
        revert: bool,
    },
    /// Fetch upstream changes for Git-sourced skills into quarantine
    Update {
        slug: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        check_only: bool,
    },
    /// Run security preflight, budget meter, trigger overlap, and portability checks
    Lint {
        slug: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        fail_on: Option<String>,
    },
    /// Manage and apply named skill loadouts
    Profile(ProfileArgs),
    /// Export or install deterministic skilldeck.lock.json
    Lock(LockArgs),
    /// Register or inspect local project repositories
    Project(ProjectArgs),
    /// Discover skills bundled inside local runtime plugins (read-only)
    Plugins {
        #[arg(long)]
        runtime: Option<String>,
        #[arg(long)]
        enabled_only: bool,
    },
    /// Remove projections and/or delete canonical skill from vault
    Remove {
        slug: String,
        #[arg(long)]
        vault: bool,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args)]
struct ProfileArgs {
    #[command(subcommand)]
    subcommand: ProfileSub,
}

#[derive(Subcommand)]
enum ProfileSub {
    List,
    Create {
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long = "skill")]
        skills: Vec<String>,
    },
    Apply {
        name: String,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long = "target")]
        targets: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    Delete {
        name: String,
    },
}

#[derive(Args)]
struct LockArgs {
    #[command(subcommand)]
    subcommand: LockSub,
}

#[derive(Subcommand)]
enum LockSub {
    Export {
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    Install {
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Args)]
struct ProjectArgs {
    #[command(subcommand)]
    subcommand: ProjectSub,
}

#[derive(Subcommand)]
enum ProjectSub {
    List,
    Add { path: PathBuf, #[arg(long)] name: Option<String> },
    Remove { path: PathBuf },
}

#[derive(Serialize)]
struct JsonEnvelope<T: Serialize> {
    ok: bool,
    exit_code: i32,
    command: String,
    data: T,
    warnings: Vec<String>,
    errors: Vec<String>,
}

fn emit_json<T: Serialize>(
    exit_code: ExitCode,
    command: &str,
    data: T,
    warnings: Vec<String>,
    errors: Vec<String>,
) {
    let env = JsonEnvelope {
        ok: exit_code == ExitCode::Ok,
        exit_code: exit_code.as_i32(),
        command: command.to_string(),
        data,
        warnings: warnings
            .into_iter()
            .map(|w| sanitize_terminal_text(&w))
            .collect(),
        errors: errors
            .into_iter()
            .map(|e| sanitize_terminal_text(&e))
            .collect(),
    };
    println!("{}", serde_json::to_string_pretty(&env).unwrap_or_default());
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "skilldeck=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let json_mode = cli.json;
    let cmd_name = command_name(&cli.command);

    match run_cli(cli).await {
        Ok(code) => std::process::exit(code.as_i32()),
        Err(err) => {
            let code = err.exit_code();
            let msg = sanitize_terminal_text(&err.to_string());
            if json_mode {
                emit_json(code, cmd_name, serde_json::json!(null), vec![], vec![msg]);
            } else {
                eprintln!("error: {}", msg);
            }
            std::process::exit(code.as_i32());
        }
    }
}

fn command_name(cmd: &Commands) -> &'static str {
    match cmd {
        Commands::Ui { .. } => "ui",
        Commands::Adopt { .. } => "adopt",
        Commands::Add { .. } => "add",
        Commands::List { .. } => "list",
        Commands::Toggle { .. } => "toggle",
        Commands::Sync { .. } => "sync",
        Commands::Diff { .. } => "diff",
        Commands::Resolve { .. } => "resolve",
        Commands::Update { .. } => "update",
        Commands::Lint { .. } => "lint",
        Commands::Profile(_) => "profile",
        Commands::Lock(_) => "lock",
        Commands::Project(_) => "project",
        Commands::Plugins { .. } => "plugins",
        Commands::Remove { .. } => "remove",
    }
}

async fn run_cli(cli: Cli) -> Result<ExitCode> {
    let layout = VaultLayout::resolve()?;
    layout.ensure_dirs()?;

    if let Commands::Ui { port, no_open } = cli.command {
        skilldeck_server::serve(layout, port, no_open).await?;
        return Ok(ExitCode::Ok);
    }

    let config = GlobalConfig::load_or_default(&layout.config_toml())?;
    let registry = AdaptersRegistry::load(&layout.adapters_toml())?;
    let db = VaultDb::open(&layout.vault_db())?;
    let json_mode = cli.json;

    let code = match cli.command {
        Commands::Ui { .. } => unreachable!(),
        Commands::Adopt { project, yes } => {
            let scan = scan_adoptable(&db, &registry, project)?;
            if scan.ready.is_empty() && scan.conflicts.is_empty() {
                if json_mode {
                    emit_json(ExitCode::Ok, "adopt", &scan, vec![], vec![]);
                } else {
                    println!("No unmanaged skills found across detected targets.");
                }
                ExitCode::Ok
            } else if yes || json_mode && scan.conflicts.is_empty() {
                let res = apply_adopt(&db, &layout, &config, &scan, &[])?;
                if json_mode {
                    emit_json(ExitCode::Ok, "adopt", &res, vec![], vec![]);
                } else {
                    println!(
                        "Adopted {} skill(s), linked {} projection(s); {} conflict(s) skipped.",
                        res.adopted_slugs.len(),
                        res.created_projections,
                        scan.conflicts.len()
                    );
                }
                ExitCode::Ok
            } else {
                println!(
                    "Found {} ready skill(s) and {} divergent conflict(s):",
                    scan.ready.len(),
                    scan.conflicts.len()
                );
                for r in &scan.ready {
                    println!(
                        "  + {} ({} copy/copies)",
                        sanitize_terminal_text(&r.slug),
                        r.instances.len()
                    );
                }
                for c in &scan.conflicts {
                    println!(
                        "  ! {} (CONFLICT across {} targets; resolve in `skilldeck ui`)",
                        sanitize_terminal_text(&c.slug),
                        c.instances.len()
                    );
                }
                if !scan.ready.is_empty() && confirm_prompt("Adopt ready skills into vault?")? {
                    let res = apply_adopt(&db, &layout, &config, &scan, &[])?;
                    println!(
                        "Adopted {} skill(s) into {}.",
                        res.adopted_slugs.len(),
                        layout.store_dir().display()
                    );
                }
                ExitCode::Ok
            }
        }
        Commands::Add {
            source,
            ref_name,
            path,
            trust_local,
            targets,
            yes,
        } => {
            let outcome = ingest_into_quarantine(
                &db,
                &layout,
                &config,
                &registry,
                &IngestRequest {
                    source,
                    source_type: None,
                    ref_name,
                    skill_path: path,
                    replaces_slug: None,
                    allow_multi: yes,
                },
            )?;
            match outcome {
                IngestOutcome::NeedsSelection {
                    staging_id,
                    candidates,
                } => {
                    if json_mode {
                        emit_json(
                            ExitCode::InvalidArgs,
                            "add",
                            serde_json::json!({ "staging_id": staging_id, "candidates": candidates }),
                            vec!["Multiple skills found; re-run with --path <dir> or --yes".into()],
                            vec![],
                        );
                    } else {
                        println!("Multiple skills found in source; pass --path <dir> or --yes:");
                        for c in candidates {
                            println!(
                                "  {}  ({})",
                                sanitize_terminal_text(&c.rel_skill_dir),
                                sanitize_terminal_text(&c.proposed_slug)
                            );
                        }
                    }
                    ExitCode::InvalidArgs
                }
                IngestOutcome::Staged { items } => {
                    let mut approved = Vec::new();
                    for detail in &items {
                        let is_high = matches!(
                            detail.scan_report.risk_grade,
                            Severity::High | Severity::Critical
                        );
                        let (should_approve, confirm_high_risk) =
                            if (trust_local && detail.item.source_type == "local")
                                || (yes && !is_high)
                            {
                                (true, trust_local || !is_high)
                            } else if json_mode {
                                (false, false)
                            } else {
                                println!(
                                    "Staged '{}' [risk: {}] ({} findings)",
                                    sanitize_terminal_text(&detail.item.proposed_slug),
                                    detail.item.risk_grade,
                                    detail.scan_report.unsuppressed_count
                                );
                                for f in &detail.scan_report.findings {
                                    println!(
                                        "  [{}] {}:{} {}",
                                        f.severity.as_str(),
                                        sanitize_terminal_text(&f.rel_path),
                                        f.line,
                                        sanitize_terminal_text(&f.message)
                                    );
                                }
                                let confirmed = confirm_prompt("Approve and add to vault?")?;
                                (confirmed, confirmed)
                            };

                        if should_approve {
                            let rec = approve_quarantine_item(
                                &db,
                                &layout,
                                &config,
                                &registry,
                                &detail.item.id,
                                &targets,
                                &[],
                                None,
                                confirm_high_risk,
                            )?;
                            approved.push(rec);
                        }
                    }

                    if json_mode {
                        emit_json(
                            ExitCode::Ok,
                            "add",
                            serde_json::json!({ "staged": items, "approved": approved }),
                            vec![],
                            vec![],
                        );
                    } else {
                        println!(
                            "Staged {} item(s); approved {} into vault.",
                            items.len(),
                            approved.len()
                        );
                    }
                    ExitCode::Ok
                }
            }
        }
        Commands::List {
            target,
            project,
            drifted,
        } => {
            let project_id = match project {
                Some(p) => Some(ensure_project(&db, &p)?.id),
                None => None,
            };
            let scope = if project_id.is_some() {
                "project"
            } else {
                "global"
            };
            reconcile_all(&db, &layout, &registry, Some(scope), project_id.as_deref())?;
            let skills = db.list_skills()?;
            let projs = db.list_projections(Some(scope), project_id.as_deref())?;
            let mut rows = Vec::new();
            for s in skills {
                let s_projs: Vec<_> = projs
                    .iter()
                    .filter(|p| {
                        p.skill_slug == s.slug
                            && target.as_ref().is_none_or(|t| t == &p.target_id)
                    })
                    .cloned()
                    .collect();
                if drifted
                    && !s_projs
                        .iter()
                        .any(|p| p.drift_state != "synced" && p.drift_state != "pending")
                {
                    continue;
                }
                rows.push((s, s_projs));
            }
            if json_mode {
                emit_json(ExitCode::Ok, "list", &rows, vec![], vec![]);
            } else if rows.is_empty() {
                println!("No skills matched.");
            } else {
                for (s, s_projs) in rows {
                    let t_summary: Vec<String> = s_projs
                        .iter()
                        .filter(|p| p.enabled)
                        .map(|p| format!("{}:{}", p.target_id, p.drift_state))
                        .collect();
                    println!(
                        "{:<24} risk={:<8} lint={:<5} {} ch / ~{} tok  [{}]",
                        sanitize_terminal_text(&s.slug),
                        s.risk_grade,
                        s.lint_status,
                        s.description_chars,
                        s.body_tokens_est,
                        t_summary.join(", ")
                    );
                }
            }
            ExitCode::Ok
        }
        Commands::Toggle {
            slug,
            target,
            project,
            on,
            off,
            sync_mode,
            git_exclude,
        } => {
            let slug = SkillSlug::parse_strict(&slug)?;
            if registry.resolve_by_id(&target).is_none() {
                return Err(SkillError::NotFound(format!("target '{}'", target)));
            }
            if db.get_skill(slug.as_str())?.is_none() {
                return Err(SkillError::NotFound(format!("skill '{}'", slug)));
            }
            let (scope, project_id) = match project {
                Some(p) => ("project", Some(ensure_project(&db, &p)?.id)),
                None => ("global", None),
            };
            let existing =
                db.find_projection(slug.as_str(), &target, scope, project_id.as_deref())?;
            let enabled = if on {
                true
            } else if off {
                false
            } else {
                !existing.as_ref().is_some_and(|p| p.enabled)
            };

            let mut proj = existing.unwrap_or_else(|| ProjectionRecord {
                id: new_uuid_v7(),
                skill_slug: slug.to_string(),
                target_id: target.clone(),
                scope: scope.into(),
                project_id: project_id.clone(),
                enabled,
                sync_mode: sync_mode
                    .clone()
                    .unwrap_or_else(|| config.default_sync_mode().into()),
                git_exclude: if scope == "project" { git_exclude } else { false },
                last_synced_hash: None,
                live_hash: None,
                drift_state: "pending".into(),
                last_synced_at: None,
            });
            proj.enabled = enabled;
            if let Some(m) = sync_mode {
                proj.sync_mode = m;
            }
            if scope == "project" {
                proj.git_exclude = git_exclude;
            }
            db.upsert_projection(&proj)?;
            sync_single_projection(&db, &layout, &config, &registry, &mut proj)?;

            if json_mode {
                emit_json(ExitCode::Ok, "toggle", &proj, vec![], vec![]);
            } else {
                println!(
                    "{} on {} ({}): enabled={}, state={}",
                    sanitize_terminal_text(slug.as_str()),
                    target,
                    scope,
                    proj.enabled,
                    proj.drift_state
                );
            }
            ExitCode::Ok
        }
        Commands::Sync {
            project,
            target,
            dry_run,
        } => {
            let (scope, project_id) = match project {
                Some(p) => (Some("project"), Some(ensure_project(&db, &p)?.id)),
                None => (None, None),
            };
            let summary = sync_all(
                &db,
                &layout,
                &config,
                &registry,
                scope,
                project_id.as_deref(),
                target.as_deref(),
                dry_run,
            )?;
            let code = if summary.blocked_conflicts.is_empty() {
                ExitCode::Ok
            } else {
                ExitCode::BlockedByPolicy
            };
            if json_mode {
                emit_json(code, "sync", &summary, summary.warnings.clone(), vec![]);
            } else {
                println!(
                    "Sync {}: pushed={}, removed={}, unchanged={}, blocked={}",
                    if dry_run { "dry-run" } else { "done" },
                    summary.pushed,
                    summary.removed,
                    summary.unchanged,
                    summary.blocked_conflicts.len()
                );
                for b in &summary.blocked_conflicts {
                    println!(
                        "  BLOCKED {} on {} ({}): {}",
                        sanitize_terminal_text(&b.skill_slug),
                        b.target_id,
                        b.drift_state,
                        sanitize_terminal_text(&b.reason)
                    );
                }
            }
            code
        }
        Commands::Diff {
            slug,
            target,
            quarantine,
        } => {
            if let Some(qid) = quarantine {
                let detail = get_quarantine_detail(&db, &layout, &config, &registry, &qid)?;
                if json_mode {
                    emit_json(ExitCode::Ok, "diff", &detail.update_diff, vec![], vec![]);
                } else if let Some(d) = detail.update_diff {
                    for f in d.files {
                        println!("{}", sanitize_terminal_text(&f.unified));
                    }
                } else {
                    println!("No vault comparison available for quarantine item '{}'.", qid);
                }
                ExitCode::Ok
            } else {
                let slug = slug.ok_or_else(|| {
                    SkillError::InvalidArgs("specify <slug> or --quarantine <id>".into())
                })?;
                let slug = SkillSlug::parse_strict(&slug)?;
                let projs = db.list_projections_for_skill(slug.as_str())?;
                let mut diffs = Vec::new();
                for p in projs {
                    if target.as_ref().is_some_and(|t| t != &p.target_id) {
                        continue;
                    }
                    if let Some(t) = registry.resolve_by_id(&p.target_id) {
                        let vault_dir = layout.skill_dir(slug.as_str());
                        let target_dir = resolve_target_skill_dir(&db, &p, &t)?;
                        let d = diff_skill_dirs(&vault_dir, &target_dir, "vault", &p.target_id)?;
                        if d.has_changes {
                            diffs.push(d);
                        }
                    }
                }
                if json_mode {
                    emit_json(ExitCode::Ok, "diff", &diffs, vec![], vec![]);
                } else if diffs.is_empty() {
                    println!("No differences between vault and targets.");
                } else {
                    for d in diffs {
                        for f in d.files {
                            println!("{}", sanitize_terminal_text(&f.unified));
                        }
                    }
                }
                ExitCode::Ok
            }
        }
        Commands::Resolve {
            slug,
            target,
            project,
            promote,
            revert,
        } => {
            if !promote && !revert {
                return Err(SkillError::InvalidArgs(
                    "must pass either --promote or --revert".into(),
                ));
            }
            let slug = SkillSlug::parse_strict(&slug)?;
            let (scope, project_id) = match project {
                Some(p) => ("project", Some(ensure_project(&db, &p)?.id)),
                None => ("global", None),
            };
            let proj = db
                .find_projection(slug.as_str(), &target, scope, project_id.as_deref())?
                .ok_or_else(|| {
                    SkillError::NotFound(format!("projection for '{}' on '{}'", slug, target))
                })?;
            let action = if promote {
                ResolveAction::Promote
            } else {
                ResolveAction::Revert
            };
            let resolved = resolve_drift(&db, &layout, &config, &registry, &proj.id, action)?;
            if json_mode {
                emit_json(ExitCode::Ok, "resolve", &resolved, vec![], vec![]);
            } else {
                println!(
                    "Resolved '{}' on {} -> {}",
                    sanitize_terminal_text(slug.as_str()),
                    target,
                    resolved.drift_state
                );
            }
            ExitCode::Ok
        }
        Commands::Update {
            slug,
            all: _,
            check_only: _,
        } => {
            let updates =
                check_updates_into_quarantine(&db, &layout, &config, &registry, slug.as_deref())?;
            if json_mode {
                emit_json(ExitCode::Ok, "update", &updates, vec![], vec![]);
            } else if updates.is_empty() {
                println!("All tracked Git skills are up to date.");
            } else {
                println!("Staged {} update(s) in quarantine:", updates.len());
                for u in updates {
                    println!(
                        "  {} (id={}, risk={})",
                        sanitize_terminal_text(&u.item.proposed_slug),
                        u.item.id,
                        u.item.risk_grade
                    );
                }
            }
            ExitCode::Ok
        }
        Commands::Lint {
            slug,
            target,
            fail_on,
        } => {
            let resolved = registry.resolve_all();
            let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
            let skills = match &slug {
                Some(s) => {
                    let s = SkillSlug::parse_strict(s)?;
                    vec![
                        db.get_skill(s.as_str())?
                            .ok_or_else(|| SkillError::NotFound(format!("skill '{}'", s)))?,
                    ]
                }
                None => db.list_skills()?,
            };

            let threshold = fail_on
                .as_deref()
                .map(Severity::from_str_lossy)
                .unwrap_or(Severity::Critical);
            let mut worst = Severity::Clean;
            let mut results = Vec::new();
            let mut overlap_inputs = Vec::new();

            for sk in &skills {
                let vault_dir = layout.skill_dir(&sk.slug);
                let baselines = db.list_baselines_for_skill(&sk.slug)?;
                let scan = scan_skill_dir(&vault_dir, &engine, &baselines)?;
                if scan.risk_grade > worst {
                    worst = scan.risk_grade;
                }
                let projs = db.list_projections_for_skill(&sk.slug)?;
                let active_targets: Vec<String> = projs
                    .iter()
                    .filter(|p| p.enabled && target.as_ref().is_none_or(|t| t == &p.target_id))
                    .map(|p| p.target_id.clone())
                    .collect();
                let issues =
                    lint_single_skill(&sk.slug, &vault_dir, &active_targets, &resolved, &config);
                overlap_inputs.push((sk.slug.clone(), sk.description.clone(), active_targets));
                results.push(serde_json::json!({
                    "slug": sk.slug,
                    "scan": scan,
                    "lint_issues": issues,
                }));
            }

            let overlaps = detect_trigger_overlaps(&overlap_inputs, 0.45);
            let code = if fail_on.is_some() && worst >= threshold {
                ExitCode::BlockedByPolicy
            } else {
                ExitCode::Ok
            };

            if json_mode {
                emit_json(
                    code,
                    "lint",
                    serde_json::json!({ "skills": results, "trigger_overlaps": overlaps }),
                    vec![],
                    vec![],
                );
            } else {
                for r in &results {
                    println!(
                        "{}: risk={}",
                        sanitize_terminal_text(r["slug"].as_str().unwrap_or("")),
                        r["scan"]["risk_grade"].as_str().unwrap_or("clean")
                    );
                }
                for ov in &overlaps {
                    println!(
                        "overlap: {} <-> {} ({:.2}) [{}]",
                        sanitize_terminal_text(&ov.skill_a),
                        sanitize_terminal_text(&ov.skill_b),
                        ov.similarity,
                        ov.shared_terms.join(", ")
                    );
                }
            }
            code
        }
        Commands::Profile(args) => handle_profile(&db, &layout, &config, &registry, args, json_mode)?,
        Commands::Lock(args) => handle_lock(&db, &layout, &config, &registry, args, json_mode)?,
        Commands::Project(args) => handle_project(&db, args, json_mode)?,
        Commands::Plugins {
            runtime,
            enabled_only,
        } => {
            let mut result = scan_plugin_skills(&db, &layout)?;
            if let Some(rt) = runtime {
                result.skills.retain(|s| s.runtime == rt);
            }
            if enabled_only {
                result.skills.retain(|s| s.enabled);
            }
            if json_mode {
                emit_json(ExitCode::Ok, "plugins", &result, result.warnings.clone(), vec![]);
            } else if result.skills.is_empty() {
                println!("No plugin-bundled skills discovered.");
            } else {
                println!(
                    "Discovered {} skill(s) across {} plugin(s) ({} enabled, {} catalog ch):",
                    result.skills.len(),
                    result.plugin_count,
                    result.enabled_skill_count,
                    result.total_description_chars
                );
                for s in &result.skills {
                    let state = if s.enabled { "enabled" } else { "disabled" };
                    let vault_tag = if s.vault_matches_hash {
                        "in-vault"
                    } else if s.already_in_vault {
                        "vault-differs"
                    } else {
                        "plugin-only"
                    };
                    println!(
                        "  [{:<14}] {:<24} {:<24} {:<8} risk={:<8} {} ch  ({})",
                        s.runtime,
                        sanitize_terminal_text(&s.plugin_name),
                        sanitize_terminal_text(&s.skill_slug),
                        state,
                        s.risk_grade.as_str(),
                        s.description_chars,
                        vault_tag
                    );
                }
            }
            ExitCode::Ok
        }
        Commands::Remove { slug, vault, yes } => {
            let slug = SkillSlug::parse_strict(&slug)?;
            if db.get_skill(slug.as_str())?.is_none() {
                return Err(SkillError::NotFound(format!("skill '{}'", slug)));
            }
            if !yes && !json_mode && !confirm_prompt(&format!("Remove '{}'?", slug))? {
                return Ok(ExitCode::Ok);
            }
            for proj in db.list_projections_for_skill(slug.as_str())? {
                if let Some(t) = registry.resolve_by_id(&proj.target_id) {
                    let target_dir = resolve_target_skill_dir(&db, &proj, &t)?;
                    let _ = remove_materialized_path(&target_dir);
                }
            }
            if vault {
                let vault_dir = layout.skill_dir(slug.as_str());
                backup_directory(
                    &vault_dir,
                    &layout.backups_dir(),
                    slug.as_str(),
                    config.sync.max_backups,
                )?;
                remove_materialized_path(&vault_dir)?;
                db.delete_skill(slug.as_str())?;
            }
            db.log_activity("remove", Some(slug.as_str()), None, "removed via CLI")?;
            if json_mode {
                emit_json(
                    ExitCode::Ok,
                    "remove",
                    serde_json::json!({ "slug": slug.as_str(), "vault_deleted": vault }),
                    vec![],
                    vec![],
                );
            } else {
                println!("Removed '{}'.", sanitize_terminal_text(slug.as_str()));
            }
            ExitCode::Ok
        }
    };

    let _ = db.optimize();
    Ok(code)
}

fn handle_profile(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    args: ProfileArgs,
    json_mode: bool,
) -> Result<ExitCode> {
    match args.subcommand {
        ProfileSub::List => {
            let profiles = db.list_profiles()?;
            if json_mode {
                emit_json(ExitCode::Ok, "profile", &profiles, vec![], vec![]);
            } else {
                for p in profiles {
                    println!(
                        "{:<20} ({} skills) {}",
                        sanitize_terminal_text(&p.name),
                        p.skill_slugs.len(),
                        sanitize_terminal_text(&p.description)
                    );
                }
            }
        }
        ProfileSub::Create {
            name,
            description,
            skills,
        } => {
            let rec = db.upsert_profile(&new_uuid_v7(), &name, &description, &skills)?;
            if json_mode {
                emit_json(ExitCode::Ok, "profile", &rec, vec![], vec![]);
            } else {
                println!("Saved profile '{}'.", sanitize_terminal_text(&rec.name));
            }
        }
        ProfileSub::Apply {
            name,
            project,
            targets,
            dry_run,
        } => {
            let profile = db
                .get_profile_by_name(&name)?
                .ok_or_else(|| SkillError::NotFound(format!("profile '{}'", name)))?;
            let (scope, project_id) = match project {
                Some(p) => ("project", Some(ensure_project(db, &p)?.id)),
                None => ("global", None),
            };
            let target_set: BTreeSet<String> = if targets.is_empty() {
                registry
                    .resolve_all()
                    .into_iter()
                    .filter(|t| t.detected)
                    .map(|t| t.def.id)
                    .collect()
            } else {
                targets.into_iter().collect()
            };
            let desired: BTreeSet<String> = profile.skill_slugs.iter().cloned().collect();
            let existing = db.list_projections(Some(scope), project_id.as_deref())?;
            let mut enabled_list = Vec::new();
            let mut disabled_list = Vec::new();

            for proj in &existing {
                if target_set.contains(&proj.target_id)
                    && proj.enabled
                    && !desired.contains(&proj.skill_slug)
                {
                    disabled_list.push(format!("{}:{}", proj.skill_slug, proj.target_id));
                    if !dry_run {
                        let mut p = proj.clone();
                        p.enabled = false;
                        db.upsert_projection(&p)?;
                        sync_single_projection(db, layout, config, registry, &mut p)?;
                    }
                }
            }
            for slug in &desired {
                for tid in &target_set {
                    let cur = existing
                        .iter()
                        .find(|p| p.skill_slug == *slug && p.target_id == *tid);
                    if !cur.is_some_and(|p| p.enabled) {
                        enabled_list.push(format!("{}:{}", slug, tid));
                        if !dry_run {
                            let mut p = cur.cloned().unwrap_or_else(|| ProjectionRecord {
                                id: new_uuid_v7(),
                                skill_slug: slug.clone(),
                                target_id: tid.clone(),
                                scope: scope.into(),
                                project_id: project_id.clone(),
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
                            sync_single_projection(db, layout, config, registry, &mut p)?;
                        }
                    }
                }
            }
            if json_mode {
                emit_json(
                    ExitCode::Ok,
                    "profile",
                    serde_json::json!({
                        "dry_run": dry_run,
                        "enable": enabled_list,
                        "disable": disabled_list,
                    }),
                    vec![],
                    vec![],
                );
            } else {
                println!(
                    "Profile '{}' {}: +{} / -{}",
                    sanitize_terminal_text(&profile.name),
                    if dry_run { "dry-run" } else { "applied" },
                    enabled_list.len(),
                    disabled_list.len()
                );
            }
        }
        ProfileSub::Delete { name } => {
            let profile = db
                .get_profile_by_name(&name)?
                .ok_or_else(|| SkillError::NotFound(format!("profile '{}'", name)))?;
            db.delete_profile(&profile.id)?;
            if json_mode {
                emit_json(ExitCode::Ok, "profile", serde_json::json!({ "deleted": name }), vec![], vec![]);
            } else {
                println!("Deleted profile '{}'.", sanitize_terminal_text(&name));
            }
        }
    }
    Ok(ExitCode::Ok)
}

fn handle_lock(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    args: LockArgs,
    json_mode: bool,
) -> Result<ExitCode> {
    match args.subcommand {
        LockSub::Export { project, out } => {
            let (scope, project_id, default_out) = match project {
                Some(p) => {
                    let rec = ensure_project(db, &p)?;
                    ("project", Some(rec.id), p.join("skilldeck.lock.json"))
                }
                None => ("global", None, PathBuf::from("skilldeck.lock.json")),
            };
            let projs = db.list_projections(Some(scope), project_id.as_deref())?;
            let mut grouped: BTreeMap<String, Vec<ProjectionRecord>> = BTreeMap::new();
            for p in projs {
                if p.enabled && !p.git_exclude {
                    grouped.entry(p.skill_slug.clone()).or_default().push(p);
                }
            }
            let mut lf = SkillLockfile::default();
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
            let target_path = out.unwrap_or(default_out);
            lf.write(&target_path)?;
            if json_mode {
                emit_json(ExitCode::Ok, "lock", &lf, vec![], vec![]);
            } else {
                println!(
                    "Exported {} skill(s) to {}",
                    lf.skills.len(),
                    target_path.display()
                );
            }
        }
        LockSub::Install { project, dry_run } => {
            let proj_dir = project.unwrap_or_else(|| PathBuf::from("."));
            let rec = ensure_project(db, &proj_dir)?;
            let lf_path = proj_dir.join("skilldeck.lock.json");
            let lf = SkillLockfile::load(&lf_path)?;
            let mut planned = Vec::new();
            let mut missing = Vec::new();
            for (slug, entry) in lf.skills {
                if db.get_skill(&slug)?.is_none() {
                    missing.push(slug);
                    continue;
                }
                for tid in entry.targets {
                    planned.push(format!("{} -> {}", slug, tid));
                    if !dry_run {
                        let mut p = db
                            .find_projection(&slug, &tid, "project", Some(&rec.id))?
                            .unwrap_or_else(|| ProjectionRecord {
                                id: new_uuid_v7(),
                                skill_slug: slug.clone(),
                                target_id: tid.clone(),
                                scope: "project".into(),
                                project_id: Some(rec.id.clone()),
                                enabled: true,
                                sync_mode: entry.sync_mode.clone(),
                                git_exclude: false,
                                last_synced_hash: None,
                                live_hash: None,
                                drift_state: "pending".into(),
                                last_synced_at: None,
                            });
                        p.enabled = true;
                        p.sync_mode = entry.sync_mode.clone();
                        db.upsert_projection(&p)?;
                        sync_single_projection(db, layout, config, registry, &mut p)?;
                    }
                }
            }
            if !dry_run {
                refresh_project_git_exclude(db, registry, &rec.id)?;
            }
            if json_mode {
                emit_json(
                    ExitCode::Ok,
                    "lock",
                    serde_json::json!({ "dry_run": dry_run, "planned": planned, "missing": missing }),
                    vec![],
                    vec![],
                );
            } else {
                println!(
                    "Lockfile {}: {} projection(s), {} missing from vault",
                    if dry_run { "dry-run" } else { "installed" },
                    planned.len(),
                    missing.len()
                );
            }
        }
    }
    Ok(ExitCode::Ok)
}

fn handle_project(db: &VaultDb, args: ProjectArgs, json_mode: bool) -> Result<ExitCode> {
    match args.subcommand {
        ProjectSub::List => {
            let list = db.list_projects()?;
            if json_mode {
                emit_json(ExitCode::Ok, "project", &list, vec![], vec![]);
            } else {
                for p in list {
                    println!(
                        "{:<20} {}",
                        sanitize_terminal_text(&p.name),
                        sanitize_terminal_text(&p.display_path)
                    );
                }
            }
        }
        ProjectSub::Add { path, name } => {
            let mut rec = ensure_project(db, &path)?;
            if let Some(n) = name {
                rec.name = n;
            }
            if json_mode {
                emit_json(ExitCode::Ok, "project", &rec, vec![], vec![]);
            } else {
                println!(
                    "Registered project '{}' ({})",
                    sanitize_terminal_text(&rec.name),
                    sanitize_terminal_text(&rec.display_path)
                );
            }
        }
        ProjectSub::Remove { path } => {
            let canon = std::fs::canonicalize(&path).unwrap_or(path);
            let norm = normalize_path_key(&canon);
            let rec = db
                .get_project_by_norm_path(&norm)?
                .ok_or_else(|| SkillError::NotFound(format!("project '{}'", norm)))?;
            db.delete_project(&rec.id)?;
            if json_mode {
                emit_json(ExitCode::Ok, "project", serde_json::json!({ "deleted": rec.id }), vec![], vec![]);
            } else {
                println!("Unregistered '{}'.", sanitize_terminal_text(&rec.name));
            }
        }
    }
    Ok(ExitCode::Ok)
}

fn ensure_project(db: &VaultDb, path: &Path) -> Result<ProjectRecord> {
    if !path.is_dir() {
        return Err(SkillError::NotFound(format!(
            "project directory '{}' not found",
            path.display()
        )));
    }
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let norm_path = normalize_path_key(&canon);
    if let Some(existing) = db.get_project_by_norm_path(&norm_path)? {
        return Ok(existing);
    }
    let rec = ProjectRecord {
        id: new_uuid_v7(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".into()),
        display_path: path.to_string_lossy().to_string(),
        norm_path,
        git_common_dir: resolve_git_common_dir(path).map(|p| p.to_string_lossy().to_string()),
        active_profile_id: None,
        created_at: now_rfc3339(),
    };
    db.insert_project(&rec)?;
    Ok(rec)
}

fn confirm_prompt(question: &str) -> Result<bool> {
    print!("{} [y/N]: ", question);
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim().to_ascii_lowercase();
    Ok(trimmed == "y" || trimmed == "yes")
}
