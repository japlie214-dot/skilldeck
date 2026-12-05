use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{Result, SkillError};
use crate::paths::{expand_tilde, normalize_path_key};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaptersFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub targets: Vec<TargetOverride>,
}

fn default_version() -> u32 {
    1
}

/// Partial override or custom target entry in `~/.skilldeck/adapters.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetOverride {
    pub id: String,
    pub label: Option<String>,
    pub harnesses: Option<Vec<String>>,
    pub env_root: Option<String>,
    pub global_dir: Option<String>,
    pub fallback_global_dirs: Option<Vec<String>>,
    pub project_dir: Option<String>,
    pub ignored_subdirs: Option<Vec<String>>,
    pub also_reads_targets: Option<Vec<String>>,
    pub detect_paths: Option<Vec<String>>,
    pub supports_hot_reload: Option<bool>,
    pub strict_folder_name: Option<bool>,
    pub codex_config_env: Option<String>,
    pub codex_config_path: Option<String>,
    pub index_char_budget: Option<usize>,
    pub secondary: Option<bool>,
}

/// Canonical Target definition after merging built-ins and `~/.skilldeck/adapters.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetDef {
    pub id: String,
    pub label: String,
    pub harnesses: Vec<String>,
    pub env_root: Option<String>,
    pub global_dir: String,
    pub fallback_global_dirs: Vec<String>,
    pub project_dir: String,
    pub ignored_subdirs: Vec<String>,
    pub also_reads_targets: Vec<String>,
    pub detect_paths: Vec<String>,
    pub supports_hot_reload: bool,
    pub strict_folder_name: bool,
    pub codex_config_env: Option<String>,
    pub codex_config_path: Option<String>,
    pub index_char_budget: Option<usize>,
    #[serde(default)]
    pub secondary: bool,
    #[serde(skip)]
    pub user_overrode_global_dir: bool,
}

/// Concrete resolved paths on the current machine for a Target.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedTarget {
    pub def: TargetDef,
    pub resolved_global_dir: PathBuf,
    pub resolved_global_norm: String,
    pub resolved_codex_config_path: Option<PathBuf>,
    pub detected: bool,
    pub detection_source: String,
}

impl ResolvedTarget {
    pub fn project_skills_dir(&self, project_root: &Path) -> PathBuf {
        let mut out = project_root.to_path_buf();
        for seg in self
            .def
            .project_dir
            .split(['/', '\\'])
            .filter(|s| !s.is_empty())
        {
            out.push(seg);
        }
        out
    }

    pub fn is_ignored_subdir(&self, name: &str) -> bool {
        self.def.ignored_subdirs.iter().any(|ign| {
            #[cfg(windows)]
            {
                ign.eq_ignore_ascii_case(name)
            }
            #[cfg(not(windows))]
            {
                ign == name
            }
        })
    }
}

/// Registry of all known filesystem targets.
#[derive(Debug, Clone)]
pub struct AdaptersRegistry {
    pub targets: Vec<TargetDef>,
}

impl AdaptersRegistry {
    /// Built-in targets per Part 1 §6 + secondary popular local harnesses.
    pub fn builtin_defaults() -> Vec<TargetDef> {
        vec![
            TargetDef {
                id: "claude".into(),
                label: "Claude Code / Desktop".into(),
                harnesses: vec!["claude-code".into(), "claude-desktop-code".into()],
                env_root: Some("CLAUDE_CONFIG_DIR".into()),
                global_dir: "~/.claude/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".claude/skills".into(),
                ignored_subdirs: vec!["synced".into()],
                also_reads_targets: vec![],
                detect_paths: vec!["~/.claude".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: false,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "universal_agents".into(),
                label: "Universal (.agents/skills)".into(),
                harnesses: vec!["codex".into(), "cursor".into(), "gemini-cli".into(), "amp".into()],
                env_root: None,
                global_dir: "~/.agents/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".agents/skills".into(),
                ignored_subdirs: vec![".system".into()],
                also_reads_targets: vec![],
                detect_paths: vec!["~/.codex".into(), "~/.agents".into(), "~/.gemini".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: Some("CODEX_HOME".into()),
                codex_config_path: Some("~/.codex/config.toml".into()),
                index_char_budget: Some(8000),
                secondary: false,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "antigravity".into(),
                label: "Antigravity".into(),
                harnesses: vec!["antigravity-cli".into(), "antigravity-ide".into()],
                env_root: None,
                global_dir: "~/.gemini/config/skills".into(),
                fallback_global_dirs: vec![
                    "~/.gemini/antigravity-cli/skills".into(),
                    "~/.gemini/antigravity/skills".into(),
                    "~/.gemini/antigravity/global_skills".into(),
                ],
                project_dir: ".agents/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec![],
                detect_paths: vec![
                    "~/.gemini/antigravity".into(),
                    "~/.gemini/antigravity-cli".into(),
                    "~/.gemini/config".into(),
                ],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: false,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "cursor".into(),
                label: "Cursor".into(),
                harnesses: vec!["cursor".into()],
                env_root: None,
                global_dir: "~/.cursor/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".cursor/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec!["universal_agents".into(), "claude".into()],
                detect_paths: vec!["~/.cursor".into()],
                supports_hot_reload: false,
                strict_folder_name: true,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: false,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "gemini_cli".into(),
                label: "Gemini CLI".into(),
                harnesses: vec!["gemini-cli".into()],
                env_root: None,
                global_dir: "~/.gemini/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".gemini/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec!["universal_agents".into()],
                detect_paths: vec!["~/.gemini".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: false,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "windsurf".into(),
                label: "Windsurf".into(),
                harnesses: vec!["windsurf".into()],
                env_root: None,
                global_dir: "~/.codeium/windsurf/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".windsurf/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec![],
                detect_paths: vec!["~/.codeium/windsurf".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: true,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "copilot".into(),
                label: "GitHub Copilot".into(),
                harnesses: vec!["github-copilot".into()],
                env_root: None,
                global_dir: "~/.copilot/skills".into(),
                fallback_global_dirs: vec![],
                project_dir: ".github/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec!["claude".into()],
                detect_paths: vec!["~/.copilot".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: true,
                user_overrode_global_dir: false,
            },
            TargetDef {
                id: "opencode".into(),
                label: "OpenCode".into(),
                harnesses: vec!["opencode".into()],
                env_root: None,
                global_dir: "~/.config/opencode/skills".into(),
                fallback_global_dirs: vec!["~/.opencode/skills".into()],
                project_dir: ".opencode/skills".into(),
                ignored_subdirs: vec![],
                also_reads_targets: vec!["universal_agents".into()],
                detect_paths: vec!["~/.config/opencode".into(), "~/.opencode".into()],
                supports_hot_reload: false,
                strict_folder_name: false,
                codex_config_env: None,
                codex_config_path: None,
                index_char_budget: None,
                secondary: true,
                user_overrode_global_dir: false,
            },
        ]
    }

    pub fn load(adapters_toml_path: &Path) -> Result<Self> {
        let mut merged: BTreeMap<String, TargetDef> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        for def in Self::builtin_defaults() {
            order.push(def.id.clone());
            merged.insert(def.id.clone(), def);
        }

        if adapters_toml_path.exists() {
            let raw = std::fs::read_to_string(adapters_toml_path)?;
            let parsed: AdaptersFile = toml::from_str(&raw)
                .map_err(|e| SkillError::Config(format!("invalid adapters.toml: {}", e)))?;

            for ov in parsed.targets {
                if let Some(existing) = merged.get_mut(&ov.id) {
                    apply_override(existing, ov);
                } else {
                    let global_dir = ov.global_dir.clone().ok_or_else(|| {
                        SkillError::Config(format!(
                            "custom target '{}' in adapters.toml requires global_dir",
                            ov.id
                        ))
                    })?;
                    let project_dir = ov.project_dir.clone().ok_or_else(|| {
                        SkillError::Config(format!(
                            "custom target '{}' in adapters.toml requires project_dir",
                            ov.id
                        ))
                    })?;
                    let id = ov.id.clone();
                    let def = TargetDef {
                        id: id.clone(),
                        label: ov.label.unwrap_or_else(|| id.clone()),
                        harnesses: ov.harnesses.unwrap_or_else(|| vec![id.clone()]),
                        env_root: ov.env_root,
                        global_dir,
                        fallback_global_dirs: ov.fallback_global_dirs.unwrap_or_default(),
                        project_dir,
                        ignored_subdirs: ov.ignored_subdirs.unwrap_or_default(),
                        also_reads_targets: ov.also_reads_targets.unwrap_or_default(),
                        detect_paths: ov.detect_paths.unwrap_or_default(),
                        supports_hot_reload: ov.supports_hot_reload.unwrap_or(false),
                        strict_folder_name: ov.strict_folder_name.unwrap_or(false),
                        codex_config_env: ov.codex_config_env,
                        codex_config_path: ov.codex_config_path,
                        index_char_budget: ov.index_char_budget,
                        secondary: ov.secondary.unwrap_or(false),
                        user_overrode_global_dir: true,
                    };
                    order.push(id.clone());
                    merged.insert(id, def);
                }
            }
        }

        let targets = order.into_iter().filter_map(|id| merged.remove(&id)).collect();
        Ok(Self { targets })
    }

    /// Resolves every target against environment variables and existing filesystem paths.
    pub fn resolve_all(&self) -> Vec<ResolvedTarget> {
        self.targets.iter().map(resolve_target).collect()
    }

    pub fn resolve_by_id(&self, id: &str) -> Option<ResolvedTarget> {
        self.targets.iter().find(|t| t.id == id).map(resolve_target)
    }
}

fn apply_override(target: &mut TargetDef, ov: TargetOverride) {
    if let Some(v) = ov.label {
        target.label = v;
    }
    if let Some(v) = ov.harnesses {
        target.harnesses = v;
    }
    if let Some(v) = ov.env_root {
        target.env_root = Some(v);
    }
    if let Some(v) = ov.global_dir {
        target.global_dir = v;
        target.user_overrode_global_dir = true;
    }
    if let Some(v) = ov.fallback_global_dirs {
        target.fallback_global_dirs = v;
    }
    if let Some(v) = ov.project_dir {
        target.project_dir = v;
    }
    if let Some(v) = ov.ignored_subdirs {
        target.ignored_subdirs = v;
    }
    if let Some(v) = ov.also_reads_targets {
        target.also_reads_targets = v;
    }
    if let Some(v) = ov.detect_paths {
        target.detect_paths = v;
    }
    if let Some(v) = ov.supports_hot_reload {
        target.supports_hot_reload = v;
    }
    if let Some(v) = ov.strict_folder_name {
        target.strict_folder_name = v;
    }
    if let Some(v) = ov.codex_config_env {
        target.codex_config_env = Some(v);
    }
    if let Some(v) = ov.codex_config_path {
        target.codex_config_path = Some(v);
    }
    if let Some(v) = ov.index_char_budget {
        target.index_char_budget = Some(v);
    }
    if let Some(v) = ov.secondary {
        target.secondary = v;
    }
}

fn resolve_target(def: &TargetDef) -> ResolvedTarget {
    let resolved_codex_config_path = resolve_codex_config_path(def);

    // 1. User override in adapters.toml takes highest precedence
    if def.user_overrode_global_dir {
        let primary = expand_tilde(&def.global_dir);
        let detected = primary.exists()
            || def.detect_paths.iter().any(|p| expand_tilde(p).exists());
        let norm = normalize_path_key(&primary);
        return ResolvedTarget {
            def: def.clone(),
            resolved_global_dir: primary,
            resolved_global_norm: norm,
            resolved_codex_config_path,
            detected,
            detection_source: "adapters.toml".into(),
        };
    }

    // 2. Environment root override (e.g. CLAUDE_CONFIG_DIR)
    if let Some(env_name) = &def.env_root
        && let Ok(env_val) = std::env::var(env_name)
    {
        let p = PathBuf::from(env_val.trim());
        if !env_val.trim().is_empty() && p.is_absolute() {
            let skills_dir = p.join("skills");
            let detected = skills_dir.exists() || p.exists();
            let norm = normalize_path_key(&skills_dir);
            return ResolvedTarget {
                def: def.clone(),
                resolved_global_dir: skills_dir,
                resolved_global_norm: norm,
                resolved_codex_config_path,
                detected,
                detection_source: format!("env:{}", env_name),
            };
        }
    }

    // 2. Primary global_dir / detect_paths
    let primary = expand_tilde(&def.global_dir);
    let primary_detected = primary.exists()
        || def
            .detect_paths
            .iter()
            .any(|p| expand_tilde(p).exists());

    if primary.exists() || def.fallback_global_dirs.is_empty() {
        let norm = normalize_path_key(&primary);
        return ResolvedTarget {
            def: def.clone(),
            resolved_global_dir: primary,
            resolved_global_norm: norm,
            resolved_codex_config_path,
            detected: primary_detected,
            detection_source: if primary_detected {
                "primary".into()
            } else {
                "default".into()
            },
        };
    }

    // 3. Fallback global dirs (e.g. legacy Antigravity paths)
    for fb in &def.fallback_global_dirs {
        let fb_path = expand_tilde(fb);
        if fb_path.exists() {
            let norm = normalize_path_key(&fb_path);
            return ResolvedTarget {
                def: def.clone(),
                resolved_global_dir: fb_path,
                resolved_global_norm: norm,
                resolved_codex_config_path,
                detected: true,
                detection_source: format!("fallback:{}", fb),
            };
        }
    }

    let norm = normalize_path_key(&primary);
    ResolvedTarget {
        def: def.clone(),
        resolved_global_dir: primary,
        resolved_global_norm: norm,
        resolved_codex_config_path,
        detected: primary_detected,
        detection_source: if primary_detected {
            "detect_path".into()
        } else {
            "default".into()
        },
    }
}

fn resolve_codex_config_path(def: &TargetDef) -> Option<PathBuf> {
    if let Some(env_name) = &def.codex_config_env
        && let Ok(val) = std::env::var(env_name)
    {
        let p = PathBuf::from(val.trim());
        if !val.trim().is_empty() && p.is_absolute() {
            return Some(p.join("config.toml"));
        }
    }
    def.codex_config_path.as_deref().map(expand_tilde)
}
