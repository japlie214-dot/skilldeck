use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use skilldeck_core::{
    AdaptersRegistry, ExitCode, GlobalConfig, LlmConfig, ProjectRecord, Result, SkillError,
    VaultDb, VaultLayout, new_uuid_v7, normalize_path_key, now_rfc3339,
};
use skilldeck_lint::{RuleEngine, Severity, sanitize_terminal_text, scan_skill_dir};
use skilldeck_sync::{
    IngestOutcome, IngestRequest, build_tools_overview, check_tool_versions,
    ingest_into_quarantine, ingest_markdown_into_quarantine, purge_expired_quarantine,
    reject_quarantine_item, run_stage1_scan, run_stage2_llm_review, scan_independent_skills,
    scan_plugin_skills, update_tools,
};

#[derive(Parser)]
#[command(
    name = "skilldeck",
    version,
    about = "Read-only local AI agent skill & plugin observability and multi-engine security workbench"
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
    /// Inspect discovered independent skills and plugin bundles across detected harnesses (read-only)
    Inventory {
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Discover skills bundled inside local runtime plugins (read-only)
    Plugins {
        #[arg(long)]
        runtime: Option<String>,
        #[arg(long)]
        enabled_only: bool,
    },
    /// Inspect a skill directory with static preflight rules and exit non-zero at --fail-on threshold
    Lint {
        path: PathBuf,
        #[arg(long)]
        fail_on: Option<String>,
    },
    /// Run smart-routed Stage 1 SARIF + optional Stage 2 LLM triage on a skill or plugin directory
    Scan {
        path: PathBuf,
        #[arg(long)]
        mode: Option<String>,
        #[arg(long)]
        harness: Option<String>,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        #[arg(long)]
        fail_on: Option<String>,
    },
    /// Manage isolated security scanner binaries inside ~/.skilldeck/tools/
    Tools(ToolsArgs),
    /// Sanitized Quarantine Sandbox (Git repos & standalone Markdown files, 30-day TTL)
    Quarantine(QuarantineArgs),
    /// Register or inspect local project repositories for project-scope discovery
    Project(ProjectArgs),
}

#[derive(Args)]
struct ToolsArgs {
    #[command(subcommand)]
    subcommand: ToolsSub,
}

#[derive(Subcommand)]
enum ToolsSub {
    /// Inspect local scanner versions and 7-day check cache status
    Status,
    /// Check upstream GitHub Releases and PyPI for scanner updates
    Check,
    /// Install or update one or all security scanners (`uv`, `skillspector`, `trivy`, `opengrep`)
    Update {
        #[arg(long)]
        all: bool,
        tool: Option<String>,
    },
}

#[derive(Args)]
struct QuarantineArgs {
    #[command(subcommand)]
    subcommand: QuarantineSub,
}

#[derive(Subcommand)]
enum QuarantineSub {
    List,
    Ingest {
        source: String,
        #[arg(long = "ref")]
        ref_name: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        allow_multi: bool,
    },
    Markdown {
        file: PathBuf,
    },
    Delete {
        id: String,
    },
    Purge,
}

#[derive(Args)]
struct ProjectArgs {
    #[command(subcommand)]
    subcommand: ProjectSub,
}

#[derive(Subcommand)]
enum ProjectSub {
    List,
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    Remove {
        path: PathBuf,
    },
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
        Commands::Inventory { .. } => "inventory",
        Commands::Plugins { .. } => "plugins",
        Commands::Lint { .. } => "lint",
        Commands::Scan { .. } => "scan",
        Commands::Tools(_) => "tools",
        Commands::Quarantine(_) => "quarantine",
        Commands::Project(_) => "project",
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

    match cli.command {
        Commands::Inventory { project } => {
            let (scope, project_id) = match project {
                Some(p) => ("project", Some(ensure_project(&db, &p, None)?.id)),
                None => ("global", None),
            };
            let independent = scan_independent_skills(&db, &registry, scope, project_id.as_deref())?;
            let plugins = scan_plugin_skills(&db, &layout)?;
            if json_mode {
                emit_json(
                    ExitCode::Ok,
                    "inventory",
                    serde_json::json!({
                        "independent": independent,
                        "plugins": plugins,
                    }),
                    vec![],
                    vec![],
                );
            } else {
                println!(
                    "Discovered {} independent skill(s), {} plugin skill(s) across {} plugin bundle(s).",
                    independent.skills.len(),
                    plugins.skills.len(),
                    plugins.plugin_count
                );
                for s in &independent.skills {
                    println!(
                        "  [local]  {:<24} {:<16} {:<10} {}",
                        sanitize_terminal_text(&s.slug),
                        sanitize_terminal_text(&s.target_label),
                        s.risk_grade.as_str(),
                        sanitize_terminal_text(s.declared_version.as_deref().unwrap_or("-"))
                    );
                }
                for p in &plugins.skills {
                    println!(
                        "  [plugin] {:<24} {:<16} {:<10} {}",
                        sanitize_terminal_text(&p.skill_slug),
                        sanitize_terminal_text(&p.runtime),
                        p.risk_grade.as_str(),
                        sanitize_terminal_text(p.declared_version.as_deref().unwrap_or("-"))
                    );
                }
            }
            Ok(ExitCode::Ok)
        }
        Commands::Plugins {
            runtime,
            enabled_only,
        } => {
            let mut result = scan_plugin_skills(&db, &layout)?;
            if let Some(ref rt) = runtime {
                result.skills.retain(|s| s.runtime.eq_ignore_ascii_case(rt));
            }
            if enabled_only {
                result.skills.retain(|s| s.enabled);
            }
            if json_mode {
                emit_json(ExitCode::Ok, "plugins", &result, result.warnings.clone(), vec![]);
            } else {
                println!(
                    "Discovered {} plugin skill(s) across {} bundle(s).",
                    result.skills.len(),
                    result.plugin_count
                );
                for s in &result.skills {
                    println!(
                        "  [{:<14}] {:<24} plugin={} ver={} risk={}",
                        sanitize_terminal_text(&s.runtime),
                        sanitize_terminal_text(&s.skill_slug),
                        sanitize_terminal_text(&s.plugin_name),
                        sanitize_terminal_text(s.declared_version.as_deref().unwrap_or("-")),
                        s.risk_grade.as_str()
                    );
                }
            }
            Ok(ExitCode::Ok)
        }
        Commands::Lint { path, fail_on } => {
            if !path.is_dir() {
                return Err(SkillError::NotFound(format!(
                    "skill directory '{}' not found",
                    path.display()
                )));
            }
            let threshold = fail_on.as_deref().map(Severity::from_str_lossy);
            let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;
            let report = scan_skill_dir(&path, &engine, &[])?;
            let blocked = threshold.is_some_and(|t| report.risk_grade >= t);
            let code = if blocked {
                ExitCode::BlockedByPolicy
            } else {
                ExitCode::Ok
            };
            if json_mode {
                emit_json(code, "lint", &report, vec![], vec![]);
            } else {
                println!(
                    "risk={} unsuppressed={} path={}",
                    report.risk_grade.as_str(),
                    report.unsuppressed_count,
                    sanitize_terminal_text(&path.display().to_string())
                );
            }
            Ok(code)
        }
        Commands::Scan {
            path,
            mode,
            harness,
            provider,
            model,
            effort,
            fail_on,
        } => {
            if !path.exists() {
                return Err(SkillError::NotFound(format!(
                    "scan target '{}' not found",
                    path.display()
                )));
            }
            let target_ref = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "target".into());
            let db_arc = Arc::new(Mutex::new(db));
            let mut outcome =
                run_stage1_scan(&db_arc, &layout, "local", &target_ref, &path).await?;
            let eff_llm = LlmConfig {
                mode: mode.unwrap_or_else(|| config.llm.mode.clone()),
                cli_harness: harness.unwrap_or_else(|| config.llm.cli_harness.clone()),
                api_provider: provider.unwrap_or_else(|| config.llm.api_provider.clone()),
                model: model.or_else(|| config.llm.model.clone()),
                reasoning_effort: effort.unwrap_or_else(|| config.llm.reasoning_effort.clone()),
            };
            let llm_report =
                run_stage2_llm_review(&layout, &eff_llm, &outcome, &target_ref, &path).await?;
            if let Some(ref rep) = llm_report {
                let final_verdict = if outcome.run.verdict == "REJECT" || rep.verdict == "REJECT" {
                    "REJECT".to_string()
                } else {
                    rep.verdict.clone()
                };
                let details_json = serde_json::to_string(rep).unwrap_or_else(|_| "{}".into());
                let updated_summary = format!("{} · LLM: {}", outcome.run.summary, rep.summary);
                let updated_score = match final_verdict.as_str() {
                    "REJECT" => outcome.run.risk_score.max(75),
                    "CAUTION" => outcome.run.risk_score.max(35),
                    _ => outcome.run.risk_score,
                };
                if let Ok(guard) = db_arc.lock() {
                    let _ = guard.update_scan_run_llm(
                        &outcome.run.id,
                        &eff_llm.mode,
                        Some(&rep.provider_or_harness),
                        rep.model.as_deref(),
                        Some(&rep.effort),
                        &final_verdict,
                        updated_score,
                        &updated_summary,
                        &details_json,
                    );
                }
                outcome.run.llm_mode = eff_llm.mode.clone();
                outcome.run.llm_provider = Some(rep.provider_or_harness.clone());
                outcome.run.llm_model = rep.model.clone();
                outcome.run.llm_effort = Some(rep.effort.clone());
                outcome.run.verdict = final_verdict;
                outcome.run.risk_score = updated_score;
                outcome.run.summary = updated_summary;
                outcome.run.llm_details_json = details_json;
            }

            let threshold = fail_on.as_deref().map(Severity::from_str_lossy);
            let worst_sev = outcome
                .findings
                .iter()
                .map(|f| f.severity)
                .max()
                .unwrap_or(Severity::Clean);
            let blocked = outcome.run.verdict == "REJECT"
                || threshold.is_some_and(|t| worst_sev >= t);
            let code = if blocked {
                ExitCode::BlockedByPolicy
            } else {
                ExitCode::Ok
            };

            if json_mode {
                let top_warnings = outcome.warnings.clone();
                emit_json(
                    code,
                    "scan",
                    serde_json::json!({
                        "stage1": outcome,
                        "llm_report": llm_report,
                    }),
                    top_warnings,
                    vec![],
                );
            } else {
                println!(
                    "verdict={} score={}/100 shape={:?} findings={} path={}",
                    outcome.run.verdict,
                    outcome.run.risk_score,
                    outcome.target_shape,
                    outcome.findings.len(),
                    sanitize_terminal_text(&path.display().to_string())
                );
                for f in &outcome.findings {
                    println!(
                        "  [{} | {}] {} ({}:{}) {}",
                        f.severity.as_str(),
                        sanitize_terminal_text(&f.engine_display),
                        sanitize_terminal_text(&f.rule_id),
                        sanitize_terminal_text(&f.file_path),
                        f.start_line,
                        sanitize_terminal_text(&f.message)
                    );
                }
            }
            Ok(code)
        }
        Commands::Tools(args) => {
            let db_arc = Arc::new(Mutex::new(db));
            let overview = match args.subcommand {
                ToolsSub::Status => {
                    let guard = db_arc.lock().expect("db mutex poisoned");
                    build_tools_overview(&guard, &layout)?
                }
                ToolsSub::Check => check_tool_versions(&db_arc, &layout).await?,
                ToolsSub::Update { all, tool } => {
                    let target = if all {
                        "all".to_string()
                    } else {
                        tool.unwrap_or_else(|| "all".into())
                    };
                    update_tools(&db_arc, &layout, &target).await?
                }
            };
            if json_mode {
                emit_json(ExitCode::Ok, "tools", &overview, vec![], vec![]);
            } else {
                println!("Tools directory: {}", sanitize_terminal_text(&overview.tools_dir));
                for t in &overview.tools {
                    println!(
                        "  {:<14} {:<16} installed={:<12} latest={}",
                        sanitize_terminal_text(&t.record.tool_id),
                        sanitize_terminal_text(&t.record.status),
                        sanitize_terminal_text(t.record.installed_version.as_deref().unwrap_or("-")),
                        sanitize_terminal_text(t.record.latest_version.as_deref().unwrap_or("-"))
                    );
                }
            }
            Ok(ExitCode::Ok)
        }
        Commands::Quarantine(args) => {
            handle_quarantine(&db, &layout, &config, &registry, args, json_mode)
        }
        Commands::Project(args) => handle_project(&db, args, json_mode),
        Commands::Ui { .. } => unreachable!(),
    }
}

fn handle_quarantine(
    db: &VaultDb,
    layout: &VaultLayout,
    config: &GlobalConfig,
    registry: &AdaptersRegistry,
    args: QuarantineArgs,
    json_mode: bool,
) -> Result<ExitCode> {
    match args.subcommand {
        QuarantineSub::List => {
            let entries = db.list_quarantine_entries()?;
            if json_mode {
                emit_json(ExitCode::Ok, "quarantine", &entries, vec![], vec![]);
            } else {
                for e in &entries {
                    println!(
                        "{} [{:<10}] {} expires={}",
                        sanitize_terminal_text(&e.id),
                        sanitize_terminal_text(&e.input_kind),
                        sanitize_terminal_text(&e.source_label),
                        sanitize_terminal_text(&e.expires_at)
                    );
                }
            }
        }
        QuarantineSub::Ingest {
            source,
            ref_name,
            path,
            allow_multi,
        } => {
            let outcome = ingest_into_quarantine(
                db,
                layout,
                config,
                registry,
                &IngestRequest {
                    source,
                    source_type: None,
                    ref_name,
                    skill_path: path,
                    replaces_slug: None,
                    allow_multi,
                },
            )?;
            if json_mode {
                emit_json(ExitCode::Ok, "quarantine", &outcome, vec![], vec![]);
            } else {
                match outcome {
                    IngestOutcome::Staged { items } => {
                        for d in items {
                            println!(
                                "Staged '{}' ({}) risk={}",
                                sanitize_terminal_text(&d.item.proposed_slug),
                                sanitize_terminal_text(&d.item.id),
                                d.scan_report.risk_grade.as_str()
                            );
                        }
                    }
                    IngestOutcome::NeedsSelection { candidates, .. } => {
                        println!("Multiple skills found ({}); pass --path or --allow-multi", candidates.len());
                    }
                }
            }
        }
        QuarantineSub::Markdown { file } => {
            let content = std::fs::read_to_string(&file)?;
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "SKILL.md".into());
            let detail = ingest_markdown_into_quarantine(db, layout, config, registry, &name, &content)?;
            if json_mode {
                emit_json(ExitCode::Ok, "quarantine", &detail, vec![], vec![]);
            } else {
                println!(
                    "Staged markdown '{}' ({}) risk={}",
                    sanitize_terminal_text(&detail.item.proposed_slug),
                    sanitize_terminal_text(&detail.item.id),
                    detail.scan_report.risk_grade.as_str()
                );
            }
        }
        QuarantineSub::Delete { id } => {
            let deleted = reject_quarantine_item(db, layout, &id)?;
            if json_mode {
                emit_json(ExitCode::Ok, "quarantine", serde_json::json!({ "deleted": deleted }), vec![], vec![]);
            } else {
                println!("Deleted quarantine '{}': {}", sanitize_terminal_text(&id), deleted);
            }
        }
        QuarantineSub::Purge => {
            let purged = purge_expired_quarantine(db, layout)?;
            if json_mode {
                emit_json(ExitCode::Ok, "quarantine", serde_json::json!({ "purged": purged }), vec![], vec![]);
            } else {
                println!("Purged {} expired quarantine item(s).", purged);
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
            let rec = ensure_project(db, &path, name.as_deref())?;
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
                emit_json(
                    ExitCode::Ok,
                    "project",
                    serde_json::json!({ "deleted": rec.id }),
                    vec![],
                    vec![],
                );
            } else {
                println!("Unregistered '{}'.", sanitize_terminal_text(&rec.name));
            }
        }
    }
    Ok(ExitCode::Ok)
}

fn resolve_git_common_dir(project_root: &Path) -> Option<PathBuf> {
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

fn ensure_project(db: &VaultDb, path: &Path, explicit_name: Option<&str>) -> Result<ProjectRecord> {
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
        name: explicit_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "project".into())
            }),
        display_path: path.to_string_lossy().to_string(),
        norm_path,
        git_common_dir: resolve_git_common_dir(path).map(|p| p.to_string_lossy().to_string()),
        created_at: now_rfc3339(),
    };
    db.insert_project(&rec)?;
    Ok(rec)
}
