use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use skilldeck_core::{
    Result, SkillSlug, VaultDb, VaultLayout, normalize_path_key, parse_skill_md, user_home_dir,
};
use skilldeck_lint::{RuleEngine, SecurityFinding, Severity, scan_skill_dir};

use crate::hash::compute_skill_hash;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginSkillEntry {
    pub runtime: String, // "claude-desktop" | "claude-code" | "antigravity"
    pub plugin_id: String,
    pub plugin_name: String,
    pub plugin_version: Option<String>,
    #[serde(default)]
    pub creator: String,
    pub enabled: bool,
    pub skill_slug: String,
    pub display_name: String,
    pub description: String,
    pub description_chars: usize,
    pub body_tokens_est: usize,
    pub skill_dir: String,
    pub skill_md_path: String,
    pub content_hash: String,
    pub risk_grade: Severity,
    pub findings_count: usize,
    pub findings: Vec<SecurityFinding>,
    pub already_in_vault: bool,
    pub vault_matches_hash: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDiscoveryResult {
    pub skills: Vec<PluginSkillEntry>,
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
        if let Some(h) = &home {
            antigravity_plugin_dirs.push(h.join(".gemini/config/plugins"));
            antigravity_plugin_dirs.push(h.join(".gemini/antigravity/plugins"));
            antigravity_builtin_dirs.push(h.join(".gemini/antigravity-cli/builtin"));
            antigravity_builtin_dirs.push(h.join(".gemini/antigravity/builtin"));
        }

        Self {
            claude_desktop_dir,
            claude_code_dir,
            antigravity_plugin_dirs,
            antigravity_builtin_dirs,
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
    let vault_hashes: HashMap<String, String> = db
        .list_skills()?
        .into_iter()
        .map(|s| (s.slug, s.vault_hash))
        .collect();

    let mut skills = Vec::new();
    let mut seen_keys: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut seen_plugins: BTreeSet<(String, String)> = BTreeSet::new();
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
            &vault_hashes,
            &mut skills,
            &mut seen_keys,
            &mut seen_plugins,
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
            &vault_hashes,
            &mut skills,
            &mut seen_keys,
            &mut seen_plugins,
            &mut warnings,
        );
    }

    // 3. Antigravity plugins (~/.gemini/config/plugins, ~/.gemini/antigravity/plugins)
    for ag_dir in &roots.antigravity_plugin_dirs {
        if ag_dir.is_dir() {
            scanned_sources.push(ag_dir.to_string_lossy().to_string());
            scan_antigravity_plugins(
                ag_dir,
                &engine,
                &vault_hashes,
                &mut skills,
                &mut seen_keys,
                &mut seen_plugins,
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
                &vault_hashes,
                &mut skills,
                &mut seen_keys,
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

    let enabled_skill_count = skills.iter().filter(|s| s.enabled).count();
    let total_description_chars = skills
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.skill_slug.len() + s.description_chars + 16)
        .sum();

    Ok(PluginDiscoveryResult {
        skills,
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
    vault_hashes: &HashMap<String, String>,
    skills: &mut Vec<PluginSkillEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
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
                let version = read_plugin_manifest_version(&install_dir);
                seen_plugins.insert(("claude-desktop".into(), entry.id.clone()));
                collect_skills_from_plugin_root(
                    "claude-desktop",
                    &entry.id,
                    &entry.name,
                    version,
                    entry.enabled,
                    &install_dir,
                    engine,
                    vault_hashes,
                    skills,
                    seen_keys,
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
            let (name, version) = read_plugin_manifest(&plugin_dir)
                .unwrap_or_else(|| (folder_name.clone(), None));
            seen_plugins.insert(("claude-desktop".into(), folder_name.clone()));
            collect_skills_from_plugin_root(
                "claude-desktop",
                &folder_name,
                &name,
                version,
                true,
                &plugin_dir,
                engine,
                vault_hashes,
                skills,
                seen_keys,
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
    vault_hashes: &HashMap<String, String>,
    skills: &mut Vec<PluginSkillEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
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
            let version = entry.version.or_else(|| read_plugin_manifest_version(&install_dir));
            collect_skills_from_plugin_root(
                "claude-code",
                &plugin_id,
                &plugin_name,
                version,
                enabled,
                &install_dir,
                engine,
                vault_hashes,
                skills,
                seen_keys,
                warnings,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_antigravity_plugins(
    plugins_dir: &Path,
    engine: &RuleEngine,
    vault_hashes: &HashMap<String, String>,
    skills: &mut Vec<PluginSkillEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    seen_plugins: &mut BTreeSet<(String, String)>,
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
        let (name, version) = read_plugin_manifest(&path).unwrap_or_else(|| (folder.clone(), None));
        seen_plugins.insert(("antigravity".into(), folder.clone()));
        collect_skills_from_plugin_root(
            "antigravity",
            &folder,
            &name,
            version,
            true,
            &path,
            engine,
            vault_hashes,
            skills,
            seen_keys,
            warnings,
        );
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
    vault_hashes: &HashMap<String, String>,
    skills: &mut Vec<PluginSkillEntry>,
    seen_keys: &mut BTreeSet<(String, String, String)>,
    warnings: &mut Vec<String>,
) {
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
                warnings.push(format!("invalid frontmatter in {}: {}", skill_md.display(), e));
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

        let vault_hash = vault_hashes.get(slug.as_str());
        let already_in_vault = vault_hash.is_some();
        let vault_matches_hash = vault_hash.is_some_and(|vh| vh == &content_hash);

        let manifest_author = read_plugin_manifest_author(install_dir);
        let creator = parsed
            .frontmatter
            .creator_hint()
            .or_else(|| manifest_author.clone())
            .unwrap_or_else(|| derive_plugin_creator(plugin_id));

        skills.push(PluginSkillEntry {
            runtime: runtime.to_string(),
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            plugin_version: plugin_version.clone(),
            creator,
            enabled,
            skill_slug: slug.to_string(),
            display_name: parsed.frontmatter.name,
            description: parsed.frontmatter.description,
            description_chars: parsed.description_chars,
            body_tokens_est: parsed.body_tokens_est,
            skill_dir: skill_dir.to_string_lossy().to_string(),
            skill_md_path: skill_md.to_string_lossy().to_string(),
            content_hash,
            risk_grade,
            findings_count,
            findings,
            already_in_vault,
            vault_matches_hash,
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
            Self::Obj { name } => name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        }
    }
}

#[derive(Deserialize)]
struct PluginManifestJson {
    name: Option<String>,
    version: Option<String>,
    author: Option<ManifestAuthorField>,
}

fn read_plugin_manifest_author(dir: &Path) -> Option<String> {
    for rel in [".claude-plugin/plugin.json", "plugin.json"] {
        let p = dir.join(rel);
        if p.is_file()
            && let Ok(raw) = std::fs::read_to_string(&p)
            && let Ok(m) = serde_json::from_str::<PluginManifestJson>(&raw)
            && let Some(author) = m.author.and_then(|a| a.as_name())
        {
            return Some(author);
        }
    }
    None
}

fn derive_plugin_creator(plugin_id: &str) -> String {
    if plugin_id == "antigravity-builtin" {
        return "Antigravity Built-in".into();
    }
    if let Some((_, owner)) = plugin_id.split_once('@') {
        let trimmed = owner.trim();
        if trimmed.eq_ignore_ascii_case("My Uploads") || trimmed.eq_ignore_ascii_case("my-uploads") {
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

fn read_plugin_manifest(dir: &Path) -> Option<(String, Option<String>)> {
    for rel in [".claude-plugin/plugin.json", "plugin.json"] {
        let p = dir.join(rel);
        if p.is_file()
            && let Ok(raw) = std::fs::read_to_string(&p)
            && let Ok(m) = serde_json::from_str::<PluginManifestJson>(&raw)
            && let Some(name) = m.name
        {
            return Some((name, m.version));
        }
    }
    None
}

fn read_plugin_manifest_version(dir: &Path) -> Option<String> {
    for rel in [".claude-plugin/plugin.json", "plugin.json"] {
        let p = dir.join(rel);
        if p.is_file()
            && let Ok(raw) = std::fs::read_to_string(&p)
            && let Ok(m) = serde_json::from_str::<PluginManifestJson>(&raw)
            && m.version.is_some()
        {
            return m.version;
        }
    }
    None
}

fn find_files_named(root: &Path, target_name: &str, max_depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_named(root, target_name, max_depth, 0, &mut out);
    out
}

fn walk_named(dir: &Path, target_name: &str, max_depth: usize, depth: usize, out: &mut Vec<PathBuf>) {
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

        let roots = PluginRoots {
            claude_desktop_dir: Some(cd_root),
            claude_code_dir: Some(cc_root),
            antigravity_plugin_dirs: vec![ag_plugins],
            antigravity_builtin_dirs: vec![ag_builtin],
        };

        let result = scan_plugin_skills_with_roots(&db, &layout, &roots).unwrap();
        assert_eq!(result.plugin_count, 4);
        assert_eq!(result.skills.len(), 4);
        assert_eq!(result.enabled_skill_count, 3); // llm-council + kanban + agy-customizations (unslop disabled)

        let unslop = result.skills.iter().find(|s| s.skill_slug == "unslop").unwrap();
        assert_eq!(unslop.runtime, "claude-code");
        assert!(!unslop.enabled);
        assert_eq!(unslop.plugin_version.as_deref(), Some("1.0.0"));
        assert_eq!(unslop.creator, "heydamir");

        let kanban = result.skills.iter().find(|s| s.skill_slug == "kanban").unwrap();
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
