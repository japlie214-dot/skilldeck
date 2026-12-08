use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;

use skilldeck_core::{MarketplaceRecord, Result, SkillError, VaultDb, now_rfc3339, user_home_dir};

use crate::ingest::classify_repo;
use crate::llm_review::resolve_cli_binary;

const CLI_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestratorMode {
    FullNativeCli,
    ObserveOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessCapability {
    pub harness_id: String,
    pub label: String,
    pub mode: OrchestratorMode,
    pub cli_installed: bool,
    pub binary_path: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketplacesOverview {
    pub marketplaces: Vec<MarketplaceRecord>,
    pub harnesses: Vec<HarnessCapability>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompatibleHarnessOption {
    pub harness_id: String,
    pub label: String,
    pub cli_installed: bool,
    pub compatible: bool,
    pub reason: String,
    pub preview_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeCliCommandSpec {
    pub harness_id: String,
    pub action: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub display_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliExecutionResult {
    pub harness_id: String,
    pub action: String,
    pub command_line: String,
    pub exit_code: i32,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketplaceOpResponse {
    pub results: Vec<CliExecutionResult>,
    pub overview: MarketplacesOverview,
}

fn find_cli_in_path(names: &[&str], extras: &[PathBuf]) -> Option<PathBuf> {
    for p in extras {
        if p.is_file() {
            return Some(p.clone());
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn resolve_marketplace_cli(harness_id: &str) -> Option<PathBuf> {
    match harness_id {
        "claude-code" => resolve_cli_binary("cc"),
        "codex" => resolve_cli_binary("codex"),
        "antigravity-cli" => resolve_cli_binary("agy"),
        "github-copilot" => {
            let mut extras = Vec::new();
            if let Some(appdata) = std::env::var_os("APPDATA") {
                extras.push(PathBuf::from(appdata).join("npm/copilot.cmd"));
            }
            find_cli_in_path(
                if cfg!(windows) {
                    &["copilot.exe", "copilot.cmd", "copilot"]
                } else {
                    &["copilot"]
                },
                &extras,
            )
        }
        _ => None,
    }
}

pub fn list_harness_capabilities() -> Vec<HarnessCapability> {
    let defs = [
        (
            "claude-code",
            "Claude Code",
            OrchestratorMode::FullNativeCli,
            "Wraps `claude plugin marketplace` and `claude plugin install/update/uninstall`",
        ),
        (
            "codex",
            "Codex CLI",
            OrchestratorMode::FullNativeCli,
            "Wraps `codex plugin marketplace` and `codex plugin add/remove`",
        ),
        (
            "antigravity-cli",
            "Antigravity CLI",
            OrchestratorMode::FullNativeCli,
            "Wraps `agy plugin install/uninstall/enable/disable/validate`",
        ),
        (
            "github-copilot",
            "GitHub Copilot CLI",
            OrchestratorMode::FullNativeCli,
            "Wraps `copilot plugin install/update/uninstall`",
        ),
        (
            "opencode",
            "OpenCode",
            OrchestratorMode::ObserveOnly,
            "Config-driven npm plugins (`opencode.json`); observe-only",
        ),
        (
            "cursor",
            "Cursor",
            OrchestratorMode::ObserveOnly,
            "No non-interactive install/update CLI; observe-only",
        ),
        (
            "claude-desktop-code",
            "Claude Desktop",
            OrchestratorMode::ObserveOnly,
            "Desktop-managed extensions; observe-only",
        ),
        (
            "windsurf",
            "Windsurf",
            OrchestratorMode::ObserveOnly,
            "Observe-only standalone skills",
        ),
        (
            "amp",
            "Amp",
            OrchestratorMode::ObserveOnly,
            "Observe-only standalone skills",
        ),
    ];

    defs.into_iter()
        .map(|(id, label, mode, note)| {
            let bin = if mode == OrchestratorMode::FullNativeCli {
                resolve_marketplace_cli(id)
            } else {
                None
            };
            HarnessCapability {
                harness_id: id.into(),
                label: label.into(),
                mode,
                cli_installed: bin.is_some(),
                binary_path: bin.map(|p| p.to_string_lossy().to_string()),
                note: note.into(),
            }
        })
        .collect()
}

pub fn ensure_native_cli_supported(harness_id: &str) -> Result<()> {
    match harness_id {
        "claude-code" | "codex" | "antigravity-cli" | "github-copilot" => Ok(()),
        "opencode" | "cursor" | "claude-desktop" | "claude-desktop-code" | "windsurf" | "amp" => {
            Err(SkillError::BlockedByPolicy(format!(
                "harness '{}' is observe-only in v0.6.0 (no non-interactive marketplace CLI)",
                harness_id
            )))
        }
        other => Err(SkillError::InvalidArgs(format!(
            "unknown harness '{}'",
            other
        ))),
    }
}

fn validate_cli_token(label: &str, value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(SkillError::InvalidArgs(format!(
            "{} cannot be empty",
            label
        )));
    }
    if trimmed.chars().any(|c| c.is_control() || c == '\0') {
        return Err(SkillError::InvalidArgs(format!(
            "{} contains illegal control characters",
            label
        )));
    }
    if trimmed.starts_with('-') {
        return Err(SkillError::InvalidArgs(format!(
            "{} cannot start with '-' (option injection guard)",
            label
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_scope(scope: Option<&str>) -> Result<String> {
    let s = scope.unwrap_or("user").trim().to_ascii_lowercase();
    match s.as_str() {
        "user" | "project" | "local" => Ok(s),
        other => Err(SkillError::InvalidArgs(format!(
            "invalid plugin scope '{}'; expected user, project, or local",
            other
        ))),
    }
}

/// Validates Quarantine security verdict before invoking native CLI install (§7.2):
/// - `REJECT`: always blocked
/// - `CAUTION`: requires `confirm_caution == true`
/// - `APPROVE`: allowed
pub fn enforce_quarantine_verdict_gate(verdict: &str, confirm_caution: bool) -> Result<()> {
    match verdict.trim().to_ascii_uppercase().as_str() {
        "APPROVE" => Ok(()),
        "CAUTION" if confirm_caution => Ok(()),
        "CAUTION" => Err(SkillError::BlockedByPolicy(
            "Security verdict is CAUTION — explicit user confirmation is required before native install"
                .into(),
        )),
        "REJECT" => Err(SkillError::BlockedByPolicy(
            "Blocked: Quarantine security verdict is REJECT. Review findings or delete instead."
                .into(),
        )),
        other => Err(SkillError::BlockedByPolicy(format!(
            "Cannot install unverified or unknown verdict '{}'",
            other
        ))),
    }
}

pub fn format_display_command(program: &Path, args: &[String]) -> String {
    let exe_name = program
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| program.to_string_lossy().to_string());
    if args.is_empty() {
        exe_name
    } else {
        format!("{} {}", exe_name, args.join(" "))
    }
}

fn is_repo_or_url_target(target: &str) -> bool {
    target.contains("://")
        || (target.starts_with("git@") && target.contains(':'))
        || Path::new(target).is_dir()
        || (target.split('/').count() == 2 && !target.contains('@'))
}

/// Resolves `<plugin>@<marketplace>` (or `<plugin>`) from `.claude-plugin/marketplace.json` / `plugin.json`.
pub fn resolve_default_marketplace_plugin(src_dir: &Path) -> Option<String> {
    let inv = classify_repo(src_dir, false);
    let plugin = inv.marketplace_plugins.first()?.clone();
    if let Some(mp) = inv.marketplace_name
        && !mp.is_empty()
    {
        Some(format!("{}@{}", plugin, mp))
    } else {
        Some(plugin)
    }
}

/// Builds the exact §7.1 native CLI install command(s) for a harness without `shell=True`.
pub fn build_install_commands(
    harness_id: &str,
    program: PathBuf,
    source_or_plugin: &str,
    marketplace: Option<&str>,
    scope: Option<&str>,
) -> Result<Vec<NativeCliCommandSpec>> {
    ensure_native_cli_supported(harness_id)?;
    let target = validate_cli_token("plugin or source", source_or_plugin)?;
    let scope_val = validate_scope(scope)?;
    let mp_opt = match marketplace.map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => Some(validate_cli_token("marketplace", m)?),
        None => None,
    };

    let mut specs = Vec::new();
    let is_repo_target = is_repo_or_url_target(&target);
    match harness_id {
        "claude-code" => {
            if let Some(mp) = &mp_opt {
                if !is_repo_target {
                    let install_args = vec![
                        "plugin".into(),
                        "install".into(),
                        target,
                        "--marketplace".into(),
                        mp.clone(),
                        "--scope".into(),
                        scope_val,
                        "--json".into(),
                    ];
                    specs.push(NativeCliCommandSpec {
                        harness_id: harness_id.into(),
                        action: "install".into(),
                        display_command: format_display_command(&program, &install_args),
                        program,
                        args: install_args,
                    });
                    return Ok(specs);
                }
                if !mp.contains('@') {
                    // Single-step `claude plugin install <plugin> --marketplace <url>` adds catalog & installs plugin
                    let install_args = vec![
                        "plugin".into(),
                        "install".into(),
                        mp.clone(),
                        "--marketplace".into(),
                        target,
                        "--scope".into(),
                        scope_val,
                        "--json".into(),
                    ];
                    specs.push(NativeCliCommandSpec {
                        harness_id: harness_id.into(),
                        action: "install".into(),
                        display_command: format_display_command(&program, &install_args),
                        program,
                        args: install_args,
                    });
                    return Ok(specs);
                }
                // `plugin@marketplace` + URL/dir source: add marketplace catalog, then install `<plugin>@<marketplace>`
                let add_args = vec![
                    "plugin".into(),
                    "marketplace".into(),
                    "add".into(),
                    target,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "marketplace_add".into(),
                    display_command: format_display_command(&program, &add_args),
                    program: program.clone(),
                    args: add_args,
                });
                let install_args = vec![
                    "plugin".into(),
                    "install".into(),
                    mp.clone(),
                    "--scope".into(),
                    scope_val,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "install".into(),
                    display_command: format_display_command(&program, &install_args),
                    program,
                    args: install_args,
                });
                return Ok(specs);
            }
            if is_repo_target {
                let add_args = vec![
                    "plugin".into(),
                    "marketplace".into(),
                    "add".into(),
                    target,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "marketplace_add".into(),
                    display_command: format_display_command(&program, &add_args),
                    program,
                    args: add_args,
                });
            } else {
                let install_args = vec![
                    "plugin".into(),
                    "install".into(),
                    target,
                    "--scope".into(),
                    scope_val,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "install".into(),
                    display_command: format_display_command(&program, &install_args),
                    program,
                    args: install_args,
                });
            }
        }
        "codex" => {
            if is_repo_target {
                let add_mp_args = vec![
                    "plugin".into(),
                    "marketplace".into(),
                    "add".into(),
                    target,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "marketplace_add".into(),
                    display_command: format_display_command(&program, &add_mp_args),
                    program: program.clone(),
                    args: add_mp_args,
                });
                if let Some(mp) = mp_opt {
                    let add_plugin_args = vec!["plugin".into(), "add".into(), mp, "--json".into()];
                    specs.push(NativeCliCommandSpec {
                        harness_id: harness_id.into(),
                        action: "install".into(),
                        display_command: format_display_command(&program, &add_plugin_args),
                        program,
                        args: add_plugin_args,
                    });
                }
            } else {
                let mut args = vec!["plugin".into(), "add".into(), target];
                if let Some(mp) = mp_opt {
                    args.push("--marketplace".into());
                    args.push(mp);
                }
                args.push("--json".into());
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "install".into(),
                    display_command: format_display_command(&program, &args),
                    program,
                    args,
                });
            }
        }
        "antigravity-cli" => {
            let args = vec!["plugin".into(), "install".into(), target];
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "install".into(),
                display_command: format_display_command(&program, &args),
                program,
                args,
            });
        }
        "github-copilot" => {
            let args = vec!["plugin".into(), "install".into(), target];
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "install".into(),
                display_command: format_display_command(&program, &args),
                program,
                args,
            });
        }
        _ => unreachable!(),
    }
    Ok(specs)
}

/// Builds native CLI update / marketplace refresh commands for a harness.
pub fn build_update_commands(
    harness_id: &str,
    program: PathBuf,
    plugin_selector: Option<&str>,
    marketplace_name: Option<&str>,
    scope: Option<&str>,
) -> Result<Vec<NativeCliCommandSpec>> {
    ensure_native_cli_supported(harness_id)?;
    let scope_val = validate_scope(scope)?;
    let mut specs = Vec::new();

    match harness_id {
        "claude-code" => {
            let mut mp_args = vec!["plugin".into(), "marketplace".into(), "update".into()];
            if let Some(mp) = marketplace_name.map(str::trim).filter(|s| !s.is_empty()) {
                mp_args.push(validate_cli_token("marketplace", mp)?);
            }
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "marketplace_update".into(),
                display_command: format_display_command(&program, &mp_args),
                program: program.clone(),
                args: mp_args,
            });
            if let Some(plugin) = plugin_selector.map(str::trim).filter(|s| !s.is_empty()) {
                let p = validate_cli_token("plugin", plugin)?;
                let up_args = vec![
                    "plugin".into(),
                    "update".into(),
                    p,
                    "--scope".into(),
                    scope_val,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "update".into(),
                    display_command: format_display_command(&program, &up_args),
                    program,
                    args: up_args,
                });
            }
        }
        "codex" => {
            // Verified against `codex plugin marketplace upgrade --help` / `codex plugin add --help`:
            // refresh the catalog, then reinstall the plugin from it (Codex has no `plugin update`).
            let mut mp_args = vec![
                "plugin".into(),
                "marketplace".into(),
                "upgrade".into(),
                "--json".into(),
            ];
            if let Some(mp) = marketplace_name.map(str::trim).filter(|s| !s.is_empty()) {
                mp_args.push(validate_cli_token("marketplace", mp)?);
            }
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "marketplace_update".into(),
                display_command: format_display_command(&program, &mp_args),
                program: program.clone(),
                args: mp_args,
            });
            if let Some(plugin) = plugin_selector.map(str::trim).filter(|s| !s.is_empty()) {
                let up_args = vec![
                    "plugin".into(),
                    "add".into(),
                    validate_cli_token("plugin", plugin)?,
                    "--json".into(),
                ];
                specs.push(NativeCliCommandSpec {
                    harness_id: harness_id.into(),
                    action: "update".into(),
                    display_command: format_display_command(&program, &up_args),
                    program,
                    args: up_args,
                });
            }
        }
        "antigravity-cli" => {
            let target = plugin_selector
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    SkillError::InvalidArgs(
                        "antigravity-cli update requires plugin name/source".into(),
                    )
                })?;
            let args = vec![
                "plugin".into(),
                "install".into(),
                validate_cli_token("plugin", target)?,
            ];
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "update".into(),
                display_command: format_display_command(&program, &args),
                program,
                args,
            });
        }
        "github-copilot" => {
            let mut args = vec!["plugin".into(), "update".into()];
            if let Some(p) = plugin_selector.map(str::trim).filter(|s| !s.is_empty()) {
                args.push(validate_cli_token("plugin", p)?);
            }
            specs.push(NativeCliCommandSpec {
                harness_id: harness_id.into(),
                action: "update".into(),
                display_command: format_display_command(&program, &args),
                program,
                args,
            });
        }
        _ => unreachable!(),
    }
    Ok(specs)
}

/// Agents whose CLI can register a new marketplace, verified against each CLI's `--help`.
/// Others get a plain reason instead of a guessed command.
pub fn marketplace_add_support(harness_id: &str) -> std::result::Result<(), &'static str> {
    match harness_id {
        "claude-code" | "codex" => Ok(()),
        "antigravity-cli" => Err(
            "Antigravity has no command to add a marketplace; it uses its built-in official and partners catalogs.",
        ),
        _ => Err("Skilldeck hasn't verified this agent's marketplace command yet."),
    }
}

/// `claude plugin marketplace add` / `codex plugin marketplace add`, source after `--`.
pub fn build_marketplace_add_command(
    harness_id: &str,
    program: PathBuf,
    source: &str,
) -> Result<NativeCliCommandSpec> {
    marketplace_add_support(harness_id).map_err(|why| SkillError::InvalidArgs(why.into()))?;
    let src = validate_cli_token("marketplace source", source)?;
    let args: Vec<String> = vec![
        "plugin".into(),
        "marketplace".into(),
        "add".into(),
        "--json".into(),
        "--".into(),
        src,
    ];
    Ok(NativeCliCommandSpec {
        harness_id: harness_id.into(),
        action: "marketplace_add".into(),
        display_command: format_display_command(&program, &args),
        program,
        args,
    })
}

/// Builds the exact §7.2 native CLI uninstall command for a harness.
pub fn build_uninstall_command(
    harness_id: &str,
    program: PathBuf,
    plugin_selector: &str,
    scope: Option<&str>,
) -> Result<NativeCliCommandSpec> {
    ensure_native_cli_supported(harness_id)?;
    let target = validate_cli_token("plugin", plugin_selector)?;
    let scope_val = validate_scope(scope)?;

    let args = match harness_id {
        "claude-code" => vec![
            "plugin".into(),
            "uninstall".into(),
            target,
            "--scope".into(),
            scope_val,
            "--json".into(),
        ],
        "codex" => vec!["plugin".into(), "remove".into(), target, "--json".into()],
        "antigravity-cli" => vec!["plugin".into(), "uninstall".into(), target],
        "github-copilot" => vec!["plugin".into(), "uninstall".into(), target],
        _ => unreachable!(),
    };

    Ok(NativeCliCommandSpec {
        harness_id: harness_id.into(),
        action: "uninstall".into(),
        display_command: format_display_command(&program, &args),
        program,
        args,
    })
}

/// Inspects Quarantine `src/` (or legacy `staged/`) manifests and returns compatible harnesses + preview commands.
pub fn detect_compatible_harnesses(
    staged_dir: &Path,
    source_or_slug: &str,
) -> Vec<CompatibleHarnessOption> {
    let inv = classify_repo(staged_dir, false);
    let default_plugin = resolve_default_marketplace_plugin(staged_dir);

    let has_claude_plugin = staged_dir.join(".claude-plugin/plugin.json").is_file();
    let has_claude_marketplace = staged_dir.join(".claude-plugin/marketplace.json").is_file();
    let has_codex = staged_dir.join(".codex-plugin/plugin.json").is_file()
        || staged_dir.join(".codex-plugin/marketplace.json").is_file();
    let has_root_plugin = staged_dir.join("plugin.json").is_file();
    let has_antigravity = staged_dir.join(".antigravity-plugin/plugin.json").is_file()
        || staged_dir.join(".gemini-plugin/plugin.json").is_file();
    let has_copilot = staged_dir.join(".github/plugin/plugin.json").is_file();
    let has_any_plugin = has_claude_plugin
        || has_claude_marketplace
        || has_codex
        || has_root_plugin
        || has_antigravity
        || has_copilot;
    let has_skills = !inv.skills_found.is_empty();

    let caps = list_harness_capabilities();
    let mut out = Vec::new();
    for cap in caps {
        if cap.mode != OrchestratorMode::FullNativeCli {
            continue;
        }
        let (compatible, reason) = match cap.harness_id.as_str() {
            "claude-code" => (
                has_claude_plugin || has_claude_marketplace || has_skills,
                if has_claude_marketplace {
                    ".claude-plugin/marketplace.json catalog detected"
                } else if has_claude_plugin {
                    ".claude-plugin/plugin.json detected"
                } else {
                    "skill directory compatible"
                },
            ),
            "codex" => (
                has_codex || has_claude_marketplace || has_skills,
                if has_codex {
                    ".codex-plugin manifest detected"
                } else if has_claude_marketplace {
                    ".claude-plugin/marketplace.json compatible with Codex CLI"
                } else {
                    "universal skill layout"
                },
            ),
            "antigravity-cli" => (
                has_root_plugin
                    || has_antigravity
                    || has_claude_plugin
                    || (!has_any_plugin && has_skills),
                if has_root_plugin || has_antigravity {
                    "plugin.json / .antigravity-plugin manifest detected"
                } else if has_claude_plugin {
                    "Claude plugin.json bundle importable via agy plugin install"
                } else if !has_any_plugin && has_skills {
                    "skill bundle directory"
                } else {
                    "no plugin.json / .antigravity-plugin manifest"
                },
            ),
            "github-copilot" => (
                has_copilot || has_claude_plugin || has_skills,
                if has_copilot {
                    ".github/plugin manifest detected"
                } else {
                    "Claude/skill compatible"
                },
            ),
            _ => (false, ""),
        };

        let preview_prog = cap
            .binary_path
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(cap.harness_id.as_str()));
        let preview_mp = if matches!(cap.harness_id.as_str(), "claude-code" | "codex") {
            default_plugin.as_deref()
        } else {
            None
        };
        let preview = build_install_commands(
            &cap.harness_id,
            preview_prog,
            source_or_slug,
            preview_mp,
            None,
        )
        .ok()
        .and_then(|v| {
            let cmds: Vec<String> = v.into_iter().map(|s| s.display_command).collect();
            (!cmds.is_empty()).then(|| cmds.join(" && "))
        })
        .unwrap_or_default();

        out.push(CompatibleHarnessOption {
            harness_id: cap.harness_id,
            label: cap.label,
            cli_installed: cap.cli_installed,
            compatible,
            reason: reason.into(),
            preview_command: preview,
        });
    }
    out
}

#[derive(Deserialize)]
struct ClaudeKnownMarketplaceEntry {
    source: Option<serde_json::Value>,
    #[serde(rename = "installLocation")]
    install_location: Option<String>,
    #[serde(rename = "lastUpdated")]
    last_updated: Option<String>,
}

/// Refreshes marketplace catalog metadata from a Claude config root (if present) into SQLite.
pub fn sync_claude_marketplaces_from_dir(db: &VaultDb, cc_dir: &Path) -> Result<()> {
    let known_path = cc_dir.join("plugins/known_marketplaces.json");
    if known_path.is_file()
        && let Ok(raw) = std::fs::read_to_string(&known_path)
        && let Ok(map) = serde_json::from_str::<BTreeMap<String, ClaudeKnownMarketplaceEntry>>(&raw)
    {
        let mut records = Vec::new();
        for (name, entry) in map {
            let source_url = entry
                .source
                .as_ref()
                .and_then(|s| {
                    s.get("url")
                        .or_else(|| s.get("repo"))
                        .or_else(|| s.get("path"))
                        .and_then(|v| v.as_str())
                })
                .or(entry.install_location.as_deref())
                .unwrap_or("")
                .to_string();
            records.push(MarketplaceRecord {
                id: format!("claude-code:{}", name),
                harness_id: "claude-code".into(),
                name,
                source_url,
                auto_update: false,
                last_synced_at: entry.last_updated.unwrap_or_else(now_rfc3339),
            });
        }
        db.replace_marketplaces_for_harness("claude-code", &records)?;
    }
    Ok(())
}

/// Refreshes marketplace catalog metadata from disk (`~/.claude/plugins/known_marketplaces.json`, etc.)
/// into SQLite `marketplaces` without making network calls.
pub fn sync_marketplaces_from_disk(db: &VaultDb) -> Result<MarketplacesOverview> {
    if let Some(h) = user_home_dir() {
        let cc_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| h.join(".claude"));
        sync_claude_marketplaces_from_dir(db, &cc_dir)?;
    }

    Ok(MarketplacesOverview {
        marketplaces: db.list_marketplaces()?,
        harnesses: list_harness_capabilities(),
    })
}

pub async fn execute_cli_spec(spec: &NativeCliCommandSpec) -> Result<CliExecutionResult> {
    execute_cli_spec_env(spec, &[]).await
}

/// Same as `execute_cli_spec`, with extra environment variables (e.g. uv's tool folder).
pub async fn execute_cli_spec_env(
    spec: &NativeCliCommandSpec,
    env: &[(String, String)],
) -> Result<CliExecutionResult> {
    let start = Instant::now();
    let mut cmd = Command::new(&spec.program);
    cmd.envs(env.iter().map(|(k, v)| (k, v)));
    cmd.args(&spec.args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let out = tokio::time::timeout(Duration::from_secs(CLI_TIMEOUT_SECS), cmd.output())
        .await
        .map_err(|_| {
            SkillError::NetworkOrGit(format!(
                "{} timed out after {}s",
                spec.display_command, CLI_TIMEOUT_SECS
            ))
        })?
        .map_err(|e| {
            SkillError::NetworkOrGit(format!("failed to spawn {}: {}", spec.display_command, e))
        })?;

    Ok(CliExecutionResult {
        harness_id: spec.harness_id.clone(),
        action: spec.action.clone(),
        command_line: spec.display_command.clone(),
        exit_code: out.status.code().unwrap_or(-1),
        success: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// Runs every spec even when one fails; a command that can't start or times out becomes a failed
/// result line, so callers always see what ran for each agent.
pub async fn run_cli_specs_all(specs: &[NativeCliCommandSpec]) -> Vec<CliExecutionResult> {
    let mut results = Vec::with_capacity(specs.len());
    for spec in specs {
        results.push(match execute_cli_spec(spec).await {
            Ok(r) => r,
            Err(e) => CliExecutionResult {
                harness_id: spec.harness_id.clone(),
                action: spec.action.clone(),
                command_line: spec.display_command.clone(),
                exit_code: -1,
                success: false,
                stdout: String::new(),
                stderr: e.to_string(),
                duration_ms: 0,
            },
        });
    }
    results
}

pub async fn run_cli_specs(specs: &[NativeCliCommandSpec]) -> Result<Vec<CliExecutionResult>> {
    let mut results = Vec::with_capacity(specs.len());
    for spec in specs {
        let res = execute_cli_spec(spec).await?;
        let ok = res.success;
        results.push(res);
        if !ok {
            break;
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {

    #[tokio::test]
    async fn run_all_keeps_going_when_a_command_cannot_start() {
        let missing = |h: &str| NativeCliCommandSpec {
            harness_id: h.into(),
            action: "marketplace_add".into(),
            display_command: "missing".into(),
            program: PathBuf::from("skilldeck-test-binary-that-does-not-exist"),
            args: vec![],
        };
        let res = run_cli_specs_all(&[missing("claude-code"), missing("codex")]).await;
        assert_eq!(res.len(), 2, "the second agent still gets its line");
        assert!(
            res.iter()
                .all(|r| !r.success && r.exit_code == -1 && !r.stderr.is_empty())
        );
        assert_eq!(res[1].harness_id, "codex");
    }

    #[test]
    fn marketplace_add_only_for_verified_agents_and_source_after_double_dash() {
        let spec =
            build_marketplace_add_command("codex", PathBuf::from("codex"), "owner/repo").unwrap();
        assert_eq!(
            spec.args,
            vec!["plugin", "marketplace", "add", "--json", "--", "owner/repo"]
        );
        let spec = build_marketplace_add_command(
            "claude-code",
            PathBuf::from("claude"),
            "https://github.com/o/r.git",
        )
        .unwrap();
        assert_eq!(spec.args.last().unwrap(), "https://github.com/o/r.git");
        // Negatives: unverified agents get a reason, never a guessed command; option injection refused.
        for h in ["antigravity-cli", "gemini-cli", "github-copilot"] {
            assert!(
                build_marketplace_add_command(h, PathBuf::from("x"), "o/r").is_err(),
                "{h}"
            );
        }
        assert!(build_marketplace_add_command("codex", PathBuf::from("codex"), "--evil").is_err());
    }

    #[test]
    fn codex_update_refreshes_the_named_catalog_then_reinstalls_the_plugin() {
        let specs = build_update_commands(
            "codex",
            PathBuf::from("codex"),
            Some("pony@pony"),
            Some("pony"),
            None,
        )
        .unwrap();
        let args: Vec<_> = specs.iter().map(|s| s.args.join(" ")).collect();
        assert_eq!(
            args,
            vec![
                "plugin marketplace upgrade --json pony",
                "plugin add pony@pony --json"
            ]
        );
    }

    use super::*;
    use tempfile::tempdir;

    #[test]
    fn command_builders_emit_exact_flags_and_reject_observe_only_and_injection() {
        let cc = build_install_commands(
            "claude-code",
            PathBuf::from("claude"),
            "watch",
            Some("claude-video"),
            Some("user"),
        )
        .unwrap();
        assert_eq!(cc.len(), 1);
        assert_eq!(
            cc[0].args,
            vec![
                "plugin",
                "install",
                "watch",
                "--marketplace",
                "claude-video",
                "--scope",
                "user",
                "--json"
            ]
        );

        let codex_url = build_install_commands(
            "codex",
            PathBuf::from("codex"),
            "https://github.com/mattpocock/skills",
            Some("mattpocock-skills@mattpocock"),
            None,
        )
        .unwrap();
        assert_eq!(codex_url.len(), 2);
        assert_eq!(
            codex_url[0].args,
            vec![
                "plugin",
                "marketplace",
                "add",
                "https://github.com/mattpocock/skills",
                "--json"
            ]
        );
        assert_eq!(
            codex_url[1].args,
            vec!["plugin", "add", "mattpocock-skills@mattpocock", "--json"]
        );

        let agy = build_install_commands(
            "antigravity-cli",
            PathBuf::from("agy"),
            "https://github.com/org/plugin",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            agy[0].args,
            vec!["plugin", "install", "https://github.com/org/plugin"]
        );

        // Gemini CLI support was removed (Antigravity covers it): no command is built for it.
        assert!(
            build_install_commands(
                "gemini-cli",
                PathBuf::from("gemini"),
                "https://github.com/org/ext",
                None,
                None
            )
            .is_err()
        );

        let copilot = build_install_commands(
            "github-copilot",
            PathBuf::from("copilot"),
            "review-pr",
            None,
            None,
        )
        .unwrap();
        assert_eq!(copilot[0].args, vec!["plugin", "install", "review-pr"]);

        // Pluto negative checks
        for obs in [
            "opencode",
            "cursor",
            "claude-desktop-code",
            "windsurf",
            "amp",
        ] {
            let err = build_uninstall_command(obs, PathBuf::from(obs), "demo", None).unwrap_err();
            assert!(matches!(err, SkillError::BlockedByPolicy(_)));
        }

        let bad_flag = build_uninstall_command(
            "claude-code",
            PathBuf::from("claude"),
            "--malicious-flag",
            None,
        )
        .unwrap_err();
        assert!(matches!(bad_flag, SkillError::InvalidArgs(_)));

        let bad_scope = build_uninstall_command(
            "claude-code",
            PathBuf::from("claude"),
            "demo",
            Some("global-root"),
        )
        .unwrap_err();
        assert!(matches!(bad_scope, SkillError::InvalidArgs(_)));
    }

    #[test]
    fn quarantine_verdict_gate_blocks_reject_and_unconfirmed_caution() {
        assert!(enforce_quarantine_verdict_gate("APPROVE", false).is_ok());
        assert!(enforce_quarantine_verdict_gate("CAUTION", true).is_ok());
        assert!(matches!(
            enforce_quarantine_verdict_gate("CAUTION", false),
            Err(SkillError::BlockedByPolicy(_))
        ));
        assert!(matches!(
            enforce_quarantine_verdict_gate("REJECT", true),
            Err(SkillError::BlockedByPolicy(_))
        ));
    }

    #[test]
    fn compatible_harness_detection_reads_plugin_manifests() {
        let tmp = tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".claude-plugin")).unwrap();
        std::fs::write(
            tmp.path().join(".claude-plugin/plugin.json"),
            r#"{"name":"plug"}"#,
        )
        .unwrap();
        std::fs::write(tmp.path().join("gemini-extension.json"), "{}").unwrap();

        let opts = detect_compatible_harnesses(tmp.path(), "https://github.com/acme/plug");
        assert!(
            opts.iter()
                .any(|o| o.harness_id == "claude-code" && o.compatible)
        );
        assert!(
            !opts.iter().any(|o| o.harness_id == "gemini-cli"),
            "Gemini CLI is no longer offered"
        );
        assert!(
            opts.iter()
                .any(|o| o.harness_id == "antigravity-cli" && o.compatible)
        );

        // Marketplace-only bundle without plugin.json (like agent-browser) must be compatible with claude-code & codex, not agy
        let tmp_mp = tempdir().unwrap();
        std::fs::create_dir_all(tmp_mp.path().join(".claude-plugin")).unwrap();
        std::fs::write(
            tmp_mp.path().join(".claude-plugin/marketplace.json"),
            r#"{"name":"agent-browser","plugins":[{"name":"agent-browser","source":"./"}]}"#,
        )
        .unwrap();
        let opts_mp = detect_compatible_harnesses(
            tmp_mp.path(),
            "https://github.com/vercel-labs/agent-browser",
        );
        assert!(opts_mp.iter().any(|o| o.harness_id == "claude-code"
            && o.compatible
            && o.preview_command.contains("agent-browser@agent-browser")));
        assert!(opts_mp.iter().any(|o| o.harness_id == "codex"
            && o.compatible
            && o.preview_command.contains("agent-browser@agent-browser")));
        assert!(
            opts_mp
                .iter()
                .any(|o| o.harness_id == "antigravity-cli" && !o.compatible)
        );
    }

    #[test]
    fn syncs_known_marketplaces_json_fixture_into_sqlite() {
        let tmp = tempdir().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let cc_dir = tmp.path().join(".claude");
        std::fs::create_dir_all(cc_dir.join("plugins")).unwrap();
        std::fs::write(
            cc_dir.join("plugins/known_marketplaces.json"),
            r#"{
              "heydamir": {
                "source": { "source": "git", "url": "https://github.com/heydamir/unslop.git" },
                "installLocation": "C:\\Users\\demo\\.claude\\plugins\\marketplaces\\heydamir",
                "lastUpdated": "2026-11-27T07:31:14.590Z"
              }
            }"#,
        )
        .unwrap();

        sync_claude_marketplaces_from_dir(&db, &cc_dir).unwrap();
        let mps = db.list_marketplaces().unwrap();
        assert_eq!(mps.len(), 1);
        assert_eq!(mps[0].harness_id, "claude-code");
        assert_eq!(mps[0].name, "heydamir");
        assert_eq!(mps[0].source_url, "https://github.com/heydamir/unslop.git");
    }
}
