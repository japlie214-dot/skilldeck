use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use skilldeck_core::{
    PluginRecord, Result, SkillSlug, VaultDb, VaultLayout, normalize_path_key, now_rfc3339,
    parse_skill_md, user_home_dir,
};
use skilldeck_lint::{RuleEngine, SecurityFinding, Severity, scan_skill_dir};

use crate::hash::{collect_regular_files_sorted, compute_skill_hash};
use crate::inventory::file_modified_iso;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginComponentCounts {
    pub skills: usize,
    pub hooks: usize,
    pub mcp_servers: usize,
    pub agents: usize,
    pub scripts: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginBundleEntry {
    pub key: String,
    pub runtime: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub version: Option<String>,
    pub creator: String,
    pub marketplace: Option<String>,
    pub repository: Option<String>,
    pub license: Option<String>,
    pub compatibility: Option<String>,
    pub enabled: bool,
    pub root_path: String,
    pub content_hash: String,
    pub component_counts: PluginComponentCounts,
    pub assets: Vec<String>,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginSkillEntry {
    pub runtime: String, // "claude-desktop" | "claude-code" | "antigravity" | "codex" | "cursor"
    pub plugin_id: String,
    pub plugin_name: String,
    pub plugin_version: Option<String>,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub marketplace: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub compatibility: Option<String>,
    pub enabled: bool,
    pub skill_slug: String,
    pub display_name: String,
    pub description: String,
    pub description_chars: usize,
    pub body_tokens_est: usize,
    #[serde(default)]
    pub declared_version: Option<String>,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default)]
    pub plugin_root: String,
    pub skill_dir: String,
    pub skill_md_path: String,
    pub content_hash: String,
    pub risk_grade: Severity,
    pub findings_count: usize,
    pub findings: Vec<SecurityFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDiscoveryResult {
    pub skills: Vec<PluginSkillEntry>,
    #[serde(default)]
    pub bundles: Vec<PluginBundleEntry>,
    pub plugin_count: usize,
    pub enabled_skill_count: usize,
    pub total_description_chars: usize,
    pub scanned_sources: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PluginRoots {
    pub claude_desktop_dir: Option<PathBuf>,
    pub claude_code_dir: Option<PathBuf>,
    pub antigravity_plugin_dirs: Vec<PathBuf>,
    pub antigravity_builtin_dirs: Vec<PathBuf>,
    pub codex_plugin_dirs: Vec<PathBuf>,
    pub cursor_plugin_dirs: Vec<PathBuf>,
    pub gemini_extension_dirs: Vec<PathBuf>,
    pub copilot_plugin_dirs: Vec<PathBuf>,
}

impl PluginRoots {
    pub fn detect() -> Self {
        let home = user_home_dir();

        let claude_desktop_dir = {
            #[cfg(windows)]
            {
                std::env::var_os("APPDATA")
                    .filter(|v| !v.is_empty())
                    .map(|p| PathBuf::from(p).join("Claude"))
            }
            #[cfg(target_os = "macos")]
            {
                home.as_ref()
                    .map(|h| h.join("Library/Application Support/Claude"))
            }
            #[cfg(all(not(windows), not(target_os = "macos")))]
            {
                std::env::var_os("XDG_CONFIG_HOME")
                    .filter(|v| !v.is_empty())
                    .map(|p| PathBuf::from(p).join("Claude"))
                    .or_else(|| home.as_ref().map(|h| h.join(".config/Claude")))
            }
        };

        let claude_code_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.as_ref().map(|h| h.join(".claude")));

        let mut antigravity_plugin_dirs = Vec::new();
        let mut antigravity_builtin_dirs = Vec::new();
        let mut codex_plugin_dirs = Vec::new();
        let mut cursor_plugin_dirs = Vec::new();
        let mut gemini_extension_dirs = Vec::new();
        let mut copilot_plugin_dirs = Vec::new();
        if let Some(h) = &home {
            antigravity_plugin_dirs.push(h.join(".gemini/config/plugins"));
            antigravity_plugin_dirs.push(h.join(".gemini/antigravity/plugins"));
            antigravity_builtin_dirs.push(h.join(".gemini/antigravity-cli/builtin"));
            antigravity_builtin_dirs.push(h.join(".gemini/antigravity/builtin"));
            codex_plugin_dirs.push(h.join(".codex/plugins"));
            cursor_plugin_dirs.push(h.join(".cursor/plugins"));
            gemini_extension_dirs.push(h.join(".gemini/extensions"));
            copilot_plugin_dirs.push(h.join(".copilot/installed-plugins"));
            copilot_plugin_dirs.push(h.join(".copilot/plugins"));
        }

        Self {
            claude_desktop_dir,
            claude_code_dir,
            antigravity_plugin_dirs,
            antigravity_builtin_dirs,
            codex_plugin_dirs,
            cursor_plugin_dirs,
            gemini_extension_dirs,
            copilot_plugin_dirs,
        }
    }
}

/// Scans local runtime plugin directories read-only without mutating any plugin files.
pub fn scan_plugin_skills(db: &VaultDb, layout: &VaultLayout) -> Result<PluginDiscoveryResult> {
    let roots = PluginRoots::detect();
    scan_plugin_skills_with_roots(db, layout, &roots)
}

pub fn scan_plugin_skills_with_roots(
    db: &VaultDb,
    layout: &VaultLayout,
    roots: &PluginRoots,
) -> Result<PluginDiscoveryResult> {
    let engine = RuleEngine::load_with_user_dir(Some(&layout.rules_dir()))?;

    let mut skills = Vec::new();
    let mut bundles = Vec::new();
    let mut seen_keys: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut seen_plugins: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seen_bundles: BTreeSet<String> = BTreeSet::new();
    let mut scanned_sources = Vec::new();
    let mut warnings = Vec::new();

    // 1. Claude Desktop (%APPDATA%/Claude)
    if let Some(cd_root) = &roots.claude_desktop_dir
        && cd_root.is_dir()
    {
        scanned_sources.push(cd_root.to_string_lossy().to_string());
        scan_claude_desktop(
            cd_root,
            &engine,
            &mut skills,
            &mut bundles,
            &mut seen_keys,
            &mut seen_plugins,
            &mut seen_bundles,
            &mut warnings,
        );
    }

    // 2. Claude Code CLI (~/.claude/plugins)
    if let Some(cc_root) = &roots.claude_code_dir
        && cc_root.is_dir()
    {
        scanned_sources.push(cc_root.to_string_lossy().to_string());
        scan_claude_code(
            cc_root,
            &engine,
            &mut skills,
            &mut bundles,
            &mut seen_keys,
            &mut seen_plugins,
            &mut seen_bundles,
            &mut warnings,
        );
    }

    // 3. Antigravity plugins (~/.gemini/config/plugins, ~/.gemini/antigravity/plugins)
    for ag_dir in &roots.antigravity_plugin_dirs {
        if ag_dir.is_dir() {
            scanned_sources.push(ag_dir.to_string_lossy().to_string());
            scan_dir_plugins(
                "antigravity",
                ag_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_plugins,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    // 4. Antigravity built-in bundled skills (~/.gemini/antigravity-cli/builtin/skills)
    for builtin_dir in &roots.antigravity_builtin_dirs {
        if builtin_dir.is_dir() {
            scanned_sources.push(builtin_dir.to_string_lossy().to_string());
            seen_plugins.insert(("antigravity".into(), "antigravity-builtin".into()));
            collect_skills_from_plugin_root(
                "antigravity",
                "antigravity-builtin",
                "antigravity-builtin",
                None,
                true,
                builtin_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    // 5. Codex CLI plugins (~/.codex/plugins)
    for codex_dir in &roots.codex_plugin_dirs {
        if codex_dir.is_dir() {
            scanned_sources.push(codex_dir.to_string_lossy().to_string());
            scan_dir_plugins(
                "codex",
                codex_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_plugins,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    // 6. Cursor plugins (~/.cursor/plugins)
    for cursor_dir in &roots.cursor_plugin_dirs {
        if cursor_dir.is_dir() {
            scanned_sources.push(cursor_dir.to_string_lossy().to_string());
            scan_dir_plugins(
                "cursor",
                cursor_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_plugins,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    // 7. Gemini CLI extensions (~/.gemini/extensions)
    for gemini_dir in &roots.gemini_extension_dirs {
        if gemini_dir.is_dir() {
            scanned_sources.push(gemini_dir.to_string_lossy().to_string());
            scan_dir_plugins(
                "gemini-cli",
                gemini_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_plugins,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    // 8. GitHub Copilot CLI plugins (~/.copilot/installed-plugins, ~/.copilot/plugins)
    for copilot_dir in &roots.copilot_plugin_dirs {
        if copilot_dir.is_dir() {
            scanned_sources.push(copilot_dir.to_string_lossy().to_string());
            scan_copilot_plugins(
                copilot_dir,
                &engine,
                &mut skills,
                &mut bundles,
                &mut seen_keys,
                &mut seen_plugins,
                &mut seen_bundles,
                &mut warnings,
            );
        }
    }

    skills.sort_by(|a, b| {
        a.runtime
            .cmp(&b.runtime)
            .then_with(|| a.plugin_name.cmp(&b.plugin_name))
            .then_with(|| a.skill_slug.cmp(&b.skill_slug))
    });
    bundles.sort_by(|a, b| {
        a.runtime
            .cmp(&b.runtime)
            .then_with(|| a.plugin_name.cmp(&b.plugin_name))
    });

    let now = now_rfc3339();
    let db_plugins: Vec<PluginRecord> = bundles
        .iter()
        .map(|b| PluginRecord {
            id: b.key.clone(),
            name: b.plugin_name.clone(),
            version: b.version.clone(),
            creator: b.creator.clone(),
            marketplace: b.marketplace.clone(),
            harness_id: b.runtime.clone(),
            root_path: b.root_path.clone(),
            content_hash: b.content_hash.clone(),
            manifest_json: serde_json::json!({
                "repository": b.repository,
                "license": b.license,
                "compatibility": b.compatibility,
                "assets": b.assets,
            })
            .to_string(),
            component_counts_json: serde_json::to_string(&b.component_counts).unwrap_or_default(),
            discovered_at: now.clone(),
        })
        .collect();
    let _ = db.replace_plugins(&db_plugins);

    let enabled_skill_count = skills.iter().filter(|s| s.enabled).count();
    let total_description_chars = skills
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.skill_slug.len() + s.description_chars + 16)
        .sum();

    Ok(PluginDiscoveryResult {
        skills,
        bundles,
        plugin_count: seen_plugins.len(),
        enabled_skill_count,
        total_description_chars,
        scanned_sources,
        warnings,
    })
}

#[derive(Deserialize)]
struct DesktopPluginsFile {
    #[serde(default)]
    plugins: Vec<DesktopPluginEntry>,
}

#[derive(Deserialize)]
struct DesktopPluginEntry {
    id: String,
    name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(rename = "installPath")]
    install_path: String,
}

fn default_true() -> bool {
    true
}

#[allow(clippy::too_many_arguments)]
fn scan_claude_desktop(
    cd_root: &Path,
    engine: &RuleEngine,
    skills: &mut Vec<PluginSkillEntry>,
    bundles: &mut Vec<PluginBundleEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
    seen_bundles: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) {
    let mut covered_paths: BTreeSet<String> = BTreeSet::new();

    // Primary: plugin-list/*/*/plugins.json
    let plugin_list_dir = cd_root.join("plugin-list");
    if plugin_list_dir.is_dir() {
        for json_path in find_files_named(&plugin_list_dir, "plugins.json", 4) {
            let Ok(raw) = std::fs::read_to_string(&json_path) else {
                continue;
            };
            let parsed: DesktopPluginsFile = match serde_json::from_str(&raw) {
                Ok(p) => p,
                Err(e) => {
                    warnings.push(format!("failed to parse {}: {}", json_path.display(), e));
                    continue;
                }
            };
            for entry in parsed.plugins {
                let install_dir = PathBuf::from(&entry.install_path);
                if !install_dir.is_dir() {
                    continue;
                }
                covered_paths.insert(normalize_path_key(&install_dir));
                let meta = read_plugin_manifest_meta(&install_dir);
                seen_plugins.insert(("claude-desktop".into(), entry.id.clone()));
                collect_skills_from_plugin_root(
                    "claude-desktop",
                    &entry.id,
                    &entry.name,
                    meta.version,
                    entry.enabled,
                    &install_dir,
                    engine,
                    skills,
                    bundles,
                    seen_keys,
                    seen_bundles,
                    warnings,
                );
            }
        }
    }

    // Fallback: rpm/*/*/plugin_* not already listed in plugins.json
    let rpm_dir = cd_root.join("rpm");
    if rpm_dir.is_dir() {
        for plugin_dir in find_dirs_prefix(&rpm_dir, "plugin_", 4) {
            if covered_paths.contains(&normalize_path_key(&plugin_dir)) {
                continue;
            }
            let folder_name = plugin_dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "plugin".into());
            let meta = read_plugin_manifest_meta(&plugin_dir);
            let name = meta.name.unwrap_or_else(|| folder_name.clone());
            seen_plugins.insert(("claude-desktop".into(), folder_name.clone()));
            collect_skills_from_plugin_root(
                "claude-desktop",
                &folder_name,
                &name,
                meta.version,
                true,
                &plugin_dir,
                engine,
                skills,
                bundles,
                seen_keys,
                seen_bundles,
                warnings,
            );
        }
    }
}

#[derive(Deserialize)]
struct InstalledPluginsV2 {
    #[serde(default)]
    plugins: BTreeMap<String, Vec<InstalledPluginV2Entry>>,
}

#[derive(Deserialize)]
struct InstalledPluginV2Entry {
    #[serde(rename = "installPath")]
    install_path: String,
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeSettings {
    #[serde(rename = "enabledPlugins", default)]
    enabled_plugins: BTreeMap<String, bool>,
}

#[allow(clippy::too_many_arguments)]
fn scan_claude_code(
    cc_root: &Path,
    engine: &RuleEngine,
    skills: &mut Vec<PluginSkillEntry>,
    bundles: &mut Vec<PluginBundleEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
    seen_bundles: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) {
    let settings_path = cc_root.join("settings.json");
    let enabled_map: BTreeMap<String, bool> = std::fs::read_to_string(&settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<ClaudeSettings>(&s).ok())
        .map(|st| st.enabled_plugins)
        .unwrap_or_default();

    let installed_path = cc_root.join("plugins/installed_plugins.json");
    if !installed_path.is_file() {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(&installed_path) else {
        return;
    };
    let parsed: InstalledPluginsV2 = match serde_json::from_str(&raw) {
        Ok(p) => p,
        Err(e) => {
            warnings.push(format!(
                "failed to parse {}: {}",
                installed_path.display(),
                e
            ));
            return;
        }
    };

    for (plugin_id, entries) in parsed.plugins {
        let enabled = enabled_map.get(&plugin_id).copied().unwrap_or(true);
        let plugin_name = plugin_id
            .split('@')
            .next()
            .unwrap_or(&plugin_id)
            .to_string();
        seen_plugins.insert(("claude-code".into(), plugin_id.clone()));

        for entry in entries {
            let install_dir = PathBuf::from(&entry.install_path);
            if !install_dir.is_dir() {
                continue;
            }
            let meta = read_plugin_manifest_meta(&install_dir);
            let version = entry.version.or(meta.version);
            collect_skills_from_plugin_root(
                "claude-code",
                &plugin_id,
                &plugin_name,
                version,
                enabled,
                &install_dir,
                engine,
                skills,
                bundles,
                seen_keys,
                seen_bundles,
                warnings,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_dir_plugins(
    runtime: &str,
    plugins_dir: &Path,
    engine: &RuleEngine,
    skills: &mut Vec<PluginSkillEntry>,
    bundles: &mut Vec<PluginBundleEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
    seen_bundles: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) {
    let Ok(entries) = std::fs::read_dir(plugins_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().to_string();
        if folder.starts_with('.') {
            continue;
        }
        let meta = read_plugin_manifest_meta(&path);
        let name = meta.name.unwrap_or_else(|| folder.clone());
        seen_plugins.insert((runtime.to_string(), folder.clone()));
        collect_skills_from_plugin_root(
            runtime,
            &folder,
            &name,
            meta.version,
            true,
            &path,
            engine,
            skills,
            bundles,
            seen_keys,
            seen_bundles,
            warnings,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_copilot_plugins(
    plugins_dir: &Path,
    engine: &RuleEngine,
    skills: &mut Vec<PluginSkillEntry>,
    bundles: &mut Vec<PluginBundleEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
    seen_bundles: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) {
    let Ok(entries) = std::fs::read_dir(plugins_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().to_string();
        if folder.starts_with('.') {
            continue;
        }
        let has_direct_plugin = path.join("skills").is_dir()
            || path.join("SKILL.md").is_file()
            || path.join(".claude-plugin/plugin.json").is_file()
            || path.join(".github/plugin/plugin.json").is_file()
            || path.join("plugin.json").is_file();
        if has_direct_plugin {
            let meta = read_plugin_manifest_meta(&path);
            let name = meta.name.unwrap_or_else(|| folder.clone());
            seen_plugins.insert(("github-copilot".into(), folder.clone()));
            collect_skills_from_plugin_root(
                "github-copilot",
                &folder,
                &name,
                meta.version,
                true,
                &path,
                engine,
                skills,
                bundles,
                seen_keys,
                seen_bundles,
                warnings,
            );
        } else if let Ok(nested) = std::fs::read_dir(&path) {
            // Two-level `~/.copilot/installed-plugins/<marketplace>/<plugin>` layout
            for sub in nested.flatten() {
                let sub_path = sub.path();
                if !sub_path.is_dir() {
                    continue;
                }
                let sub_name = sub.file_name().to_string_lossy().to_string();
                if sub_name.starts_with('.') {
                    continue;
                }
                let meta = read_plugin_manifest_meta(&sub_path);
                let display = meta.name.unwrap_or_else(|| sub_name.clone());
                let plugin_id = format!("{}@{}", display, folder);
                seen_plugins.insert(("github-copilot".into(), plugin_id.clone()));
                collect_skills_from_plugin_root(
                    "github-copilot",
                    &plugin_id,
                    &display,
                    meta.version,
                    true,
                    &sub_path,
                    engine,
                    skills,
                    bundles,
                    seen_keys,
                    seen_bundles,
                    warnings,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_skills_from_plugin_root(
    runtime: &str,
    plugin_id: &str,
    plugin_name: &str,
    plugin_version: Option<String>,
    enabled: bool,
    install_dir: &Path,
    engine: &RuleEngine,
    skills: &mut Vec<PluginSkillEntry>,
    bundles: &mut Vec<PluginBundleEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_bundles: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) {
    let manifest_meta = read_plugin_manifest_meta(install_dir);
    let effective_version = plugin_version.or(manifest_meta.version);
    let marketplace = manifest_meta.marketplace.or_else(|| {
        plugin_id
            .split_once('@')
            .map(|(_, right)| right.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let plugin_creator = manifest_meta
        .author
        .clone()
        .unwrap_or_else(|| derive_plugin_creator(plugin_id));
    let (counts_partial, assets) = collect_plugin_components(install_dir);

    let mut candidate_dirs = Vec::new();
    let skills_sub = install_dir.join("skills");
    if skills_sub.is_dir()
        && let Ok(children) = std::fs::read_dir(&skills_sub)
    {
        for child in children.flatten() {
            let p = child.path();
            if let Ok(meta) = std::fs::symlink_metadata(&p)
                && !meta.file_type().is_symlink()
                && meta.is_dir()
                && p.join("SKILL.md").is_file()
            {
                candidate_dirs.push(p);
            }
        }
    }
    if install_dir.join("SKILL.md").is_file() {
        candidate_dirs.push(install_dir.to_path_buf());
    }

    let skill_count = candidate_dirs.len();
    let component_counts = PluginComponentCounts {
        skills: skill_count,
        ..counts_partial
    };

    let bundle_key = format!("{}:{}", runtime, plugin_id);
    let mut skill_hashes: Vec<(String, String)> = Vec::new();

    for skill_dir in candidate_dirs {
        let skill_md = skill_dir.join("SKILL.md");
        let dedup_key = (
            runtime.to_string(),
            plugin_id.to_string(),
            normalize_path_key(&skill_dir),
        );
        if !seen_keys.insert(dedup_key) {
            continue;
        }

        let raw_md = match std::fs::read_to_string(&skill_md) {
            Ok(s) => s,
            Err(e) => {
                warnings.push(format!("unreadable {}: {}", skill_md.display(), e));
                continue;
            }
        };
        let parsed = match parse_skill_md(&raw_md) {
            Ok(p) => p,
            Err(e) => {
                warnings.push(format!(
                    "invalid frontmatter in {}: {}",
                    skill_md.display(),
                    e
                ));
                continue;
            }
        };
        let folder_hint = skill_dir.file_name().and_then(|n| n.to_str());
        let (slug, _) = match SkillSlug::parse_lenient(&parsed.frontmatter.name, folder_hint) {
            Ok(s) => s,
            Err(e) => {
                warnings.push(format!("invalid slug in {}: {}", skill_dir.display(), e));
                continue;
            }
        };

        let content_hash = match compute_skill_hash(&skill_dir) {
            Ok(h) => h,
            Err(e) => {
                warnings.push(format!("hashing skipped {}: {}", skill_dir.display(), e));
                continue;
            }
        };

        let (risk_grade, findings_count, findings) = match scan_skill_dir(&skill_dir, engine, &[]) {
            Ok(rep) => (rep.risk_grade, rep.unsuppressed_count, rep.findings),
            Err(_) => (Severity::Clean, 0, Vec::new()),
        };

        let creator = parsed
            .frontmatter
            .creator_hint()
            .unwrap_or_else(|| plugin_creator.clone());
        let declared_version = parsed
            .frontmatter
            .version_hint()
            .or_else(|| effective_version.clone());

        skill_hashes.push((slug.to_string(), content_hash.clone()));

        skills.push(PluginSkillEntry {
            runtime: runtime.to_string(),
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            plugin_version: effective_version.clone(),
            creator,
            marketplace: marketplace.clone(),
            repository: manifest_meta.repository.clone(),
            license: manifest_meta.license.clone(),
            compatibility: manifest_meta.compatibility.clone(),
            enabled,
            skill_slug: slug.to_string(),
            display_name: parsed.frontmatter.name,
            description: parsed.frontmatter.description,
            description_chars: parsed.description_chars,
            body_tokens_est: parsed.body_tokens_est,
            declared_version,
            modified_at: file_modified_iso(&skill_md),
            plugin_root: install_dir.to_string_lossy().to_string(),
            skill_dir: skill_dir.to_string_lossy().to_string(),
            skill_md_path: skill_md.to_string_lossy().to_string(),
            content_hash,
            risk_grade,
            findings_count,
            findings,
        });
    }

    if seen_bundles.insert(bundle_key.clone()) {
        use sha2::{Digest, Sha256};
        skill_hashes.sort();
        let mut hasher = Sha256::new();
        for (sl, h) in &skill_hashes {
            hasher.update(sl.as_bytes());
            hasher.update(b"=");
            hasher.update(h.as_bytes());
            hasher.update(b"\n");
        }
        for rel in &assets {
            hasher.update(rel.as_bytes());
            hasher.update(b"\n");
        }
        let bundle_hash = format!("sha256:{:x}", hasher.finalize());
        bundles.push(PluginBundleEntry {
            key: bundle_key,
            runtime: runtime.to_string(),
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            version: effective_version,
            creator: plugin_creator,
            marketplace,
            repository: manifest_meta.repository,
            license: manifest_meta.license,
            compatibility: manifest_meta.compatibility,
            enabled,
            root_path: install_dir.to_string_lossy().to_string(),
            content_hash: bundle_hash,
            component_counts,
            assets,
            modified_at: file_modified_iso(install_dir),
        });
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ManifestAuthorField {
    Str(String),
    Obj { name: Option<String> },
}

impl ManifestAuthorField {
    fn as_name(&self) -> Option<String> {
        match self {
            Self::Str(s) => {
                let t = s.trim();
                (!t.is_empty()).then(|| t.to_string())
            }
            Self::Obj { name } => name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }
    }
}

#[derive(Debug, Default)]
struct PluginManifestMeta {
    name: Option<String>,
    version: Option<String>,
    author: Option<String>,
    marketplace: Option<String>,
    repository: Option<String>,
    license: Option<String>,
    compatibility: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ManifestRepoField {
    Str(String),
    Obj { url: Option<String> },
}

impl ManifestRepoField {
    fn as_url(&self) -> Option<String> {
        match self {
            Self::Str(s) => {
                let t = s.trim();
                (!t.is_empty()).then(|| t.to_string())
            }
            Self::Obj { url } => url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }
    }
}

#[derive(Deserialize)]
struct PluginManifestJson {
    name: Option<String>,
    version: Option<String>,
    author: Option<ManifestAuthorField>,
    publisher: Option<ManifestAuthorField>,
    marketplace: Option<String>,
    repository: Option<ManifestRepoField>,
    homepage: Option<String>,
    license: Option<String>,
    compatibility: Option<String>,
}

fn read_plugin_manifest_meta(dir: &Path) -> PluginManifestMeta {
    for rel in [
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        ".cursor-plugin/plugin.json",
        ".github/plugin/plugin.json",
        "gemini-extension.json",
        "plugin.json",
    ] {
        let p = dir.join(rel);
        if p.is_file()
            && let Ok(raw) = std::fs::read_to_string(&p)
            && let Ok(m) = serde_json::from_str::<PluginManifestJson>(&raw)
        {
            return PluginManifestMeta {
                name: m.name,
                version: m.version,
                author: m
                    .author
                    .and_then(|a| a.as_name())
                    .or_else(|| m.publisher.and_then(|a| a.as_name())),
                marketplace: m.marketplace,
                repository: m.repository.and_then(|r| r.as_url()).or(m.homepage),
                license: m.license,
                compatibility: m.compatibility,
            };
        }
    }
    PluginManifestMeta::default()
}

fn collect_plugin_components(install_dir: &Path) -> (PluginComponentCounts, Vec<String>) {
    let mut counts = PluginComponentCounts::default();
    let mut assets = Vec::new();

    for manifest_rel in [
        ".claude-plugin/plugin.json",
        ".codex-plugin/plugin.json",
        ".cursor-plugin/plugin.json",
        ".github/plugin/plugin.json",
        "gemini-extension.json",
        "plugin.json",
    ] {
        if install_dir.join(manifest_rel).is_file() {
            assets.push(manifest_rel.to_string());
        }
    }

    for mcp_rel in [".mcp.json", "mcp.json"] {
        let abs = install_dir.join(mcp_rel);
        if abs.is_file() {
            assets.push(mcp_rel.to_string());
            if let Ok(raw) = std::fs::read_to_string(&abs)
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(obj) = v
                    .get("mcpServers")
                    .and_then(|m| m.as_object())
                    .or_else(|| v.as_object())
            {
                counts.mcp_servers += obj.len();
            } else {
                counts.mcp_servers += 1;
            }
        }
    }

    for (sub_name, kind) in [
        ("hooks", "hooks"),
        ("scripts", "scripts"),
        ("agents", "agents"),
    ] {
        let sub_dir = install_dir.join(sub_name);
        if sub_dir.is_dir()
            && let Ok(files) = collect_regular_files_sorted(&sub_dir)
        {
            for (rel, abs) in files {
                let full_rel = format!("{}/{}", sub_name, rel);
                if assets.len() < 200 {
                    assets.push(full_rel.clone());
                }
                match kind {
                    "scripts" => counts.scripts += 1,
                    "agents" => {
                        if rel.to_ascii_lowercase().ends_with(".md") {
                            counts.agents += 1;
                        }
                    }
                    "hooks" => {
                        if rel.eq_ignore_ascii_case("hooks.json") {
                            if let Ok(raw) = std::fs::read_to_string(&abs)
                                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
                                && let Some(obj) = v
                                    .get("hooks")
                                    .and_then(|h| h.as_object())
                                    .or_else(|| v.as_object())
                            {
                                counts.hooks += obj.len();
                            } else {
                                counts.hooks += 1;
                            }
                        } else {
                            counts.hooks += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    (counts, assets)
}

fn derive_plugin_creator(plugin_id: &str) -> String {
    if plugin_id == "antigravity-builtin" {
        return "Antigravity Built-in".into();
    }
    if let Some((_, owner)) = plugin_id.split_once('@') {
        let trimmed = owner.trim();
        if trimmed.eq_ignore_ascii_case("My Uploads") || trimmed.eq_ignore_ascii_case("my-uploads")
        {
            return "You".into();
        }
        if trimmed.eq_ignore_ascii_case("knowledge-work-plugins") {
            return "Anthropic / Knowledge Work".into();
        }
        if trimmed.eq_ignore_ascii_case("claude-plugins-official") {
            return "Anthropic Official".into();
        }
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Community Plugin".into()
}

fn find_files_named(root: &Path, target_name: &str, max_depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_named(root, target_name, max_depth, 0, &mut out);
    out
}

fn walk_named(
    dir: &Path,
    target_name: &str,
    max_depth: usize,
    depth: usize,
    out: &mut Vec<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && entry.file_name().to_string_lossy() == target_name {
            out.push(p);
        } else if p.is_dir() && depth < max_depth {
            walk_named(&p, target_name, max_depth, depth + 1, out);
        }
    }
}

fn find_dirs_prefix(root: &Path, prefix: &str, max_depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_prefix(root, prefix, max_depth, 0, &mut out);
    out
}

fn walk_prefix(dir: &Path, prefix: &str, max_depth: usize, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if entry.file_name().to_string_lossy().starts_with(prefix) {
                out.push(p);
            } else if depth < max_depth {
                walk_prefix(&p, prefix, max_depth, depth + 1, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn discovers_plugins_across_claude_desktop_code_and_antigravity_readonly() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();

        // 1. Claude Desktop fixture
        let cd_root = tmp.path().join("AppDataClaude");
        let desktop_plugin_dir = cd_root.join("rpm/acct/org/plugin_01");
        std::fs::create_dir_all(desktop_plugin_dir.join("skills/llm-council")).unwrap();
        std::fs::write(
            desktop_plugin_dir.join("skills/llm-council/SKILL.md"),
            "---\nname: llm-council\ndescription: Multi-advisor review\n---\n# Council\n",
        )
        .unwrap();
        std::fs::create_dir_all(cd_root.join("plugin-list/acct/org")).unwrap();
        std::fs::write(
            cd_root.join("plugin-list/acct/org/plugins.json"),
            serde_json::json!({
                "plugins": [{
                    "id": "llm-council@Shared",
                    "name": "llm-council",
                    "enabled": true,
                    "installPath": desktop_plugin_dir.to_string_lossy(),
                }]
            })
            .to_string(),
        )
        .unwrap();

        // 2. Claude Code fixture (disabled in settings.json)
        let cc_root = tmp.path().join("DotClaude");
        let cc_plugin_dir = cc_root.join("plugins/cache/heydamir/unslop/1.0.0");
        std::fs::create_dir_all(cc_plugin_dir.join("skills/unslop")).unwrap();
        std::fs::write(
            cc_plugin_dir.join("skills/unslop/SKILL.md"),
            "---\nname: unslop\ndescription: Polish UI\n---\n# Unslop\n",
        )
        .unwrap();
        std::fs::write(
            cc_root.join("plugins/installed_plugins.json"),
            serde_json::json!({
                "version": 2,
                "plugins": {
                    "unslop@heydamir": [{
                        "installPath": cc_plugin_dir.to_string_lossy(),
                        "version": "1.0.0"
                    }]
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            cc_root.join("settings.json"),
            r#"{"enabledPlugins": {"unslop@heydamir": false}}"#,
        )
        .unwrap();

        // 3. Antigravity plugin fixture
        let ag_plugins = tmp.path().join("DotGeminiPlugins");
        std::fs::create_dir_all(ag_plugins.join("kanban-board/.claude-plugin")).unwrap();
        std::fs::write(
            ag_plugins.join("kanban-board/.claude-plugin/plugin.json"),
            r#"{"name": "kanban-board", "version": "5.4.0"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(ag_plugins.join("kanban-board/skills/kanban")).unwrap();
        std::fs::write(
            ag_plugins.join("kanban-board/skills/kanban/SKILL.md"),
            "---\nname: kanban\ndescription: Central Kanban workflow\n---\n# Kanban\n",
        )
        .unwrap();

        // 4. Antigravity built-in skill fixture
        let ag_builtin = tmp.path().join("DotGeminiBuiltin");
        std::fs::create_dir_all(ag_builtin.join("skills/agy-customizations")).unwrap();
        std::fs::write(
            ag_builtin.join("skills/agy-customizations/SKILL.md"),
            "---\nname: agy-customizations\ndescription: Customize agy\n---\n# Customizations\n",
        )
        .unwrap();

        // 5. Codex + Cursor plugin fixtures with hooks + .mcp.json + scripts
        let codex_plugins = tmp.path().join("DotCodexPlugins");
        std::fs::create_dir_all(codex_plugins.join("sec-tools/.codex-plugin")).unwrap();
        std::fs::write(
            codex_plugins.join("sec-tools/.codex-plugin/plugin.json"),
            r#"{"name": "sec-tools", "version": "2.1.0", "author": "OpenAI Sec", "license": "Apache-2.0"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(codex_plugins.join("sec-tools/skills/audit")).unwrap();
        std::fs::write(
            codex_plugins.join("sec-tools/skills/audit/SKILL.md"),
            "---\nname: audit\ndescription: Audit code\n---\n# Audit\n",
        )
        .unwrap();
        std::fs::write(
            codex_plugins.join("sec-tools/.mcp.json"),
            r#"{"mcpServers": {"scanner": {"command": "sec"}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(codex_plugins.join("sec-tools/hooks")).unwrap();
        std::fs::write(
            codex_plugins.join("sec-tools/hooks/hooks.json"),
            r#"{"hooks": {"PreToolUse": []}}"#,
        )
        .unwrap();

        let cursor_plugins = tmp.path().join("DotCursorPlugins");
        std::fs::create_dir_all(cursor_plugins.join("ui-helper/.cursor-plugin")).unwrap();
        std::fs::write(
            cursor_plugins.join("ui-helper/.cursor-plugin/plugin.json"),
            r#"{"name": "ui-helper", "version": "0.4.0", "publisher": "Cursor Team"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(cursor_plugins.join("ui-helper/skills/layout-fix")).unwrap();
        std::fs::write(
            cursor_plugins.join("ui-helper/skills/layout-fix/SKILL.md"),
            "---\nname: layout-fix\ndescription: Fix CSS layouts\n---\n# Layout\n",
        )
        .unwrap();

        // 6. Gemini CLI extension fixture
        let gemini_exts = tmp.path().join("DotGeminiExtensions");
        std::fs::create_dir_all(gemini_exts.join("cloud-helper/skills/gcp-deploy")).unwrap();
        std::fs::write(
            gemini_exts.join("cloud-helper/gemini-extension.json"),
            r#"{"name": "cloud-helper", "version": "0.9.0", "author": "Google Gemini"}"#,
        )
        .unwrap();
        std::fs::write(
            gemini_exts.join("cloud-helper/skills/gcp-deploy/SKILL.md"),
            "---\nname: gcp-deploy\ndescription: Deploy Cloud Run\n---\n# GCP\n",
        )
        .unwrap();

        // 7. GitHub Copilot CLI installed-plugins/<marketplace>/<plugin> fixture
        let copilot_plugins = tmp.path().join("DotCopilotPlugins");
        std::fs::create_dir_all(copilot_plugins.join("github-official/pr-review/.github/plugin"))
            .unwrap();
        std::fs::create_dir_all(copilot_plugins.join("github-official/pr-review/skills/review-pr"))
            .unwrap();
        std::fs::write(
            copilot_plugins.join("github-official/pr-review/.github/plugin/plugin.json"),
            r#"{"name": "pr-review", "version": "1.5.0", "author": "GitHub"}"#,
        )
        .unwrap();
        std::fs::write(
            copilot_plugins.join("github-official/pr-review/skills/review-pr/SKILL.md"),
            "---\nname: review-pr\ndescription: Review pull requests\n---\n# PR\n",
        )
        .unwrap();

        let roots = PluginRoots {
            claude_desktop_dir: Some(cd_root),
            claude_code_dir: Some(cc_root),
            antigravity_plugin_dirs: vec![ag_plugins],
            antigravity_builtin_dirs: vec![ag_builtin],
            codex_plugin_dirs: vec![codex_plugins],
            cursor_plugin_dirs: vec![cursor_plugins],
            gemini_extension_dirs: vec![gemini_exts],
            copilot_plugin_dirs: vec![copilot_plugins],
        };

        let result = scan_plugin_skills_with_roots(&db, &layout, &roots).unwrap();
        assert_eq!(result.plugin_count, 8);
        assert_eq!(result.skills.len(), 8);
        assert_eq!(result.enabled_skill_count, 7); // unslop disabled
        assert_eq!(db.list_plugins().unwrap().len(), 8);

        let gcp = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "gcp-deploy")
            .unwrap();
        assert_eq!(gcp.runtime, "gemini-cli");
        assert_eq!(gcp.creator, "Google Gemini");

        let pr_rev = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "review-pr")
            .unwrap();
        assert_eq!(pr_rev.runtime, "github-copilot");
        assert_eq!(pr_rev.marketplace.as_deref(), Some("github-official"));

        let audit = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "audit")
            .unwrap();
        assert_eq!(audit.runtime, "codex");
        assert_eq!(audit.creator, "OpenAI Sec");
        assert_eq!(audit.license.as_deref(), Some("Apache-2.0"));

        let sec_bundle = result
            .bundles
            .iter()
            .find(|b| b.plugin_name == "sec-tools")
            .unwrap();
        assert_eq!(sec_bundle.component_counts.skills, 1);
        assert_eq!(sec_bundle.component_counts.mcp_servers, 1);
        assert_eq!(sec_bundle.component_counts.hooks, 1);

        let unslop = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "unslop")
            .unwrap();
        assert_eq!(unslop.runtime, "claude-code");
        assert!(!unslop.enabled);
        assert_eq!(unslop.plugin_version.as_deref(), Some("1.0.0"));
        assert_eq!(unslop.creator, "heydamir");

        let kanban = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "kanban")
            .unwrap();
        assert_eq!(kanban.runtime, "antigravity");
        assert!(kanban.enabled);

        let agy_custom = result
            .skills
            .iter()
            .find(|s| s.skill_slug == "agy-customizations")
            .unwrap();
        assert_eq!(agy_custom.creator, "Antigravity Built-in");
    }
}
