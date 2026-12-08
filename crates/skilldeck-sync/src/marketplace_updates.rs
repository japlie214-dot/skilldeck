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
    pub cache_path: &'a Path,
    pub now: time::OffsetDateTime,
    pub force_remote: bool,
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
            let local = git_stdout(dir, &["rev-parse", "HEAD"]);
            let remote = if stale {
                let h = remote_head(url);
                ask = match &h {
                    Some(h) => RemoteAsk::Got(h.clone()),
                    None => RemoteAsk::Failed,
                };
                h
            } else {
                cached_heads.get(name).cloned()
            };
            // Every path that can't compare says why; nothing silently reads as "up to date".
            match (local, remote) {
                (Some(l), Some(r)) => st.catalog_behind = Some(l != r),
                (None, _) => st.note = Some("Couldn't read the catalog clone's commit.".into()),
                (Some(_), None) if stale || cached_failed.contains(name) => {
                    st.note = Some("Couldn't reach the catalog's remote on the last check.".into())
                }
                (Some(_), None) => {
                    st.note = Some("Not compared with its remote yet. Use Check now.".into())
                }
            }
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
    let joined: Vec<_> = std::thread::scope(|sc| {
        let handles: Vec<_> = known
            .iter()
            .map(|(n, km)| (n, sc.spawn(move || one(n, km))))
            .collect();
        handles
            .into_iter()
            .map(|(n, h)| (n.clone(), h.join()))
            .collect()
    });
    let mut fresh_heads = BTreeMap::new();
    let mut failed = Vec::new();
    let mut marketplaces = Vec::new();
    for (name, res) in joined {
        match res {
            Ok((st, ask)) => {
                match ask {
                    RemoteAsk::Got(h) => {
                        fresh_heads.insert(st.name.clone(), h);
                    }
                    RemoteAsk::Failed => failed.push(st.name.clone()),
                    RemoteAsk::NotAsked => {}
                }
                marketplaces.push(st);
            }
            Err(_) => warnings.push(format!(
                "Checking the {name} marketplace failed unexpectedly."
            )),
        }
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
