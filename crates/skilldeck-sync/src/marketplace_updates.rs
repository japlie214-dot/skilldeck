//! Read-only "is there an update?" check for Claude Code marketplaces and the plugins installed from them.
//!
//! Two signals, both without touching the agent's files:
//! - **Plugin behind its catalog** (offline, every refresh): the installed version differs from the
//!   version in the local catalog, or (no versions) the plugin's folder in the catalog clone changed
//!   since the installed commit (`git diff --quiet <installed> HEAD -- <path>`).
//! - **Catalog behind its remote** (network, at most once a day unless forced): the clone's HEAD
//!   differs from `git ls-remote <url> HEAD`.
//!
//! Applying an update is left to the agent's own CLI (`claude plugin marketplace update` / `plugin update`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use time::format_description::well_known::Rfc3339;

use crate::mcp::redact_url;

/// The network part runs at most once per this many seconds unless forced.
pub const REMOTE_CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;
const GIT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginUpdateStatus {
    /// `name@marketplace`, the id Claude Code and the workbench use.
    pub plugin_id: String,
    pub scope: String,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    /// `None` when Skilldeck can't tell; `note` then says why.
    pub update_available: Option<bool>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketplaceUpdateStatus {
    pub harness_id: String,
    pub name: String,
    /// Credentials stripped.
    pub source_url: String,
    /// `git`, `github`, `directory`, or what the config says.
    pub source_kind: String,
    pub catalog_behind: Option<bool>,
    pub note: Option<String>,
    pub plugins: Vec<PluginUpdateStatus>,
    pub update_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketplaceUpdatesResult {
    pub marketplaces: Vec<MarketplaceUpdateStatus>,
    /// When the remotes were last asked (RFC 3339), if ever.
    pub remote_checked_at: Option<String>,
    /// True when this call asked the remotes (otherwise the cached answer was reused).
    pub remote_checked_now: bool,
    pub warnings: Vec<String>,
}

/// Cached remote HEADs, so the network is asked at most once a day.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct RemoteCache {
    pub checked_at: Option<String>,
    pub heads: BTreeMap<String, String>,
    /// Marketplaces whose remote couldn't be reached on that check.
    #[serde(default)]
    pub failed: Vec<String>,
}

/// (marketplace name, cache key, the thread's outcome)
type JobResult = (
    String,
    String,
    std::thread::Result<(MarketplaceUpdateStatus, RemoteAsk)>,
);

enum RemoteAsk {
    NotAsked,
    Got(String),
    Failed,
}

#[derive(Deserialize)]
struct KnownMarketplace {
    source: Option<serde_json::Value>,
    #[serde(rename = "installLocation")]
    install_location: Option<String>,
}

#[derive(Deserialize)]
struct InstalledFile {
    #[serde(default)]
    plugins: BTreeMap<String, Vec<InstalledEntry>>,
}

#[derive(Deserialize)]
struct InstalledEntry {
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(rename = "gitCommitSha", default)]
    git_commit_sha: Option<String>,
}

struct CatalogPlugin {
    version: Option<String>,
    /// Folder inside the catalog clone, when the source is a relative path.
    path: Option<String>,
}

fn git(dir: &Path, args: &[&str]) -> Option<std::process::Output> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if start.elapsed() < GIT_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let out = git(dir, args)?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// `git ls-remote <url> HEAD`, run from a neutral directory. Returns the remote HEAD sha.
pub fn ls_remote_head(url: &str) -> Option<String> {
    if url.starts_with('-') {
        return None;
    }
    let dir = std::env::temp_dir();
    git_stdout(&dir, &["ls-remote", "--", url, "HEAD"])?
        .split_whitespace()
        .next()
        .map(str::to_string)
}

fn read_catalog(root: &Path) -> BTreeMap<String, CatalogPlugin> {
    let mut out = BTreeMap::new();
    let Ok(raw) = std::fs::read_to_string(root.join(".claude-plugin/marketplace.json")) else {
        return out;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return out;
    };
    for p in v
        .get("plugins")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        let Some(name) = p.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        let path = p
            .get("source")
            .and_then(|s| s.as_str())
            .filter(|s| s.starts_with("./") || *s == ".")
            .map(|s| s.trim_start_matches("./").trim_end_matches('/').to_string())
            .map(|s| if s.is_empty() { ".".to_string() } else { s });
        out.insert(
            name.to_string(),
            CatalogPlugin {
                version: p
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                path,
            },
        );
    }
    out
}

fn looks_like_sha(s: &str) -> bool {
    s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn plugin_status(
    plugin_id: &str,
    entry: &InstalledEntry,
    catalog: &BTreeMap<String, CatalogPlugin>,
    clone: Option<&Path>,
) -> PluginUpdateStatus {
    let name = plugin_id.split('@').next().unwrap_or(plugin_id);
    let mut st = PluginUpdateStatus {
        plugin_id: plugin_id.to_string(),
        scope: entry.scope.clone().unwrap_or_else(|| "user".into()),
        installed_version: entry.version.clone(),
        latest_version: None,
        update_available: None,
        note: None,
    };
    let Some(cat) = catalog.get(name) else {
        st.note = Some("Not listed in the local catalog.".into());
        return st;
    };
    st.latest_version = cat.version.clone();

    // 1. Declared versions on both sides (and not a commit id posing as a version).
    if let (Some(inst), Some(latest)) = (&entry.version, &cat.version)
        && !looks_like_sha(inst)
    {
        st.update_available = Some(inst != latest);
        return st;
    }
    // 2. The plugin's folder changed in the catalog clone since the installed commit.
    if let (Some(dir), Some(sha), Some(path)) = (clone, &entry.git_commit_sha, &cat.path) {
        if !looks_like_sha(sha) {
            st.note = Some("The installed commit id isn't valid, so it can't be compared.".into());
            return st;
        }
        if git(dir, &["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .is_some_and(|o| o.status.success())
            && let Some(out) = git(
                dir,
                &["diff", "--quiet", sha.as_str(), "HEAD", "--", path.as_str()],
            )
        {
            {
                match out.status.code() {
                    Some(0) => st.update_available = Some(false),
                    Some(1) => {
                        st.update_available = Some(true);
                        if st.latest_version.is_none() {
                            st.latest_version =
                                git_stdout(dir, &["rev-parse", "--short=12", "HEAD"]);
                        }
                    }
                    _ => {
                        st.note = Some(
                            "git couldn't compare the installed commit with the catalog.".into(),
                        )
                    }
                }
                return st;
            }
        }
        // Shallow clone without the installed commit: when the plugin is the whole repo, any move of
        // HEAD is a change to the plugin, so compare commits directly.
        if path == "."
            && let Some(head) = git_stdout(dir, &["rev-parse", "HEAD"])
        {
            let same = head.starts_with(sha.as_str()) || sha.starts_with(head.as_str());
            st.update_available = Some(!same);
            if !same && st.latest_version.is_none() {
                st.latest_version = Some(head.chars().take(12).collect());
            }
            return st;
        }
        st.note = Some(
            "The installed commit isn't in the catalog clone; update the catalog to compare."
                .into(),
        );
        return st;
    }
    st.note = Some("The catalog lists no version to compare.".into());
    st
}

/// Inputs for one check. `claude_dir` is `~/.claude` (or `CLAUDE_CONFIG_DIR`).
pub struct UpdateCheck<'a> {
    pub claude_dir: &'a Path,
    /// `~/.codex`, when Codex marketplaces should be checked too.
    pub codex_home: Option<&'a Path>,
    /// `~/.gemini`, for Antigravity's built-in catalogs and its installed plugins.
    pub gemini_home: Option<&'a Path>,
    pub cache_path: &'a Path,
    pub now: time::OffsetDateTime,
    pub force_remote: bool,
}

/// Compares a catalog clone's HEAD with its remote (asked now if stale, else from the cache).
/// Every path that can't compare returns a note; nothing silently reads as "up to date".
#[allow(clippy::too_many_arguments)]
fn compare_remote(
    dir: &Path,
    url: &str,
    key: &str,
    stale: bool,
    cached_heads: &BTreeMap<String, String>,
    cached_failed: &[String],
    remote_head: &(dyn Fn(&str) -> Option<String> + Sync),
) -> (Option<bool>, Option<String>, RemoteAsk) {
    let local = git_stdout(dir, &["rev-parse", "HEAD"]);
    let mut ask = RemoteAsk::NotAsked;
    let remote = if stale {
        let h = remote_head(url);
        ask = match &h {
            Some(h) => RemoteAsk::Got(h.clone()),
            None => RemoteAsk::Failed,
        };
        h
    } else {
        cached_heads.get(key).cloned()
    };
    let (behind, note) = match (local, remote) {
        (Some(l), Some(r)) => (Some(l != r), None),
        (None, _) => (
            None,
            Some("Couldn't read the catalog clone's commit.".to_string()),
        ),
        (Some(_), None) if stale || cached_failed.iter().any(|f| f == key) => (
            None,
            Some("Couldn't reach the catalog's remote on the last check.".to_string()),
        ),
        (Some(_), None) => (
            None,
            Some("Not compared with its remote yet. Use Check now.".to_string()),
        ),
    };
    (behind, note, ask)
}

/// A plugin manifest's declared version inside a catalog folder (Codex or Claude layout).
fn manifest_version(dir: &Path) -> Option<String> {
    for rel in [
        ".codex-plugin/plugin.json",
        ".claude-plugin/plugin.json",
        "plugin.json",
    ] {
        if let Ok(raw) = std::fs::read_to_string(dir.join(rel))
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(ver) = v.get("version").and_then(|x| x.as_str())
        {
            return Some(ver.to_string());
        }
    }
    None
}

/// Codex: catalog clone vs remote, and each installed plugin's version vs the catalog's.
fn codex_marketplace_status(
    m: &crate::codex_plugins::CodexMarketplace,
    installed: &[crate::codex_plugins::CodexInstalledPlugin],
    stale: bool,
    cached_heads: &BTreeMap<String, String>,
    cached_failed: &[String],
    remote_head: &(dyn Fn(&str) -> Option<String> + Sync),
) -> (MarketplaceUpdateStatus, RemoteAsk) {
    let mut ask = RemoteAsk::NotAsked;
    let shipped = m.source.contains("bundled-marketplaces") || m.source.contains("codex-runtimes");
    let mut st = MarketplaceUpdateStatus {
        harness_id: "codex".into(),
        name: m.name.clone(),
        source_url: if m.source_type == "git" {
            redact_url(&m.source)
        } else {
            m.source.trim_start_matches(r"\\?\").to_string()
        },
        source_kind: m.source_type.clone(),
        catalog_behind: None,
        note: None,
        plugins: Vec::new(),
        update_available: false,
    };
    let clone = m.root.as_deref().filter(|r| r.join(".git").exists());
    if m.source_type == "local" {
        st.note = Some(if shipped {
            "Ships with Codex; it updates when Codex updates.".into()
        } else {
            "Local folder; it is always current.".into()
        });
    } else if let Some(dir) = clone {
        let (behind, note, a) = compare_remote(
            dir,
            &m.source,
            &format!("codex:{}", m.name),
            stale,
            cached_heads,
            cached_failed,
            remote_head,
        );
        st.catalog_behind = behind;
        st.note = note;
        ask = a;
    } else {
        st.note = Some("Codex hasn't downloaded this catalog yet.".into());
    }

    let catalog = m
        .root
        .as_deref()
        .map(crate::codex_plugins::read_catalog)
        .unwrap_or_default();
    for p in installed.iter().filter(|p| p.marketplace == m.name) {
        let entry = catalog.iter().find(|e| e.name == p.name);
        // Latest: the catalog's version, else the manifest inside the catalog (plugin folder, or the
        // clone itself when the plugin is the marketplace repo), else unknown.
        let latest = entry.and_then(|e| e.version.clone()).or_else(|| {
            let root = m.root.as_deref()?;
            let e = entry?;
            match (e.local_path.as_deref(), e.url.as_deref()) {
                (Some("."), _) => manifest_version(root),
                (Some(rel), _) => manifest_version(&root.join(rel)),
                // The plugin *is* the marketplace repo (e.g. ponytail): its manifest is in the clone.
                (None, Some(u))
                    if clone.is_some() && crate::codex_plugins::same_repo(u, &m.source) =>
                {
                    manifest_version(root)
                }
                // Another repository: Skilldeck has no copy of it, so it can't know the latest version.
                _ => None,
            }
        });
        let inside_catalog = m.root.as_deref().is_some_and(|r| p.dir.starts_with(r));
        let (update_available, note) = if inside_catalog {
            (Some(false), None) // Codex reads it straight from the catalog folder.
        } else if entry.is_none() {
            (None, Some("Not listed in the local catalog.".to_string()))
        } else {
            match (&p.version, &latest) {
                (Some(i), Some(l)) => (Some(i != l), None),
                _ if entry.and_then(|e| e.url.as_deref()).is_some_and(|u| !crate::codex_plugins::same_repo(u, &m.source)) => (
                    None,
                    Some("The plugin comes from its own repository and the catalog lists no version, so Skilldeck can't tell.".to_string()),
                ),
                _ => (None, Some("The catalog lists no version to compare.".to_string())),
            }
        };
        st.plugins.push(PluginUpdateStatus {
            plugin_id: p.id.clone(),
            scope: "user".into(),
            installed_version: p.version.clone(),
            latest_version: latest,
            update_available,
            note,
        });
    }
    st.update_available = st.catalog_behind == Some(true)
        || st.plugins.iter().any(|p| p.update_available == Some(true));
    (st, ask)
}

/// Antigravity: its built-in catalogs (refreshed by Antigravity itself) and, for any installed
/// plugin they list, installed vs catalog version. Antigravity has no command to add catalogs.
fn antigravity_statuses(gemini_home: &Path) -> Vec<MarketplaceUpdateStatus> {
    let installed_root = gemini_home.join("config/plugins");
    let mut out = Vec::new();
    let cache = gemini_home.join("antigravity-cli/cache/marketplaces");
    for e in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || !e.path().is_dir() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(e.path().join("marketplace.json")) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let mut plugins = Vec::new();
        for p in v
            .get("plugins")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
        {
            let Some(pname) = p.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let dir = installed_root.join(pname);
            if !dir.is_dir() {
                continue;
            }
            let installed = manifest_version(&dir);
            let latest = p
                .get("version")
                .and_then(|x| x.as_str())
                .map(str::to_string);
            let (update_available, note) = match (&installed, &latest) {
                (Some(i), Some(l)) => (Some(i != l), None),
                _ => (None, Some("No version on one side to compare.".to_string())),
            };
            plugins.push(PluginUpdateStatus {
                plugin_id: format!("{pname}@{name}"),
                scope: "user".into(),
                installed_version: installed,
                latest_version: latest,
                update_available,
                note,
            });
        }
        let update_available = plugins.iter().any(|p| p.update_available == Some(true));
        out.push(MarketplaceUpdateStatus {
            harness_id: "antigravity".into(),
            name,
            source_url: String::new(),
            source_kind: "built-in".into(),
            catalog_behind: None,
            note: Some("Built into Antigravity; it refreshes this catalog itself.".into()),
            plugins,
            update_available,
        });
    }
    out
}

/// Runs the check. `remote_head` asks a remote for its HEAD; tests inject a fake.
pub fn check_marketplace_updates(
    req: &UpdateCheck<'_>,
    remote_head: &(dyn Fn(&str) -> Option<String> + Sync),
) -> MarketplaceUpdatesResult {
    let mut warnings = Vec::new();
    let known: BTreeMap<String, KnownMarketplace> =
        match std::fs::read_to_string(req.claude_dir.join("plugins/known_marketplaces.json")) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| {
                warnings.push("Couldn't parse Claude Code's known_marketplaces.json.".into());
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
    let installed: InstalledFile =
        match std::fs::read_to_string(req.claude_dir.join("plugins/installed_plugins.json")) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| {
                warnings.push("Couldn't parse Claude Code's installed_plugins.json.".into());
                InstalledFile {
                    plugins: BTreeMap::new(),
                }
            }),
            Err(_) => InstalledFile {
                plugins: BTreeMap::new(),
            },
        };

    let mut cache: RemoteCache = std::fs::read_to_string(req.cache_path)
        .ok()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default();
    let stale = req.force_remote
        || cache
            .checked_at
            .as_deref()
            .and_then(|t| time::OffsetDateTime::parse(t, &Rfc3339).ok())
            .is_none_or(|t| (req.now - t).whole_seconds() >= REMOTE_CHECK_INTERVAL_SECS);

    let cached_heads = cache.heads.clone();
    let cached_failed = cache.failed.clone();
    let one = |name: &String, km: &KnownMarketplace| -> (MarketplaceUpdateStatus, RemoteAsk) {
        let mut ask = RemoteAsk::NotAsked;
        let src = km.source.as_ref();
        let source_kind = src
            .and_then(|s| s.get("source"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let raw_url = match source_kind.as_str() {
            "github" => src
                .and_then(|s| s.get("repo"))
                .and_then(|v| v.as_str())
                .map(|r| format!("https://github.com/{r}.git")),
            "directory" => src
                .and_then(|s| s.get("path"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            _ => src
                .and_then(|s| s.get("url"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
        };
        let root = km.install_location.as_deref().map(PathBuf::from);
        let catalog = root.as_deref().map(read_catalog).unwrap_or_default();
        let clone = root.as_deref().filter(|r| r.join(".git").exists());

        let mut st = MarketplaceUpdateStatus {
            harness_id: "claude-code".into(),
            name: name.clone(),
            source_url: raw_url
                .as_deref()
                .map(|u| {
                    if source_kind == "directory" {
                        u.to_string()
                    } else {
                        redact_url(u)
                    }
                })
                .unwrap_or_default(),
            source_kind: source_kind.clone(),
            catalog_behind: None,
            note: None,
            plugins: Vec::new(),
            update_available: false,
        };

        if source_kind == "directory" {
            st.note = Some("Local folder; it is always current.".into());
        } else if let (Some(dir), Some(url)) = (clone, raw_url.as_deref()) {
            let (behind, note, a) = compare_remote(
                dir,
                url,
                name,
                stale,
                &cached_heads,
                &cached_failed,
                remote_head,
            );
            st.catalog_behind = behind;
            st.note = note;
            ask = a;
        } else {
            st.note = Some("Not a git clone, so Skilldeck can't compare it with its remote; Claude Code updates it itself.".into());
        }

        let suffix = format!("@{name}");
        for (id, entries) in &installed.plugins {
            if !id.ends_with(&suffix) {
                continue;
            }
            for e in entries {
                st.plugins.push(plugin_status(id, e, &catalog, clone));
            }
        }
        st.update_available = st.catalog_behind == Some(true)
            || st.plugins.iter().any(|p| p.update_available == Some(true));
        (st, ask)
    };

    // Each marketplace spawns several git processes; check them side by side.
    let (codex_mps, codex_installed) = match req.codex_home {
        Some(h) => (
            crate::codex_plugins::read_codex_config(h).0,
            crate::codex_plugins::codex_installed_plugins(h),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let codex_one = |m: &crate::codex_plugins::CodexMarketplace| {
        codex_marketplace_status(
            m,
            &codex_installed,
            stale,
            &cached_heads,
            &cached_failed,
            remote_head,
        )
    };
    let joined: Vec<JobResult> = std::thread::scope(|sc| {
        let claude: Vec<_> = known
            .iter()
            .map(|(n, km)| (n.clone(), n.clone(), sc.spawn(move || one(n, km))))
            .collect();
        let codex: Vec<_> = codex_mps
            .iter()
            .map(|m| {
                (
                    m.name.clone(),
                    format!("codex:{}", m.name),
                    sc.spawn(move || codex_one(m)),
                )
            })
            .collect();
        claude
            .into_iter()
            .chain(codex)
            .map(|(n, k, h)| (n, k, h.join()))
            .collect()
    });
    let mut fresh_heads = BTreeMap::new();
    let mut failed = Vec::new();
    let mut marketplaces = Vec::new();
    for (name, key, res) in joined {
        match res {
            Ok((st, ask)) => {
                match ask {
                    RemoteAsk::Got(h) => {
                        fresh_heads.insert(key, h);
                    }
                    RemoteAsk::Failed => failed.push(key),
                    RemoteAsk::NotAsked => {}
                }
                marketplaces.push(st);
            }
            Err(_) => warnings.push(format!(
                "Checking the {name} marketplace failed unexpectedly."
            )),
        }
    }

    if let Some(g) = req.gemini_home {
        marketplaces.extend(antigravity_statuses(g));
    }

    // If every remote we asked failed (offline), don't stamp the check as done: retry next refresh.
    let all_failed = !failed.is_empty() && fresh_heads.is_empty();
    if stale && !all_failed {
        cache = RemoteCache {
            checked_at: req.now.format(&Rfc3339).ok(),
            heads: fresh_heads,
            failed,
        };
        if let Some(parent) = req.cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&cache) {
            let _ = std::fs::write(req.cache_path, json);
        }
    }

    MarketplaceUpdatesResult {
        marketplaces,
        remote_checked_at: cache.checked_at,
        remote_checked_now: stale,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?} failed", args);
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    /// A Claude config with one git marketplace `mp` holding plugins `a` (./a) and `b` (./b, v1.0.0).
    fn fixture(tmp: &Path) -> (PathBuf, PathBuf, String) {
        let claude = tmp.join(".claude");
        let clone = claude.join("plugins/marketplaces/mp");
        write(
            &clone.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"a","source":"./a"},{"name":"b","source":"./b","version":"1.0.0"}]}"#,
        );
        write(&clone.join("a/SKILL.md"), "a1");
        write(&clone.join("b/SKILL.md"), "b1");
        run(&clone, &["init", "-q"]);
        run(&clone, &["add", "-A"]);
        run(&clone, &["commit", "-qm", "one"]);
        let sha = run(&clone, &["rev-parse", "HEAD"]);
        write(
            &claude.join("plugins/known_marketplaces.json"),
            &format!(
                r#"{{"mp":{{"source":{{"source":"git","url":"https://user:secret@example.com/mp.git"}},"installLocation":{}}}}}"#,
                serde_json::to_string(&clone).unwrap()
            ),
        );
        write(
            &claude.join("plugins/installed_plugins.json"),
            &format!(
                r#"{{"version":2,"plugins":{{"a@mp":[{{"scope":"user","version":"{}","gitCommitSha":"{sha}"}}],"b@mp":[{{"scope":"user","version":"1.0.0","gitCommitSha":"{sha}"}}]}}}}"#,
                &sha[..12]
            ),
        );
        (claude, clone, sha)
    }

    fn check(
        claude: &Path,
        cache: &Path,
        now: &str,
        force: bool,
        remote: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> MarketplaceUpdatesResult {
        check_marketplace_updates(
            &UpdateCheck {
                claude_dir: claude,
                codex_home: None,
                gemini_home: None,
                cache_path: cache,
                now: time::OffsetDateTime::parse(now, &Rfc3339).unwrap(),
                force_remote: force,
            },
            remote,
        )
    }

    #[test]
    fn plugin_updates_follow_its_own_folder_and_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, clone, sha) = fixture(tmp.path());
        let cache = tmp.path().join("cache.json");
        let same = |_: &str| None;

        let r = check(&claude, &cache, "2026-12-08T00:00:00Z", false, &same);
        let p = &r.marketplaces[0].plugins;
        assert_eq!(
            p.iter().map(|x| x.update_available).collect::<Vec<_>>(),
            vec![Some(false), Some(false)]
        );

        // Negative: a commit touching only b's folder must not flag a.
        write(&clone.join("b/SKILL.md"), "b2");
        run(&clone, &["commit", "-qam", "b only"]);
        let r = check(&claude, &cache, "2026-12-08T00:00:00Z", false, &same);
        assert_eq!(
            r.marketplaces[0].plugins[0].update_available,
            Some(false),
            "a unchanged"
        );
        // b compares declared versions (still 1.0.0), not commits.
        assert_eq!(r.marketplaces[0].plugins[1].update_available, Some(false));

        // Positive: a's folder changes -> a has an update; b's catalog version bumps -> b too.
        write(&clone.join("a/SKILL.md"), "a2");
        write(
            &clone.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"a","source":"./a"},{"name":"b","source":"./b","version":"1.1.0"}]}"#,
        );
        run(&clone, &["commit", "-qam", "a and b"]);
        let r = check(&claude, &cache, "2026-12-08T00:00:00Z", false, &same);
        let p = &r.marketplaces[0].plugins;
        assert_eq!(p[0].update_available, Some(true));
        assert_eq!(p[1].update_available, Some(true));
        assert_eq!(p[1].latest_version.as_deref(), Some("1.1.0"));
        assert!(r.marketplaces[0].update_available);
        assert!(!sha.is_empty());
    }

    #[test]
    fn shallow_clone_without_installed_commit_compares_heads_only_for_whole_repo_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, clone, _) = fixture(tmp.path());
        write(
            &clone.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"a","source":"./"},{"name":"b","source":"./b"}]}"#,
        );
        run(&clone, &["commit", "-qam", "whole-repo a"]);
        let missing = "0123456789abcdef0123456789abcdef01234567";
        write(
            &claude.join("plugins/installed_plugins.json"),
            &format!(
                r#"{{"plugins":{{"a@mp":[{{"version":"0123456789ab","gitCommitSha":"{missing}"}}],"b@mp":[{{"version":"0123456789ab","gitCommitSha":"{missing}"}}]}}}}"#
            ),
        );
        let r = check(
            &claude,
            &tmp.path().join("c.json"),
            "2026-12-08T00:00:00Z",
            false,
            &|_| None,
        );
        let p = &r.marketplaces[0].plugins;
        assert_eq!(
            p[0].update_available,
            Some(true),
            "whole-repo plugin behind HEAD"
        );
        assert_eq!(p[0].latest_version.as_ref().map(String::len), Some(12));
        // Negative: a sub-folder plugin can't be judged without the installed commit.
        assert_eq!(p[1].update_available, None);
        assert!(
            p[1].note
                .as_deref()
                .unwrap()
                .contains("isn't in the catalog clone")
        );

        // And when the installed commit *is* HEAD, a whole-repo plugin is current.
        let head = run(&clone, &["rev-parse", "HEAD"]);
        write(
            &claude.join("plugins/installed_plugins.json"),
            &format!(
                r#"{{"plugins":{{"a@mp":[{{"version":"{}","gitCommitSha":"{head}"}}]}}}}"#,
                &head[..12]
            ),
        );
        let r = check(
            &claude,
            &tmp.path().join("c.json"),
            "2026-12-08T00:00:00Z",
            false,
            &|_| None,
        );
        assert_eq!(r.marketplaces[0].plugins[0].update_available, Some(false));
    }

    #[test]
    fn unreachable_or_unchecked_remotes_never_read_as_up_to_date() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, _, _) = fixture(tmp.path());
        let cache = tmp.path().join("c.json");
        let calls = AtomicUsize::new(0);
        let offline = |_: &str| {
            calls.fetch_add(1, Ordering::SeqCst);
            None
        };
        // Offline: says so, and the check is not stamped as done, so the next refresh retries.
        let r = check(&claude, &cache, "2026-12-08T00:00:00Z", false, &offline);
        assert_eq!(r.marketplaces[0].catalog_behind, None);
        assert!(
            r.marketplaces[0]
                .note
                .as_deref()
                .unwrap()
                .contains("Couldn't reach")
        );
        assert_eq!(r.remote_checked_at, None);
        check(&claude, &cache, "2026-12-08T01:00:00Z", false, &offline);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "all-failed check is retried"
        );

        // A cache written by another marketplace's success, without a head for this one: explains itself.
        std::fs::write(
            &cache,
            r#"{"checked_at":"2026-12-08T00:00:00Z","heads":{"other":"abc"},"failed":[]}"#,
        )
        .unwrap();
        let r = check(&claude, &cache, "2026-12-08T02:00:00Z", false, &offline);
        assert_eq!(r.marketplaces[0].catalog_behind, None);
        assert_eq!(
            r.marketplaces[0].note.as_deref(),
            Some("Not compared with its remote yet. Use Check now.")
        );
        // A cached failure keeps its message within the day.
        std::fs::write(
            &cache,
            r#"{"checked_at":"2026-12-08T00:00:00Z","heads":{"other":"abc"},"failed":["mp"]}"#,
        )
        .unwrap();
        let r = check(&claude, &cache, "2026-12-08T03:00:00Z", false, &offline);
        assert!(
            r.marketplaces[0]
                .note
                .as_deref()
                .unwrap()
                .contains("Couldn't reach")
        );
    }

    #[test]
    fn malformed_installed_commit_ids_are_never_compared() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, clone, _) = fixture(tmp.path());
        write(
            &clone.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"a","source":"./"}]}"#,
        );
        run(&clone, &["commit", "-qam", "whole"]);
        let head = run(&clone, &["rev-parse", "HEAD"]);
        for bad in ["", &head[..1], "zzzzzzzzzz"] {
            write(
                &claude.join("plugins/installed_plugins.json"),
                &format!(r#"{{"plugins":{{"a@mp":[{{"version":"x","gitCommitSha":"{bad}"}}]}}}}"#),
            );
            let r = check(
                &claude,
                &tmp.path().join("c.json"),
                "2026-12-08T00:00:00Z",
                false,
                &|_| None,
            );
            let p = &r.marketplaces[0].plugins[0];
            assert_eq!(p.update_available, None, "sha {bad:?} must not be compared");
            assert!(p.note.as_deref().unwrap().contains("isn't valid"));
        }
    }

    #[test]
    fn codex_marketplaces_compare_versions_only_where_the_catalog_can_know_them() {
        let tmp = tempfile::tempdir().unwrap();
        let codex = tmp.path().join(".codex");
        let claude = tmp.path().join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        let rt = tmp.path().join("codex-runtimes/rt");
        write(
            &codex.join("config.toml"),
            &format!(
                "[marketplaces.pony]
source_type = \"git\"
source = \"https://github.com/o/pony.git\"
             [marketplaces.dna]
source_type = \"git\"
source = \"https://user:tok@example.com/dna.git\"
             [marketplaces.rt]
source_type = \"local\"
source = '{}'
             [plugins.\"pony@pony\"]
enabled = true
[plugins.\"snow@dna\"]
enabled = true
[plugins.\"pdf@rt\"]
enabled = true
",
                rt.display()
            ),
        );
        // pony: the plugin is the marketplace repo; its manifest says 5.4.0, installed 5.3.3.
        let pony = codex.join(".tmp/marketplaces/pony");
        write(
            &pony.join(".agents/plugins/marketplace.json"),
            r#"{"plugins":[{"name":"pony","source":{"source":"url","url":"https://github.com/o/pony"}}]}"#,
        );
        write(
            &pony.join(".codex-plugin/plugin.json"),
            r#"{"name":"pony","version":"5.4.0"}"#,
        );
        run(&pony, &["init", "-q"]);
        run(&pony, &["add", "-A"]);
        run(&pony, &["commit", "-qm", "c"]);
        write(
            &codex.join("plugins/cache/pony/pony/5.3.3/skills/x/SKILL.md"),
            "x",
        );
        // dna: plugin from another repository, no version anywhere -> can't tell.
        let dna = codex.join(".tmp/marketplaces/dna");
        write(
            &dna.join(".claude-plugin/marketplace.json"),
            r#"{"plugins":[{"name":"snow","source":{"source":"url","url":"https://example.com/snow.git"}}]}"#,
        );
        write(
            &dna.join(".claude-plugin/plugin.json"),
            r#"{"version":"9.9.9"}"#,
        );
        run(&dna, &["init", "-q"]);
        run(&dna, &["add", "-A"]);
        run(&dna, &["commit", "-qm", "c"]);
        write(
            &codex.join("plugins/cache/dna/snow/0.2.6/skills/s/SKILL.md"),
            "x",
        );
        // rt: shipped local catalog read in place.
        write(
            &rt.join(".agents/plugins/marketplace.json"),
            r#"{"plugins":[{"name":"pdf","source":{"source":"local","path":"./plugins/pdf"}}]}"#,
        );
        write(&rt.join("plugins/pdf/skills/p/SKILL.md"), "x");

        let r = check_marketplace_updates(
            &UpdateCheck {
                claude_dir: &claude,
                codex_home: Some(&codex),
                gemini_home: None,
                cache_path: &tmp.path().join("c.json"),
                now: time::OffsetDateTime::parse("2026-12-08T00:00:00Z", &Rfc3339).unwrap(),
                force_remote: false,
            },
            &|_| None,
        );
        let by: BTreeMap<_, _> = r
            .marketplaces
            .iter()
            .map(|m| (m.name.as_str(), m))
            .collect();
        let pony = by["pony"];
        assert_eq!(pony.harness_id, "codex");
        assert_eq!(pony.plugins[0].update_available, Some(true));
        assert_eq!(pony.plugins[0].latest_version.as_deref(), Some("5.4.0"));
        // Negative: snow is another repo; the marketplace clone's 9.9.9 must not be used.
        let snow = &by["dna"].plugins[0];
        assert_eq!(snow.update_available, None);
        assert_eq!(snow.latest_version, None);
        assert!(snow.note.as_deref().unwrap().contains("its own repository"));
        assert!(
            !serde_json::to_string(&r).unwrap().contains("tok"),
            "credentials redacted"
        );
        assert_eq!(by["rt"].plugins[0].update_available, Some(false));
        assert!(by["rt"].note.is_some());
    }

    #[test]
    fn antigravity_built_in_catalogs_list_only_installed_plugins_and_never_claim_a_remote_check() {
        let tmp = tempfile::tempdir().unwrap();
        let g = tmp.path().join(".gemini");
        write(
            &g.join("antigravity-cli/cache/marketplaces/official/marketplace.json"),
            r#"{"plugins":[{"name":"x","version":"2.0.0"},{"name":"y","version":"1.0.0"}]}"#,
        );
        write(
            &g.join("config/plugins/x/.claude-plugin/plugin.json"),
            r#"{"version":"1.0.0"}"#,
        );
        let got = antigravity_statuses(&g);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].harness_id, "antigravity");
        assert_eq!(
            got[0].catalog_behind, None,
            "Skilldeck never checks Antigravity's catalogs remotely"
        );
        assert!(got[0].note.is_some());
        assert_eq!(
            got[0].plugins.len(),
            1,
            "y isn't installed, so it isn't listed"
        );
        assert_eq!(got[0].plugins[0].update_available, Some(true));
        assert!(got[0].update_available);
    }

    #[test]
    fn remotes_are_asked_at_most_once_a_day_unless_forced() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, clone, sha) = fixture(tmp.path());
        let cache = tmp.path().join("cache.json");
        let calls = AtomicUsize::new(0);
        let behind = |_: &str| {
            calls.fetch_add(1, Ordering::SeqCst);
            Some("f".repeat(40))
        };

        let r = check(&claude, &cache, "2026-12-08T00:00:00Z", false, &behind);
        assert_eq!(
            (calls.load(Ordering::SeqCst), r.remote_checked_now),
            (1, true)
        );
        assert_eq!(r.marketplaces[0].catalog_behind, Some(true));

        // Negative: 23h later the cached answer is reused; no network call.
        let r = check(&claude, &cache, "2026-12-08T23:00:00Z", false, &behind);
        assert_eq!(
            (calls.load(Ordering::SeqCst), r.remote_checked_now),
            (1, false)
        );
        assert_eq!(
            r.marketplaces[0].catalog_behind,
            Some(true),
            "cached head still compared"
        );

        // A day later, or when forced, it asks again.
        check(&claude, &cache, "2026-12-09T00:00:01Z", false, &behind);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let same = |_: &str| Some(sha.clone());
        let r = check(&claude, &cache, "2026-12-09T00:00:02Z", true, &same);
        assert_eq!(r.marketplaces[0].catalog_behind, Some(false));
        assert!(clone.exists());
    }

    #[test]
    fn source_urls_never_carry_credentials_and_odd_sources_say_why() {
        let tmp = tempfile::tempdir().unwrap();
        let (claude, _, _) = fixture(tmp.path());
        let r = check(
            &claude,
            &tmp.path().join("c.json"),
            "2026-12-08T00:00:00Z",
            false,
            &|_| None,
        );
        let json = serde_json::to_string(&r).unwrap();
        assert!(
            !json.contains("secret") && !json.contains("user:"),
            "{json}"
        );
        assert_eq!(
            r.marketplaces[0].note.as_deref(),
            Some("Couldn't reach the catalog's remote on the last check.")
        );
        assert_eq!(r.marketplaces[0].catalog_behind, None);

        // A github source that isn't a git clone can't be compared, and says so.
        write(
            &claude.join("plugins/known_marketplaces.json"),
            r#"{"official":{"source":{"source":"github","repo":"o/r"},"installLocation":"C:/nowhere"}}"#,
        );
        let r = check(
            &claude,
            &tmp.path().join("c2.json"),
            "2026-12-08T00:00:00Z",
            true,
            &|_| Some("x".into()),
        );
        assert_eq!(r.marketplaces[0].catalog_behind, None);
        assert!(
            r.marketplaces[0]
                .note
                .as_deref()
                .unwrap()
                .contains("Not a git clone")
        );
        assert!(!r.marketplaces[0].update_available);
    }
}
