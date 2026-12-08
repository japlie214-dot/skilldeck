//! Read-only view of Codex's plugin layout, shared by the plugin scan and the update check.
//!
//! - `~/.codex/config.toml`: `[marketplaces.<name>]` (source_type git|local, source) and
//!   `[plugins."<plugin>@<marketplace>"] enabled = bool`.
//! - Git marketplaces are cloned to `~/.codex/.tmp/marketplaces/<name>`; local ones live at `source`.
//! - Installed plugins: `~/.codex/plugins/cache/<marketplace>/<plugin>/<version>/` (a `latest` link
//!   may point at the active version), or for local marketplaces the catalog's own folder.
//!
//! Only the marketplaces and plugins tables are read; nothing else in config.toml is touched or kept.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct CodexMarketplace {
    pub name: String,
    /// `git` or `local` as written in config.toml.
    pub source_type: String,
    pub source: String,
    /// Where the catalog lives on disk, if it exists.
    pub root: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexInstalledPlugin {
    /// `plugin@marketplace`
    pub id: String,
    pub name: String,
    pub marketplace: String,
    pub enabled: bool,
    pub version: Option<String>,
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogEntry {
    pub name: String,
    pub version: Option<String>,
    /// Folder inside the catalog for local sources (`./plugins/x`).
    pub local_path: Option<String>,
    /// Git URL for `{"source":"url","url":...}` entries.
    pub url: Option<String>,
}

/// Same repository, ignoring a trailing `.git`, slash and case.
pub fn same_repo(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        s.trim()
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_ascii_lowercase()
    };
    !a.trim().is_empty() && n(a) == n(b)
}

fn strip_verbatim(p: &str) -> String {
    p.strip_prefix(r"\\?\").unwrap_or(p).to_string()
}

/// Marketplaces and plugin enabled flags from `<codex_home>/config.toml`.
pub fn read_codex_config(codex_home: &Path) -> (Vec<CodexMarketplace>, BTreeMap<String, bool>) {
    let mut mps = Vec::new();
    let mut enabled = BTreeMap::new();
    let Ok(raw) = std::fs::read_to_string(codex_home.join("config.toml")) else {
        return (mps, enabled);
    };
    let Ok(doc) = raw.parse::<toml_edit::DocumentMut>() else {
        return (mps, enabled);
    };
    if let Some(tbl) = doc.get("marketplaces").and_then(|v| v.as_table_like()) {
        for (name, item) in tbl.iter() {
            let Some(t) = item.as_table_like() else {
                continue;
            };
            let source_type = t
                .get("source_type")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let source = t
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let root = match source_type.as_str() {
                "git" => Some(codex_home.join(".tmp/marketplaces").join(name)),
                "local" => Some(PathBuf::from(strip_verbatim(&source))),
                _ => None,
            }
            .filter(|p| p.is_dir());
            mps.push(CodexMarketplace {
                name: name.to_string(),
                source_type,
                source,
                root,
            });
        }
    }
    if let Some(tbl) = doc.get("plugins").and_then(|v| v.as_table_like()) {
        for (id, item) in tbl.iter() {
            let on = item
                .as_table_like()
                .and_then(|t| t.get("enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            enabled.insert(id.to_string(), on);
        }
    }
    (mps, enabled)
}

/// Plugins listed in a catalog: `.agents/plugins/marketplace.json` (Codex) or `.claude-plugin/marketplace.json`.
pub fn read_catalog(root: &Path) -> Vec<CatalogEntry> {
    for rel in [
        ".agents/plugins/marketplace.json",
        ".claude-plugin/marketplace.json",
    ] {
        let Ok(raw) = std::fs::read_to_string(root.join(rel)) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let mut out = Vec::new();
        for p in v
            .get("plugins")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
        {
            let Some(name) = p.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let src = p.get("source");
            let local_path = src
                .and_then(|s| s.as_str())
                .or_else(|| {
                    src.filter(|s| s.get("source").and_then(|x| x.as_str()) == Some("local"))
                        .and_then(|s| s.get("path"))
                        .and_then(|x| x.as_str())
                })
                .filter(|s| s.starts_with("./") || *s == ".")
                .map(|s| s.trim_start_matches("./").trim_end_matches('/').to_string())
                .map(|s| if s.is_empty() { ".".to_string() } else { s });
            out.push(CatalogEntry {
                name: name.to_string(),
                version: p
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                local_path,
                url: src
                    .and_then(|s| s.get("url"))
                    .and_then(|x| x.as_str())
                    .map(str::to_string),
            });
        }
        return out;
    }
    Vec::new()
}

/// Numeric-aware version order ("26.1201.41126" > "0.1.6"), falling back to text.
fn version_key(v: &str) -> Vec<(u64, String)> {
    v.split(['.', '-', '+'])
        .map(|p| (p.parse::<u64>().unwrap_or(0), p.to_string()))
        .collect()
}

fn active_version_dir(plugin_dir: &Path) -> Option<(String, PathBuf)> {
    // A `latest` link names the active version.
    if let Ok(target) = std::fs::read_link(plugin_dir.join("latest"))
        && let Some(name) = target.file_name().map(|n| n.to_string_lossy().to_string())
        && plugin_dir.join(&name).is_dir()
    {
        return Some((name.clone(), plugin_dir.join(name)));
    }
    let mut versions: Vec<String> = std::fs::read_dir(plugin_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with('.') && n != "latest")
        .collect();
    versions.sort_by_key(|v| version_key(v));
    let v = versions.pop()?;
    Some((v.clone(), plugin_dir.join(v)))
}

/// Every installed Codex plugin with its active version folder.
pub fn codex_installed_plugins(codex_home: &Path) -> Vec<CodexInstalledPlugin> {
    let (mps, enabled) = read_codex_config(codex_home);
    let mut out: BTreeMap<String, CodexInstalledPlugin> = BTreeMap::new();

    let cache = codex_home.join("plugins/cache");
    for mp in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
        if !mp.path().is_dir() {
            continue;
        }
        let mp_name = mp.file_name().to_string_lossy().to_string();
        if mp_name.starts_with('.') {
            continue;
        }
        for pl in std::fs::read_dir(mp.path()).into_iter().flatten().flatten() {
            let name = pl.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !pl.path().is_dir() {
                continue;
            }
            let Some((version, dir)) = active_version_dir(&pl.path()) else {
                continue;
            };
            let id = format!("{name}@{mp_name}");
            let on = enabled.get(&id).copied().unwrap_or(true);
            out.insert(
                id.clone(),
                CodexInstalledPlugin {
                    id,
                    name,
                    marketplace: mp_name.clone(),
                    enabled: on,
                    version: Some(version),
                    dir,
                },
            );
        }
    }

    // Plugins enabled in config that live inside a local marketplace rather than the cache.
    for (id, on) in &enabled {
        if out.contains_key(id) {
            continue;
        }
        let Some((name, mp_name)) = id.split_once('@') else {
            continue;
        };
        let Some(root) = mps
            .iter()
            .find(|m| m.name == mp_name)
            .and_then(|m| m.root.clone())
        else {
            continue;
        };
        let Some(entry) = read_catalog(&root).into_iter().find(|e| e.name == name) else {
            continue;
        };
        let Some(rel) = entry.local_path else {
            continue;
        };
        let dir = if rel == "." {
            root.clone()
        } else {
            root.join(&rel)
        };
        if dir.is_dir() {
            out.insert(
                id.clone(),
                CodexInstalledPlugin {
                    id: id.clone(),
                    name: name.to_string(),
                    marketplace: mp_name.to_string(),
                    enabled: *on,
                    version: entry.version,
                    dir,
                },
            );
        }
    }
    out.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn reads_cache_layout_config_flags_and_local_marketplaces() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join(".codex");
        let runtime = tmp.path().join("runtime-mp");
        write(
            &home.join("config.toml"),
            &format!(
                "[marketplaces.dna]\nsource_type = \"git\"\nsource = \"https://example.com/dna.git\"\n\
             [marketplaces.rt]\nsource_type = \"local\"\nsource = '\\\\?\\{}'\n\
             [plugins.\"snowball@dna\"]\nenabled = true\n[plugins.\"old@dna\"]\nenabled = false\n\
             [plugins.\"pdf@rt\"]\nenabled = true\n\
             [mcp_servers.x]\nenv = {{ TOKEN = \"secret\" }}\n",
                runtime.display()
            ),
        );
        write(
            &home.join("plugins/cache/dna/snowball/0.2.6/skills/s/SKILL.md"),
            "x",
        );
        write(
            &home.join("plugins/cache/dna/snowball/0.10.0/skills/s/SKILL.md"),
            "x",
        );
        write(
            &home.join("plugins/cache/dna/old/1.0.0/skills/o/SKILL.md"),
            "x",
        );
        std::fs::create_dir_all(home.join(".tmp/marketplaces/dna")).unwrap();
        write(
            &runtime.join(".agents/plugins/marketplace.json"),
            r#"{"plugins":[{"name":"pdf","source":{"source":"local","path":"./plugins/pdf"}}]}"#,
        );
        write(&runtime.join("plugins/pdf/skills/p/SKILL.md"), "x");

        let (mps, _) = read_codex_config(&home);
        assert_eq!(
            mps.iter()
                .map(|m| (m.name.as_str(), m.root.is_some()))
                .collect::<Vec<_>>(),
            vec![("dna", true), ("rt", true)]
        );

        let got = codex_installed_plugins(&home);
        let by: BTreeMap<_, _> = got.iter().map(|p| (p.id.as_str(), p)).collect();
        assert_eq!(
            by["snowball@dna"].version.as_deref(),
            Some("0.10.0"),
            "numeric, not text, version order"
        );
        assert!(by["snowball@dna"].enabled);
        assert!(!by["old@dna"].enabled, "config's enabled=false is kept");
        assert_eq!(
            by["pdf@rt"].dir,
            runtime.join("plugins/pdf"),
            "local marketplace plugin found in its catalog"
        );
        // Negative: the cache's own folders are never plugins.
        assert!(!got.iter().any(|p| p.name == "cache" || p.name == "data"));
    }
}
