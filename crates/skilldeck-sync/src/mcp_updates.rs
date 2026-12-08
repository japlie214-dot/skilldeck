//! Version, health and update check for MCP servers registered in each agent's config.
//!
//! For each registration Skilldeck works out how the launched program was installed, from files
//! already on disk (pip `*.dist-info`, uv tool receipts, npm `package.json`):
//! - **Installed version**: from that package metadata, never guessed from the file name.
//! - **Starts?**: only a package's own entry point is run, as `<entry point> --version` with a
//!   short timeout, no stdin and only system environment variables (never the server's env
//!   values). Interpreters (`python`, `node`, `docker`…) and programs Skilldeck can't place are
//!   never run: a GUI app or a server script could do anything with an extra argument.
//! - **Latest version**: PyPI or npm, asked at most once a day unless forced. The `--version`
//!   run is repeated daily too, and as soon as the program file changes.
//!
//! Updating is left to the installer's own command (`python -m pip install --upgrade`,
//! `uv tool upgrade`, `npm install -g <pkg>@latest`); `uvx` / `npx` fetch the newest version on
//! every start, so they only report a pin.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use time::format_description::well_known::Rfc3339;

use crate::marketplace::{NativeCliCommandSpec, format_display_command};
use crate::mcp::McpServerEntry;

/// Latest versions are asked for at most once per this many seconds unless forced.
pub const LATEST_CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const DETAIL_MAX: usize = 200;

/// Programs that run something else; their own version says nothing about the server.
const INTERPRETERS: &[&str] = &[
    "python", "python3", "pythonw", "py", "node", "deno", "bun", "java", "ruby", "php", "perl",
    "docker", "podman", "cmd", "powershell", "pwsh", "bash", "sh", "zsh", "uv", "npm", "pnpm",
    "yarn", "dotnet", "go", "cargo",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpUpdateStatus {
    /// The registration this describes (same values as `McpServerEntry`).
    pub runtime: String,
    pub name: String,
    pub scope: String,
    /// `pip` | `uv_tool` | `npm_global` | `uvx` | `npx` | `script` | `remote` | `unknown`
    pub installer: String,
    pub package: Option<String>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    /// `None` when Skilldeck can't tell; `note` says why.
    pub update_available: Option<bool>,
    /// `starts` | `fails` | `not_checked`
    pub health: String,
    /// First line the program printed (or why it couldn't start).
    pub health_detail: Option<String>,
    /// The command Update runs, for display. `None` when there is nothing Skilldeck can run.
    pub upgrade_command: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpUpdatesResult {
    pub servers: Vec<McpUpdateStatus>,
    /// When PyPI / npm were last asked (RFC 3339), if ever.
    pub checked_at: Option<String>,
    pub checked_now: bool,
    pub warnings: Vec<String>,
}

/// Where installers keep things; injectable so tests never read the real home.
#[derive(Debug, Clone, Default)]
pub struct InstallerRoots {
    /// Folders holding one sub-folder per uv tool (each with `uv-receipt.toml`).
    pub uv_tool_dirs: Vec<PathBuf>,
    /// Folders where `uv tool` / pipx put entry points (`~/.local/bin`).
    pub tool_bin_dirs: Vec<PathBuf>,
    /// PATH, to resolve bare commands and find `uv` / `npm`.
    pub path_dirs: Vec<PathBuf>,
    /// Agents installed as packaged (Store / MSIX) apps: runtime → the app's private AppData
    /// (`%LOCALAPPDATA%\Packages\<app>\LocalCache`). What the app installs into AppData lands
    /// there; only the app sees it at the usual path.
    pub app_stores: Vec<(String, PathBuf)>,
    /// The real `%APPDATA%` and `%LOCALAPPDATA%`, to map a path into an app's private copy.
    pub roaming: Option<PathBuf>,
    pub local: Option<PathBuf>,
}

impl InstallerRoots {
    pub fn detect() -> Self {
        let home = skilldeck_core::user_home_dir();
        let mut uv_tool_dirs = Vec::new();
        if let Some(d) = std::env::var_os("UV_TOOL_DIR").filter(|v| !v.is_empty()) {
            uv_tool_dirs.push(PathBuf::from(d));
        }
        if let Some(d) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            uv_tool_dirs.push(PathBuf::from(d).join("uv").join("tools"));
        }
        if let Some(h) = &home {
            uv_tool_dirs.push(h.join(".local/share/uv/tools"));
        }
        let mut tool_bin_dirs = Vec::new();
        if let Some(d) = std::env::var_os("UV_TOOL_BIN_DIR").filter(|v| !v.is_empty()) {
            tool_bin_dirs.push(PathBuf::from(d));
        }
        if let Some(h) = &home {
            tool_bin_dirs.push(h.join(".local").join("bin"));
        }
        let path_dirs = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let env_dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let local = env_dir("LOCALAPPDATA");
        let mut app_stores = Vec::new();
        // Claude Desktop from the Microsoft Store / MSIX: Packages\Claude_<publisher id>.
        if let Some(l) = &local
            && let Ok(rd) = std::fs::read_dir(l.join("Packages"))
        {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("Claude_") && e.path().join("LocalCache").is_dir() {
                    app_stores.push(("claude-desktop".to_string(), e.path().join("LocalCache")));
                }
            }
        }
        Self {
            uv_tool_dirs,
            tool_bin_dirs,
            path_dirs,
            app_stores,
            roaming: env_dir("APPDATA"),
            local,
        }
    }

    fn app_store(&self, runtime: &str) -> Option<&Path> {
        self.app_stores.iter().find(|(r, _)| r == runtime).map(|(_, p)| p.as_path())
    }

    /// The same path inside an app's private AppData, when it exists there.
    fn private_copy(&self, store: &Path, p: &Path) -> Option<PathBuf> {
        let ps = p.to_string_lossy();
        for (base, sub) in [(&self.roaming, "Roaming"), (&self.local, "Local")] {
            let Some(b) = base else { continue };
            let bs = b.to_string_lossy();
            let bs = bs.trim_end_matches(['\\', '/']);
            // Windows paths compare without case.
            if ps.len() > bs.len()
                && ps.is_char_boundary(bs.len())
                && ps[..bs.len()].eq_ignore_ascii_case(bs)
                && ps[bs.len()..].starts_with(['\\', '/'])
            {
                let rest = Path::new(ps[bs.len()..].trim_start_matches(['\\', '/']));
                // Plain folder names only: a `..` or a drive in the rest could leave the store.
                if !rest
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    return None;
                }
                let mapped = store.join(sub).join(rest);
                return mapped.is_file().then_some(mapped);
            }
        }
        None
    }
}

/// The uv a packaged app installed for itself (`pip install --user uv` inside it), if any.
fn app_uv(store: &Path) -> Option<PathBuf> {
    for sub in ["Roaming", "Local"] {
        let Ok(rd) = std::fs::read_dir(store.join(sub).join("Python")) else { continue };
        for e in rd.flatten() {
            let uv = e.path().join("Scripts").join("uv.exe");
            if uv.is_file() {
                return Some(uv);
            }
        }
    }
    None
}

/// True when a launcher's built-in path points into the store by its full path, so it also
/// works outside the app (uv run from outside writes those; the app's own uv writes the short
/// `%APPDATA%` path that only resolves inside it).
fn launcher_points_into(launcher: &Path, store: &Path) -> bool {
    let Ok(bytes) = std::fs::read(launcher) else { return false };
    let hay = String::from_utf8_lossy(&bytes).to_lowercase().replace('/', "\\");
    let needle = store.to_string_lossy().to_lowercase().replace('/', "\\");
    !needle.is_empty() && hay.contains(&needle)
}

/// What a packaged app installed for itself lives in its private AppData. A uv tool there is
/// updated with the app's own uv, pointed at the app's tool, bin and cache folders, so the same
/// copy the app runs is the one updated and no second uv is needed. Its launcher is run for the
/// health check only once it points into the store by full path (otherwise it only works inside
/// the app). pip installs there are read, not run or updated.
fn inside_app(mut i: Installer, agent: &str, pin: Option<&str>, store: &Path, launcher: &Path) -> Installer {
    i.entry_point = None;
    i.upgrade = None;
    i.upgrade_env = vec![];
    let pkg = i.package.clone().unwrap_or_default();
    let uv = (i.kind == "uv_tool").then(|| app_uv(store)).flatten();
    if let (Some(uv), Some(bin)) = (uv, launcher.parent()) {
        // `upgrade` keeps a pin; a forced reinstall moves to the newest release.
        let args: Vec<String> = match pin {
            Some(_) => vec!["tool".into(), "install".into(), "--force".into(), pkg.clone()],
            None => vec!["tool".into(), "upgrade".into(), pkg.clone()],
        };
        let path = |p: PathBuf| p.to_string_lossy().into_owned();
        i.upgrade_env = vec![
            ("UV_TOOL_DIR".into(), path(store.join("Roaming").join("uv").join("tools"))),
            ("UV_TOOL_BIN_DIR".into(), path(bin.to_path_buf())),
            ("UV_CACHE_DIR".into(), path(store.join("Local").join("uv").join("cache"))),
        ];
        i.upgrade = Some((uv, args));
        if launcher_points_into(launcher, store) {
            i.entry_point = Some(launcher.to_path_buf());
        }
        let pinned = pin
            .map(|p| format!(" It was installed pinned to {p}; Update reinstalls the newest release."))
            .unwrap_or_default();
        i.note = Some(format!(
            "Installed from inside {agent}, in its private app folder. Update runs {agent}'s own uv on that folder; quit {agent} first if this server is running.{pinned}"
        ));
        return i;
    }
    let how = match (i.kind, pin) {
        ("uv_tool", Some(p)) => format!(
            " It was installed pinned to {p}, so ask Claude in {agent} to run `uv tool install --force {pkg}`."
        ),
        ("uv_tool", None) => format!(" To update, ask Claude in {agent} to run `uv tool upgrade {pkg}`."),
        ("pip", _) => format!(" To update, ask Claude in {agent} to run `pip install --upgrade {pkg}`."),
        _ => String::new(),
    };
    i.note = Some(format!(
        "Installed from inside {agent}, in its private app folder. Skilldeck reads its version there but doesn't run or update it.{how}"
    ));
    i
}

/// How one launch command was installed, worked out from disk alone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Installer {
    pub kind: &'static str,
    pub package: Option<String>,
    pub installed_version: Option<String>,
    /// `pypi` | `npm`: where the latest version is published.
    pub registry: Option<&'static str>,
    /// The version pinned in the agent's config (uvx / npx).
    pub pin: Option<String>,
    /// A package's own entry point, safe to run with `--version`.
    pub entry_point: Option<PathBuf>,
    pub upgrade: Option<(PathBuf, Vec<String>)>,
    /// Environment the upgrade needs (uv's tool, bin and cache folders for a packaged app).
    pub upgrade_env: Vec<(String, String)>,
    pub note: Option<String>,
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    norm(a) == norm(b)
}

fn is_under(p: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| {
        let mut s = p.to_string_lossy().replace('\\', "/").to_lowercase();
        if !s.ends_with('/') {
            s.push('/');
        }
        s
    };
    norm(p).starts_with(&norm(dir))
}

/// Finds a bare command on PATH the way a shell would (Windows tries PATHEXT-style suffixes).
fn which(cmd: &str, path_dirs: &[PathBuf]) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    for d in path_dirs {
        for e in exts {
            let p = d.join(format!("{cmd}{e}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn valid_pypi_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with(['-', '.'])
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn valid_npm_name(s: &str) -> bool {
    let body = |b: &str| {
        !b.is_empty()
            && !b.starts_with(['-', '.', '_'])
            && b.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-._~".contains(c))
    };
    if s.len() > 214 {
        return false;
    }
    match s.strip_prefix('@') {
        Some(rest) => matches!(rest.split_once('/'), Some((scope, name)) if body(scope) && body(name)),
        None => body(s),
    }
}

/// `name==1.2` / `name@1.2` → (`name`, `Some("1.2")`), extras (`name[cli]`) dropped.
fn split_pypi_spec(spec: &str) -> (String, Option<String>) {
    let (name, pin) = match spec.split_once("==").or_else(|| spec.split_once('@')) {
        Some((n, v)) => (n, Some(v.trim().to_string()).filter(|v| !v.is_empty() && v != "latest")),
        None => (spec, None),
    };
    let name = name.split('[').next().unwrap_or(name).trim();
    (name.to_string(), pin)
}

/// `@scope/name@1.2` → (`@scope/name`, `Some("1.2")`).
fn split_npm_spec(spec: &str) -> (String, Option<String>) {
    match spec[1.min(spec.len())..].rfind('@').map(|i| i + 1) {
        Some(i) if i > 0 && i < spec.len() => {
            let v = &spec[i + 1..];
            let pin = Some(v.to_string()).filter(|v| !v.is_empty() && v != "latest");
            (spec[..i].to_string(), pin)
        }
        _ => (spec.to_string(), None),
    }
}

/// First argument that isn't a flag, skipping the values of the flags listed in `takes_value`.
fn first_positional<'a>(args: &'a [String], takes_value: &[&str]) -> Option<&'a str> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if takes_value.contains(&a.as_str()) {
            it.next();
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        return Some(a);
    }
    None
}

fn flag_value<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if names.contains(&a.as_str()) {
            return it.next().map(String::as_str);
        }
        for n in names {
            if let Some(v) = a.strip_prefix(&format!("{n}=")) {
                return Some(v);
            }
        }
    }
    None
}

fn uvx_installer(args: &[String]) -> Installer {
    let spec = flag_value(args, &["--from"])
        .or_else(|| first_positional(args, &["--with", "--python", "-p", "--index", "--index-url"]));
    let Some(spec) = spec else {
        return Installer {
            kind: "uvx",
            note: Some("Couldn't find the package name in the uvx arguments.".into()),
            ..Default::default()
        };
    };
    let (name, pin) = split_pypi_spec(spec);
    if !valid_pypi_name(&name) {
        return Installer {
            kind: "uvx",
            note: Some("The uvx package isn't a plain PyPI name (a path or URL).".into()),
            ..Default::default()
        };
    }
    Installer {
        kind: "uvx",
        note: Some(match &pin {
            Some(v) => format!("uvx runs the version pinned in the agent's config ({v})."),
            None => "uvx fetches the newest version each time it starts.".into(),
        }),
        installed_version: pin.clone(),
        registry: Some("pypi"),
        package: Some(name),
        pin,
        ..Default::default()
    }
}

fn npx_installer(args: &[String]) -> Installer {
    let spec = flag_value(args, &["-p", "--package"])
        .or_else(|| first_positional(args, &["--registry", "--cache", "-c", "--call"]));
    let Some(spec) = spec else {
        return Installer {
            kind: "npx",
            note: Some("Couldn't find the package name in the npx arguments.".into()),
            ..Default::default()
        };
    };
    let (name, pin) = split_npm_spec(spec);
    if !valid_npm_name(&name) {
        return Installer {
            kind: "npx",
            note: Some("The npx package isn't a plain npm name (a path or URL).".into()),
            ..Default::default()
        };
    }
    Installer {
        kind: "npx",
        note: Some(match &pin {
            Some(v) => format!("npx runs the version pinned in the agent's config ({v})."),
            None => "npx fetches the newest version each time it starts.".into(),
        }),
        installed_version: pin.clone(),
        registry: Some("npm"),
        package: Some(name),
        pin,
        ..Default::default()
    }
}

/// Reads `Name:` and `Version:` from a `*.dist-info/METADATA`.
fn dist_metadata(dist_info: &Path) -> Option<(String, String)> {
    let raw = std::fs::read_to_string(dist_info.join("METADATA")).ok()?;
    let mut name = None;
    let mut version = None;
    for line in raw.lines() {
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Name:") {
            name = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("Version:") {
            version = Some(v.trim().to_string());
        }
    }
    Some((name?, version?))
}

fn site_packages(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.join("Lib").join("site-packages")];
    if let Ok(rd) = std::fs::read_dir(root.join("lib")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("python") {
                out.push(e.path().join("site-packages"));
            }
        }
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

/// The installed distribution whose console/gui script is named `script`.
fn dist_owning_script(root: &Path, script: &str) -> Option<(String, String)> {
    for sp in site_packages(root) {
        let Ok(rd) = std::fs::read_dir(&sp) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "dist-info") {
                continue;
            }
            let Ok(eps) = std::fs::read_to_string(p.join("entry_points.txt")) else {
                continue;
            };
            let mut in_scripts = false;
            for line in eps.lines().map(str::trim) {
                if line.starts_with('[') {
                    in_scripts = line == "[console_scripts]" || line == "[gui_scripts]";
                    continue;
                }
                if !in_scripts {
                    continue;
                }
                if let Some((k, _)) = line.split_once('=')
                    && k.trim().eq_ignore_ascii_case(script)
                {
                    return dist_metadata(&p);
                }
            }
        }
    }
    None
}

fn dist_named(root: &Path, package: &str) -> Option<String> {
    let want = package.to_lowercase().replace(['-', '.'], "_");
    for sp in site_packages(root) {
        let Ok(rd) = std::fs::read_dir(&sp) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "dist-info") {
                continue;
            }
            if let Some((n, v)) = dist_metadata(&p)
                && n.to_lowercase().replace(['-', '.'], "_") == want
            {
                return Some(v);
            }
        }
    }
    None
}

fn python_in(root: &Path, scripts_dir: &Path) -> Option<PathBuf> {
    [
        scripts_dir.join("python.exe"),
        root.join("python.exe"),
        scripts_dir.join("python3"),
        scripts_dir.join("python"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// A uv tool whose receipt lists `entry` as one of its installed entry points.
fn uv_tool_owning(entry: &Path, roots: &InstallerRoots) -> Option<(PathBuf, String, Option<String>)> {
    let stem = stem_of(entry);
    for d in &roots.uv_tool_dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let Ok(raw) = std::fs::read_to_string(e.path().join("uv-receipt.toml")) else {
                continue;
            };
            let Ok(doc) = raw.parse::<toml_edit::DocumentMut>() else {
                continue;
            };
            let tool = &doc["tool"];
            let owns = tool["entrypoints"]
                .as_array()
                .map(|a| {
                    a.iter().any(|ep| {
                        let t = ep.as_inline_table();
                        let path = t.and_then(|t| t.get("install-path")).and_then(|v| v.as_str());
                        let name = t.and_then(|t| t.get("name")).and_then(|v| v.as_str());
                        path.is_some_and(|p| same_path(Path::new(p), entry))
                            || (path.is_none() && name.is_some_and(|n| n.eq_ignore_ascii_case(&stem)))
                    })
                })
                .unwrap_or(false);
            if !owns {
                continue;
            }
            let req = tool["requirements"]
                .as_array()
                .and_then(|a| a.iter().next())
                .and_then(|r| r.as_inline_table());
            let pkg = req
                .and_then(|t| t.get("name"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| e.file_name().to_string_lossy().into_owned());
            let spec = req
                .and_then(|t| t.get("specifier"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|s| !s.is_empty());
            return Some((e.path(), pkg, spec));
        }
    }
    None
}

/// npm global: `<prefix>/<bin>.cmd` with `<prefix>/node_modules`, or `<prefix>/bin/<bin>` with
/// `<prefix>/lib/node_modules`. Returns (package, version, prefix).
fn npm_global_owning(entry: &Path) -> Option<(String, String, PathBuf)> {
    let dir = entry.parent()?;
    let (prefix, modules) = if dir.join("node_modules").is_dir() {
        (dir.to_path_buf(), dir.join("node_modules"))
    } else if dir.file_name().is_some_and(|n| n == "bin")
        && dir.parent()?.join("lib/node_modules").is_dir()
    {
        (dir.parent()?.to_path_buf(), dir.parent()?.join("lib/node_modules"))
    } else {
        return None;
    };
    let stem = stem_of(entry);
    let mut pkg_dirs = Vec::new();
    for e in std::fs::read_dir(&modules).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('@') {
            if let Ok(rd) = std::fs::read_dir(e.path()) {
                pkg_dirs.extend(rd.flatten().map(|s| s.path()));
            }
        } else if !n.starts_with('.') {
            pkg_dirs.push(e.path());
        }
    }
    for d in pkg_dirs {
        let Ok(raw) = std::fs::read_to_string(d.join("package.json")) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else { continue };
        let Some(name) = v.get("name").and_then(|n| n.as_str()) else { continue };
        let bins: Vec<String> = match v.get("bin") {
            Some(serde_json::Value::String(_)) => vec![name.rsplit('/').next().unwrap_or(name).to_lowercase()],
            Some(serde_json::Value::Object(m)) => m.keys().map(|k| k.to_lowercase()).collect(),
            _ => vec![],
        };
        if bins.contains(&stem) {
            let version = v.get("version").and_then(|x| x.as_str())?.to_string();
            return Some((name.to_string(), version, prefix));
        }
    }
    None
}

/// Works out how a registration's program was installed. Reads files only; runs nothing.
pub fn detect_installer(e: &McpServerEntry, roots: &InstallerRoots) -> Installer {
    let Some(cmd) = e.command.as_deref().filter(|c| !c.trim().is_empty()) else {
        return Installer {
            kind: "remote",
            note: Some("Hosted server; whoever runs it updates it.".into()),
            ..Default::default()
        };
    };
    let given = Path::new(cmd);
    let resolved = if given.is_absolute() {
        Some(given.to_path_buf())
    } else if !cmd.contains(['/', '\\']) {
        which(cmd, &roots.path_dirs)
    } else {
        None
    };
    let stem = stem_of(resolved.as_deref().unwrap_or(given));
    if stem == "uvx" {
        return uvx_installer(&e.args);
    }
    if stem == "uv" && e.args.first().is_some_and(|a| a == "tool") && e.args.get(1).is_some_and(|a| a == "run") {
        return uvx_installer(&e.args[2..]);
    }
    if stem == "npx" {
        return npx_installer(&e.args);
    }
    if INTERPRETERS.contains(&stem.as_str()) || stem.starts_with("python3.") {
        let what = e
            .args
            .iter()
            .find(|a| !a.starts_with('-'))
            .map(|a| Path::new(a).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| a.clone()))
            .unwrap_or_default();
        return Installer {
            kind: "script",
            note: Some(if what.is_empty() {
                format!("Runs through {stem}; there's no package to check.")
            } else {
                format!("Runs {what} with {stem}; there's no package to check.")
            }),
            ..Default::default()
        };
    }
    // A packaged agent (Claude Desktop from the Store) sees its own private AppData first.
    if let Some(store) = roots.app_store(&e.runtime) {
        let private = InstallerRoots {
            uv_tool_dirs: vec![store.join("Roaming").join("uv").join("tools")],
            tool_bin_dirs: vec![],
            path_dirs: vec![],
            ..roots.clone()
        };
        // Inside the app if the file only exists in its private copy, or its private uv owns it.
        let mapped = resolved.as_deref().and_then(|p| roots.private_copy(store, p));
        let candidate = mapped.clone().or_else(|| resolved.clone().filter(|p| p.is_file()));
        if let Some(p) = candidate {
            let owner = uv_tool_owning(&p, &private);
            if mapped.is_some() || owner.is_some() {
                let i = place(&p, &stem, &private);
                if !matches!(i.kind, "unknown" | "orphan") {
                    let pin = owner.and_then(|(_, _, spec)| spec);
                    return inside_app(i, &e.runtime_label, pin.as_deref(), store, &p);
                }
            }
        }
    }

    let Some(path) = resolved.filter(|p| p.is_file()) else {
        return Installer {
            kind: "unknown",
            note: Some(format!("Couldn't find {cmd}.")),
            ..Default::default()
        };
    };
    place(&path, &stem, roots)
}

/// How an existing program file was installed: pip / venv, uv tool, npm global, or not known.
fn place(path: &Path, stem: &str, roots: &InstallerRoots) -> Installer {
    let path = path.to_path_buf();
    let stem = stem.to_string();
    // pip / venv: <root>/Scripts/<x>.exe or <root>/bin/<x>, owned by a dist-info's entry_points.
    if let Some(scripts) = path.parent()
        && scripts
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Scripts") || n == "bin")
        && let Some(root) = scripts.parent()
        && let Some((pkg, ver)) = dist_owning_script(root, &stem)
    {
        let in_uv_tool = roots.uv_tool_dirs.iter().any(|d| is_under(root, d));
        if in_uv_tool {
            let uv = which("uv", &roots.path_dirs);
            return Installer {
                kind: "uv_tool",
                registry: Some("pypi"),
                entry_point: Some(path.clone()),
                note: uv.is_none().then(|| "uv isn't on PATH, so Skilldeck can't run the update.".into()),
                upgrade: uv.map(|u| (u, vec!["tool".into(), "upgrade".into(), pkg.clone()])),
                package: Some(pkg),
                installed_version: Some(ver),
                ..Default::default()
            };
        }
        let python = python_in(root, scripts);
        return Installer {
            kind: "pip",
            registry: Some("pypi"),
            entry_point: Some(path.clone()),
            note: python.is_none().then(|| "Couldn't find the Python that owns it, so Skilldeck can't run the update.".into()),
            upgrade: python.map(|py| {
                (
                    py,
                    vec!["-m".into(), "pip".into(), "install".into(), "--upgrade".into(), pkg.clone()],
                )
            }),
            package: Some(pkg),
            installed_version: Some(ver),
            ..Default::default()
        };
    }

    // uv tool entry point copied into ~/.local/bin; the receipt says which tool owns it.
    if let Some((tool_dir, pkg, _spec)) = uv_tool_owning(&path, roots) {
        let uv = which("uv", &roots.path_dirs);
        return Installer {
            kind: "uv_tool",
            registry: Some("pypi"),
            entry_point: Some(path.clone()),
            installed_version: dist_named(&tool_dir, &pkg),
            note: uv.is_none().then(|| "uv isn't on PATH, so Skilldeck can't run the update.".into()),
            upgrade: uv.map(|u| (u, vec!["tool".into(), "upgrade".into(), pkg.clone()])),
            package: Some(pkg),
            ..Default::default()
        };
    }

    if let Some((pkg, ver, prefix)) = npm_global_owning(&path) {
        let npm = which("npm", &roots.path_dirs);
        return Installer {
            kind: "npm_global",
            registry: Some("npm"),
            entry_point: Some(path.clone()),
            note: npm.is_none().then(|| "npm isn't on PATH, so Skilldeck can't run the update.".into()),
            // --prefix keeps the update in the folder this copy lives in, not npm's default.
            upgrade: npm.map(|n| {
                (
                    n,
                    vec![
                        "install".into(),
                        "-g".into(),
                        "--prefix".into(),
                        prefix.to_string_lossy().into_owned(),
                        format!("{pkg}@latest"),
                    ],
                )
            }),
            package: Some(pkg),
            installed_version: Some(ver),
            ..Default::default()
        };
    }

    // In a tool bin folder but no installer claims it: an entry point whose tool is gone.
    // Nothing places it, so it isn't run; it's flagged instead.
    if roots.tool_bin_dirs.iter().any(|d| path.parent().is_some_and(|p| same_path(p, d))) {
        return Installer {
            kind: "orphan",
            note: Some(format!(
                "{} is in a tool folder, but no uv tool lists it any more. Reinstall it, or point the agent at another copy.",
                path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
            )),
            ..Default::default()
        };
    }

    Installer {
        kind: "unknown",
        note: Some("Skilldeck can't tell how this program was installed.".into()),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    /// `starts` | `fails`
    pub health: String,
    pub detail: Option<String>,
}

fn first_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(DETAIL_MAX).collect())
}

/// The line that says what went wrong: a Python traceback ends with it, other errors start with it.
fn error_line(s: &str) -> Option<String> {
    if s.trim_start().starts_with("Traceback") {
        s.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.chars().take(DETAIL_MAX).collect())
    } else {
        first_line(s)
    }
}

/// Some programs don't take `--version` but still started fine to say so.
fn looks_like_usage(s: &str) -> bool {
    let l = s.to_lowercase();
    ["usage:", "unrecognized argument", "unknown option", "no such option", "unexpected argument", "unknown argument"]
        .iter()
        .any(|k| l.contains(k))
}

/// Kills a probe and everything it started (pip and npm launchers run the program as a child).
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-9", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs `<entry point> --version`: no stdin, system environment only, killed after a timeout.
pub fn probe_entry_point(entry: &Path) -> Probe {
    probe_with_timeout(entry, PROBE_TIMEOUT)
}

fn probe_with_timeout(entry: &Path, timeout: Duration) -> Probe {
    let mut cmd = Command::new(entry);
    cmd.arg("--version")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in [
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "TEMP", "TMP", "HOME",
        "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "PROGRAMFILES", "LANG",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // so a timeout can kill everything it started
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return Probe {
                health: "fails".into(),
                detail: Some(format!("Can't start: {err}")),
            };
        }
    };
    // Readers report through a channel: a grandchild holding the pipes open can't block us.
    let drain = |r: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = r {
                let _ = r.take(64 * 1024).read_to_end(&mut buf);
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                kill_tree(&mut child);
                break None;
            }
        }
    };
    // Launchers (pip's .exe, npm's .cmd) start the real program as a child; once the launcher
    // has exited, its output is complete or abandoned within a moment.
    let grace = Duration::from_millis(500);
    let stdout = out.recv_timeout(grace).unwrap_or_default();
    let stderr = err.recv_timeout(grace).unwrap_or_default();
    if status.is_some() && (stdout.is_empty() && stderr.is_empty()) {
        // Exited but something it started still holds the pipes: stop that too.
        kill_tree(&mut child);
    }
    match status {
        // Still running after the timeout: it started and ignored the flag (likely serving stdio).
        None => Probe {
            health: "starts".into(),
            detail: Some("Started, but didn't answer --version.".into()),
        },
        Some(s) if s.success() => Probe {
            health: "starts".into(),
            detail: first_line(&stdout).or_else(|| first_line(&stderr)),
        },
        Some(s) => {
            let both = format!("{stdout}\n{stderr}");
            if looks_like_usage(&both) {
                Probe {
                    health: "starts".into(),
                    detail: Some("Started, but doesn't take --version.".into()),
                }
            } else {
                Probe {
                    health: "fails".into(),
                    detail: error_line(&stderr)
                        .or_else(|| error_line(&stdout))
                        .or_else(|| Some(format!("Exited with code {}", s.code().unwrap_or(-1)))),
                }
            }
        }
    }
}

/// Compares dotted numeric versions; `None` when either isn't one (e.g. a git ref).
pub fn version_newer(latest: &str, installed: &str) -> Option<bool> {
    // A prerelease (`1.1.0rc1`, `2.0.0-beta.1`) sorts before its final release; `.post1` after.
    fn pre(v: &str) -> bool {
        let l = v.to_lowercase();
        l.contains('-') || ["a", "b", "rc", "dev", "alpha", "beta", "pre"].iter().any(|t| {
            l.split(|c: char| c.is_ascii_digit() || c == '.')
                .any(|w| !w.is_empty() && w == *t)
        })
    }
    fn parts(v: &str) -> Option<Vec<u64>> {
        let core = v.trim().trim_start_matches('v');
        let core = core.split(['-', '+']).next()?;
        // `0.8.post1` → [0, 8]; `1.1.0rc1` → [1, 1, 0]; stops at the first part with no number.
        let mut out = Vec::new();
        for p in core.split('.') {
            let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            let Ok(n) = digits.parse() else { break };
            out.push(n);
        }
        (!out.is_empty()).then_some(out)
    }
    let (mut a, mut b) = (parts(latest)?, parts(installed)?);
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    Some(a > b || (a == b && pre(installed) && !pre(latest)))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CachedProbe {
    /// File size and modified time when probed; a reinstall changes them.
    stamp: String,
    probed_at: String,
    probe: Probe,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Cache {
    checked_at: Option<String>,
    /// `pypi:<name>` / `npm:<name>` → latest version.
    #[serde(default)]
    latest: BTreeMap<String, String>,
    #[serde(default)]
    probes: BTreeMap<String, CachedProbe>,
    /// Why a registry couldn't be asked at `checked_at`; shown until the next check.
    #[serde(default)]
    warnings: Vec<String>,
}

fn file_stamp(p: &Path) -> String {
    match std::fs::metadata(p) {
        Ok(m) => {
            let t = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{}:{t}", m.len())
        }
        Err(_) => "missing".into(),
    }
}

pub struct McpUpdateCheck<'a> {
    pub servers: &'a [McpServerEntry],
    pub roots: &'a InstallerRoots,
    pub cache_path: &'a Path,
    pub now: time::OffsetDateTime,
    pub force: bool,
}

/// Version, health and update status for every registration. `latest` asks a registry
/// (`pypi` / `npm`) for a package's newest version; `probe` runs an entry point with `--version`.
pub fn check_mcp_updates(
    req: &McpUpdateCheck,
    latest: &dyn Fn(&str, &str) -> Result<String, String>,
    probe: &dyn Fn(&Path) -> Probe,
) -> McpUpdatesResult {
    let mut cache: Cache = std::fs::read_to_string(req.cache_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let stale = |at: &Option<String>| {
        at.as_deref()
            .and_then(|s| time::OffsetDateTime::parse(s, &Rfc3339).ok())
            .is_none_or(|t| (req.now - t).whole_seconds() >= LATEST_CHECK_INTERVAL_SECS)
    };
    let ask_registries = req.force || stale(&cache.checked_at);
    let now_s = req.now.format(&Rfc3339).unwrap_or_default();

    let installers: Vec<Installer> = req.servers.iter().map(|e| detect_installer(e, req.roots)).collect();
    let mut warnings = if ask_registries { Vec::new() } else { cache.warnings.clone() };

    if ask_registries {
        let mut wanted: Vec<(String, String)> = Vec::new();
        for i in &installers {
            // Unpinned uvx / npx always run the newest release; nothing to compare.
            let self_updating = matches!(i.kind, "uvx" | "npx") && i.pin.is_none();
            if let (Some(reg), Some(pkg), false) = (i.registry, &i.package, self_updating)
                && !wanted.iter().any(|(r, p)| r == reg && p == pkg)
            {
                wanted.push((reg.to_string(), pkg.clone()));
            }
        }
        for (reg, pkg) in wanted {
            match latest(&reg, &pkg) {
                Ok(v) => {
                    cache.latest.insert(format!("{reg}:{pkg}"), v);
                }
                Err(err) => warnings.push(format!("Couldn't ask {reg} about {pkg}: {err}")),
            }
        }
        cache.checked_at = Some(now_s.clone());
        cache.warnings = warnings.clone();
    }

    let mut servers = Vec::new();
    for (e, i) in req.servers.iter().zip(&installers) {
        let (health, health_detail) = match &i.entry_point {
            Some(ep) => {
                let key = ep.to_string_lossy().into_owned();
                let stamp = file_stamp(ep);
                let reuse = cache
                    .probes
                    .get(&key)
                    .filter(|c| !req.force && c.stamp == stamp && !stale(&Some(c.probed_at.clone())))
                    .map(|c| c.probe.clone());
                let p = reuse.unwrap_or_else(|| {
                    let p = probe(ep);
                    cache.probes.insert(
                        key,
                        CachedProbe {
                            stamp,
                            probed_at: now_s.clone(),
                            probe: p.clone(),
                        },
                    );
                    p
                });
                (p.health, p.detail)
            }
            None => ("not_checked".to_string(), None),
        };
        let latest_version = match (i.registry, &i.package) {
            (Some(reg), Some(pkg)) => cache.latest.get(&format!("{reg}:{pkg}")).cloned(),
            _ => None,
        };
        let self_updating = matches!(i.kind, "uvx" | "npx") && i.pin.is_none();
        let update_available = if self_updating {
            Some(false)
        } else {
            match (&latest_version, &i.installed_version) {
                (Some(l), Some(v)) => version_newer(l, v),
                _ => None,
            }
        };
        let mut note = i.note.clone();
        if update_available == Some(true) && matches!(i.kind, "uvx" | "npx") {
            note = Some(format!(
                "Pinned to {} in {}; change the pin there to update.",
                i.pin.as_deref().unwrap_or("?"),
                e.source_file
            ));
        }
        servers.push(McpUpdateStatus {
            runtime: e.runtime.clone(),
            name: e.name.clone(),
            scope: e.scope.clone(),
            installer: i.kind.to_string(),
            package: i.package.clone(),
            installed_version: i.installed_version.clone(),
            latest_version,
            update_available,
            health,
            health_detail,
            upgrade_command: i
                .upgrade
                .as_ref()
                .map(|(prog, args)| format_display_command(prog, args)),
            note,
        });
    }

    if let Some(parent) = req.cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&cache) {
        let _ = std::fs::write(req.cache_path, json);
    }

    McpUpdatesResult {
        servers,
        checked_at: cache.checked_at,
        checked_now: ask_registries,
        warnings,
    }
}

/// The installer's own upgrade command for one registration, or why there isn't one.
/// The command and the extra environment it needs.
pub fn build_mcp_upgrade_command(
    e: &McpServerEntry,
    roots: &InstallerRoots,
) -> skilldeck_core::Result<(NativeCliCommandSpec, Vec<(String, String)>)> {
    let i = detect_installer(e, roots);
    let Some((program, args)) = i.upgrade else {
        return Err(skilldeck_core::SkillError::InvalidArgs(
            i.note
                .unwrap_or_else(|| format!("Skilldeck can't update {} ({} install).", e.name, i.kind)),
        ));
    };
    Ok((
        NativeCliCommandSpec {
            harness_id: e.runtime.clone(),
            action: "mcp_upgrade".into(),
            display_command: format_display_command(&program, &args),
            program,
            args,
        },
        i.upgrade_env,
    ))
}

/// Asks PyPI or npm for a package's latest version. Names are checked before they go in a URL.
pub async fn fetch_latest_version(client: &reqwest::Client, registry: &str, package: &str) -> Result<String, String> {
    let url = match registry {
        "pypi" if valid_pypi_name(package) => format!("https://pypi.org/pypi/{package}/json"),
        "npm" if valid_npm_name(package) => {
            format!("https://registry.npmjs.org/{}/latest", package.replace('/', "%2F"))
        }
        _ => return Err("not a plain package name".into()),
    };
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.without_url().to_string())?;
    let ver = if registry == "pypi" {
        v.pointer("/info/version")
    } else {
        v.get("version")
    };
    ver.and_then(|x| x.as_str())
        .map(str::to_string)
        .ok_or_else(|| "no version in the answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(runtime: &str, name: &str, cmd: &str, args: &[&str]) -> McpServerEntry {
        McpServerEntry {
            runtime: runtime.into(),
            runtime_label: runtime.into(),
            scope: "user".into(),
            project_path: None,
            name: name.into(),
            transport: "stdio".into(),
            command: Some(cmd.into()),
            args: args.iter().map(|s| s.to_string()).collect(),
            url: None,
            env_keys: vec![],
            header_keys: vec![],
            enabled: true,
            command_found: Some(true),
            version: None,
            source_file: "cfg.json".into(),
        }
    }

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    /// A pip install: `<root>/Scripts/<script>.exe` plus a dist-info naming it.
    fn fake_pip(root: &Path, pkg: &str, ver: &str, script: &str) -> PathBuf {
        let di = root.join(format!("Lib/site-packages/{}-{ver}.dist-info", pkg.replace('-', "_")));
        write(&di.join("METADATA"), &format!("Metadata-Version: 2.1\nName: {pkg}\nVersion: {ver}\n\nbody"));
        write(
            &di.join("entry_points.txt"),
            &format!("[console_scripts]\n{script} = {}.cli:main\n", pkg.replace('-', "_")),
        );
        write(&root.join("python.exe"), "");
        let exe = root.join(format!("Scripts/{script}.exe"));
        write(&exe, "");
        exe
    }

    #[test]
    fn installers_are_read_from_disk_for_every_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let bin = t.join("pathbin");
        write(&bin.join(if cfg!(windows) { "npm.cmd" } else { "npm" }), "");
        let roots = InstallerRoots {
            uv_tool_dirs: vec![t.join("uvtools")],
            tool_bin_dirs: vec![t.join("localbin")],
            path_dirs: vec![bin.clone()],
            ..Default::default()
        };

        // pip: package and version from the dist-info that names the script.
        let exe = fake_pip(&t.join("py"), "browser-use", "1.0.9", "browser-use");
        let i = detect_installer(&entry("claude-code", "bu", &exe.to_string_lossy(), &["--cli-mcp"]), &roots);
        assert_eq!((i.kind, i.package.as_deref(), i.installed_version.as_deref()), ("pip", Some("browser-use"), Some("1.0.9")));
        let (prog, args) = i.upgrade.unwrap();
        assert!(prog.ends_with("python.exe"));
        assert_eq!(args, ["-m", "pip", "install", "--upgrade", "browser-use"]);
        assert_eq!(i.entry_point.as_deref(), Some(exe.as_path()));

        // npm global (Windows layout).
        let prefix = t.join("npmprefix");
        write(&prefix.join("node_modules/@acme/srv/package.json"), r#"{"name":"@acme/srv","version":"0.3.0","bin":{"acme-srv":"x.js"}}"#);
        let shim = prefix.join("acme-srv.cmd");
        write(&shim, "");
        let i = detect_installer(&entry("codex", "a", &shim.to_string_lossy(), &[]), &roots);
        assert_eq!((i.kind, i.package.as_deref(), i.installed_version.as_deref()), ("npm_global", Some("@acme/srv"), Some("0.3.0")));
        assert_eq!(
            i.upgrade.unwrap().1,
            ["install", "-g", "--prefix", &*prefix.to_string_lossy(), "@acme/srv@latest"]
        );

        // uv tool: entry point in ~/.local/bin, owned by a receipt; version from the tool's venv.
        let tool = t.join("uvtools/mcp-x");
        write(
            &tool.join("uv-receipt.toml"),
            &format!(
                "[tool]\nrequirements = [{{ name = \"mcp-x\" }}]\nentrypoints = [{{ name = \"mcp-x\", install-path = '{}' }}]\n",
                t.join("localbin/mcp-x.exe").to_string_lossy()
            ),
        );
        write(&tool.join("Lib/site-packages/mcp_x-2.1.0.dist-info/METADATA"), "Name: mcp-x\nVersion: 2.1.0\n");
        let ep = t.join("localbin/mcp-x.exe");
        write(&ep, "");
        let i = detect_installer(&entry("claude-desktop", "x", &ep.to_string_lossy(), &[]), &roots);
        assert_eq!((i.kind, i.installed_version.as_deref()), ("uv_tool", Some("2.1.0")));
        assert!(i.upgrade.is_none(), "no uv on PATH, so no update to run");
        assert!(i.note.unwrap().contains("uv isn't on PATH"));

        // Orphaned entry point in the tool bin folder: flagged, never run (nothing places it).
        let orphan = t.join("localbin/browser-use.exe");
        write(&orphan, "");
        let i = detect_installer(&entry("claude-desktop", "bu", &orphan.to_string_lossy(), &[]), &roots);
        assert_eq!(i.kind, "orphan");
        assert!(i.entry_point.is_none());
        assert!(i.upgrade.is_none());

        // uvx / npx: package and pin from the arguments.
        let i = detect_installer(&entry("claude-code", "f", "uvx", &["mcp-server-fetch"]), &roots);
        assert_eq!((i.kind, i.package.as_deref(), i.pin.as_deref()), ("uvx", Some("mcp-server-fetch"), None));
        let i = detect_installer(&entry("claude-code", "f", "uvx", &["--from", "mcp-server-git==0.6.2", "mcp-server-git"]), &roots);
        assert_eq!((i.package.as_deref(), i.pin.as_deref()), (Some("mcp-server-git"), Some("0.6.2")));
        let i = detect_installer(&entry("claude-code", "m", "npx", &["-y", "@modelcontextprotocol/server-memory@2025.4.25"]), &roots);
        assert_eq!((i.kind, i.package.as_deref(), i.pin.as_deref()), ("npx", Some("@modelcontextprotocol/server-memory"), Some("2025.4.25")));
        assert!(i.entry_point.is_none(), "npx is never run: it would download the package");

        // Never run: interpreters, unknown programs, remote servers.
        let node = t.join("node.exe");
        write(&node, "");
        let i = detect_installer(&entry("claude-desktop", "calc", &node.to_string_lossy(), &["C:/x/server.mjs"]), &roots);
        assert_eq!(i.kind, "script");
        assert!(i.entry_point.is_none());
        assert_eq!(i.note.as_deref(), Some("Runs server.mjs with node; there's no package to check."));
        let gui = t.join("apps/ChatGPT.exe");
        write(&gui, "");
        let i = detect_installer(&entry("codex", "cua", &gui.to_string_lossy(), &[]), &roots);
        assert_eq!(i.kind, "unknown");
        assert!(i.entry_point.is_none(), "a program Skilldeck can't place is never run");
        let mut remote = entry("claude-code", "r", "", &[]);
        remote.command = None;
        assert_eq!(detect_installer(&remote, &roots).kind, "remote");
    }

    /// Claude Desktop from the Store keeps what it installs in its private AppData; the
    /// launcher in ~/.local/bin points there, so only Desktop can run it.
    #[test]
    fn what_a_packaged_desktop_installed_for_itself_is_read_not_run() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let store = t.join("Packages/Claude_x/LocalCache");
        let roots = InstallerRoots {
            tool_bin_dirs: vec![t.join("localbin")],
            app_stores: vec![("claude-desktop".into(), store.clone())],
            roaming: Some(t.join("AppData/Roaming")),
            local: Some(t.join("AppData/Local")),
            ..Default::default()
        };
        // uv tool installed from inside Desktop: receipt and venv in the private copy.
        let launcher = t.join("localbin/browser-use.exe");
        write(&launcher, "");
        let tool = store.join("Roaming/uv/tools/browser-use");
        write(
            &tool.join("uv-receipt.toml"),
            &format!(
                "[tool]
requirements = [{{ name = \"browser-use\", specifier = \"==1.0.9\" }}]
entrypoints = [{{ name = \"browser-use\", install-path = '{}' }}]
",
                launcher.to_string_lossy()
            ),
        );
        write(&tool.join("Lib/site-packages/browser_use-1.0.9.dist-info/METADATA"), "Name: browser-use
Version: 1.0.9
");
        let mut desk = entry("claude-desktop", "browser-use", &launcher.to_string_lossy(), &["--cli-mcp"]);
        desk.runtime_label = "Claude Desktop".into();
        let i = detect_installer(&desk, &roots);
        assert_eq!((i.kind, i.package.as_deref(), i.installed_version.as_deref()), ("uv_tool", Some("browser-use"), Some("1.0.9")));
        assert!(i.entry_point.is_none(), "its launcher only works inside Desktop");
        assert!(i.upgrade.is_none(), "an update from outside would change a different copy");
        let note = i.note.unwrap();
        assert!(note.contains("inside Claude Desktop") && note.contains("pinned to ==1.0.9"), "{note}");
        assert!(note.contains("`uv tool install --force browser-use`"), "{note}");
        // The same launcher for another agent: nothing outside Desktop owns it.
        let other = detect_installer(&entry("claude-code", "browser-use", &launcher.to_string_lossy(), &[]), &roots);
        assert_eq!(other.kind, "orphan");

        // pip --user from inside Desktop: the script exists only in the private copy.
        let user_scripts = store.join("Roaming/Python/Python313/Scripts");
        let root = store.join("Roaming/Python/Python313");
        let di = root.join("Lib/site-packages/mcp_x-0.4.0.dist-info");
        write(&di.join("METADATA"), "Name: mcp-x
Version: 0.4.0
");
        write(&di.join("entry_points.txt"), "[console_scripts]
mcp-x = mcp_x:main
");
        write(&user_scripts.join("mcp-x.exe"), "");
        let real_path = t.join("AppData/Roaming/Python/Python313/Scripts/mcp-x.exe");
        let mut e = entry("claude-desktop", "x", &real_path.to_string_lossy().to_uppercase(), &[]);
        e.runtime_label = "Claude Desktop".into();
        let i = detect_installer(&e, &roots);
        assert_eq!((i.kind, i.installed_version.as_deref()), ("pip", Some("0.4.0")));
        assert!(i.entry_point.is_none() && i.upgrade.is_none());
        assert!(i.note.unwrap().contains("`pip install --upgrade mcp-x`"));
        // Once the app has its own uv, Update runs that uv on the app's folders (no second uv).
        let app_uv_exe = store.join("Roaming/Python/Python313/Scripts/uv.exe");
        write(&app_uv_exe, "");
        let i = detect_installer(&desk, &roots);
        let (prog, args) = i.upgrade.clone().expect("the app's own uv can update its tool");
        assert_eq!(prog, app_uv_exe);
        assert_eq!(args, ["tool", "install", "--force", "browser-use"], "pinned: reinstall moves off the pin");
        let env: std::collections::BTreeMap<_, _> = i.upgrade_env.iter().cloned().collect();
        assert_eq!(env["UV_TOOL_DIR"], store.join("Roaming").join("uv").join("tools").to_string_lossy());
        assert_eq!(env["UV_TOOL_BIN_DIR"], t.join("localbin").to_string_lossy());
        assert_eq!(env["UV_CACHE_DIR"], store.join("Local").join("uv").join("cache").to_string_lossy());
        assert!(i.note.unwrap().contains("quit Claude Desktop first"));
        // The app-written launcher (short %APPDATA% path) isn't run; one that names the store is.
        assert!(i.entry_point.is_none());
        write(&launcher, &format!("MZ...#!{}\\uv\\tools\\browser-use\\Scripts\\python.exe", store.join("Roaming").to_string_lossy()));
        assert_eq!(detect_installer(&desk, &roots).entry_point.as_deref(), Some(launcher.as_path()));
        let (spec, env) = build_mcp_upgrade_command(&desk, &roots).unwrap();
        assert_eq!(spec.action, "mcp_upgrade");
        assert_eq!(env.len(), 3);
        std::fs::remove_file(&app_uv_exe).unwrap();
        write(&launcher, "");

        // A path that climbs out of AppData is never mapped into the store, even when a file
        // with that name exists both outside and inside it.
        write(&t.join("elsewhere/evil.exe"), "");
        // Where Roaming/../../elsewhere would land from the store, so only the guard stops it.
        write(&store.join("Roaming/../../elsewhere/evil.exe"), "");
        let climb = t.join("AppData/Roaming/../../elsewhere/evil.exe");
        assert!(roots.private_copy(&store, &climb).is_none());
        let mut e = entry("claude-desktop", "climb", &climb.to_string_lossy(), &[]);
        e.runtime_label = "Claude Desktop".into();
        let i = detect_installer(&e, &roots);
        assert!(!i.note.unwrap_or_default().contains("inside Claude Desktop"), "{}", i.kind);
        // A Roaming path with no private copy isn't claimed for Desktop either.
        let absent = t.join("AppData/Roaming/Python/Python313/Scripts/nothing.exe");
        assert!(roots.private_copy(&store, &absent).is_none());
        // Without a private copy the usual rules apply.
        let plain = InstallerRoots { app_stores: vec![], ..roots.clone() };
        assert_eq!(detect_installer(&desk, &plain).kind, "orphan");
    }

    #[test]
    fn hostile_package_names_never_reach_a_url_or_command() {
        let roots = InstallerRoots::default();
        for args in [vec!["--from", "git+https://evil/x", "x"], vec!["./local/path"], vec!["-x"]] {
            let i = detect_installer(&entry("c", "n", "uvx", &args), &roots);
            assert!(i.package.is_none(), "{args:?}");
        }
        for spec in ["../x", "@evil", "UPPER", "a b", "https://x"] {
            let i = detect_installer(&entry("c", "n", "npx", &["-y", spec]), &roots);
            assert!(i.package.is_none(), "{spec}");
        }
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let c = reqwest::Client::new();
        assert!(rt.block_on(fetch_latest_version(&c, "pypi", "../../admin")).is_err());
        assert!(rt.block_on(fetch_latest_version(&c, "npm", "a/b/c")).is_err());
        assert!(rt.block_on(fetch_latest_version(&c, "other", "x")).is_err());
        assert!(build_mcp_upgrade_command(&entry("c", "n", "uvx", &["x"]), &roots).is_err());
    }

    #[test]
    fn a_traceback_reports_its_last_line() {
        let tb = "Traceback (most recent call last):
  File \"x\", line 1
    import pkg_resources
ModuleNotFoundError: No module named 'pkg_resources'
";
        assert_eq!(error_line(tb).as_deref(), Some("ModuleNotFoundError: No module named 'pkg_resources'"));
        assert_eq!(error_line("error: uv trampoline failed
more").as_deref(), Some("error: uv trampoline failed"));
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(version_newer("1.0.10", "1.0.9"), Some(true));
        assert_eq!(version_newer("1.0.9", "1.0.9"), Some(false));
        assert_eq!(version_newer("1.0", "1.0.0"), Some(false));
        assert_eq!(version_newer("1.0.9", "1.1.0rc1"), Some(false));
        assert_eq!(version_newer("1.1.0", "1.1.0rc1"), Some(true));
        assert_eq!(version_newer("2.0.0", "2.0.0-beta.1"), Some(true));
        assert_eq!(version_newer("1.1.0rc2", "1.1.0rc1"), Some(false));
        assert_eq!(version_newer("0.8", "0.8.post1"), Some(false));
        assert_eq!(version_newer("2025.4.25", "2025.1.1"), Some(true));
        assert_eq!(version_newer("1.0.2", "0.8.post1"), Some(true));
        assert_eq!(version_newer("main", "1.0"), None);
    }

    #[test]
    fn check_reports_versions_health_and_caches_for_a_day() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let roots = InstallerRoots {
            tool_bin_dirs: vec![t.join("localbin")],
            ..Default::default()
        };
        let good = fake_pip(&t.join("py"), "browser-use", "1.0.9", "browser-use");
        let orphan = t.join("localbin/browser-use.exe");
        write(&orphan, "");
        let broken = fake_pip(&t.join("py2"), "pyfiglet", "0.8.post1", "pyfiglet");
        let servers = vec![
            entry("claude-code", "browser-use", &good.to_string_lossy(), &["--cli-mcp"]),
            entry("antigravity-cli", "browser-use", &good.to_string_lossy(), &["--cli-mcp"]),
            entry("claude-desktop", "browser-use", &orphan.to_string_lossy(), &["--cli-mcp"]),
            entry("claude-code", "figlet", &broken.to_string_lossy(), &[]),
            entry("claude-code", "fetch", "uvx", &["mcp-server-fetch"]),
            entry("claude-code", "git", "uvx", &["mcp-server-git==0.6.2"]),
        ];
        let cache = t.join("cache.json");
        let asked = std::cell::RefCell::new(Vec::<String>::new());
        let probed = std::cell::RefCell::new(0usize);
        let latest = |reg: &str, pkg: &str| {
            asked.borrow_mut().push(format!("{reg}:{pkg}"));
            Ok(match pkg {
                "browser-use" => "1.1.0".to_string(),
                "pyfiglet" => "1.0.4".to_string(),
                _ => "0.7.0".to_string(),
            })
        };
        let probe = |p: &Path| {
            assert!(!p.starts_with(t.join("localbin")), "an orphan is never run");
            *probed.borrow_mut() += 1;
            if p.starts_with(t.join("py2")) {
                Probe { health: "fails".into(), detail: Some("ModuleNotFoundError: No module named 'pkg_resources'".into()) }
            } else {
                Probe { health: "starts".into(), detail: Some("browser-use 1.0.9".into()) }
            }
        };
        let now = time::OffsetDateTime::now_utc();
        let req = McpUpdateCheck { servers: &servers, roots: &roots, cache_path: &cache, now, force: false };
        let r = check_mcp_updates(&req, &latest, &probe);
        // Unpinned uvx isn't asked about; the shared pip binary is asked once and probed once.
        assert_eq!(*asked.borrow(), ["pypi:browser-use", "pypi:pyfiglet", "pypi:mcp-server-git"]);
        assert_eq!(*probed.borrow(), 2);
        let by = |rt: &str, n: &str| r.servers.iter().find(|s| s.runtime == rt && s.name == n).unwrap().clone();
        let cc = by("claude-code", "browser-use");
        assert_eq!((cc.installed_version.as_deref(), cc.latest_version.as_deref(), cc.update_available), (Some("1.0.9"), Some("1.1.0"), Some(true)));
        assert_eq!(cc.health, "starts");
        assert!(cc.upgrade_command.unwrap().contains("pip install --upgrade browser-use"));
        let cd = by("claude-desktop", "browser-use");
        assert_eq!((cd.installer.as_str(), cd.health.as_str(), cd.update_available), ("orphan", "not_checked", None));
        let fig = by("claude-code", "figlet");
        assert_eq!((fig.health.as_str(), fig.update_available), ("fails", Some(true)));
        assert!(fig.health_detail.unwrap().contains("pkg_resources"));
        let fetch = by("claude-code", "fetch");
        assert_eq!((fetch.update_available, fetch.health.as_str()), (Some(false), "not_checked"));
        let git = by("claude-code", "git");
        assert_eq!(git.update_available, Some(true));
        assert!(git.note.unwrap().starts_with("Pinned to 0.6.2 in cfg.json"));
        assert!(git.upgrade_command.is_none(), "a pin lives in the agent's config; Skilldeck doesn't edit it");

        // Same day: nothing asked or run again.
        let r2 = check_mcp_updates(&McpUpdateCheck { now: now + time::Duration::hours(2), ..req }, &latest, &probe);
        assert!(!r2.checked_now);
        assert_eq!(asked.borrow().len(), 3);
        assert_eq!(*probed.borrow(), 2);
        assert_eq!(r2.servers, r.servers);
        // A reinstall changes the file, so it's probed again even within the day.
        std::fs::write(&broken, "reinstalled").unwrap();
        check_mcp_updates(&McpUpdateCheck { now: now + time::Duration::hours(3), ..req }, &latest, &probe);
        assert_eq!(*probed.borrow(), 3);
        // Next day, or forced: asked again.
        let r3 = check_mcp_updates(&McpUpdateCheck { now: now + time::Duration::hours(25), ..req }, &latest, &probe);
        assert!(r3.checked_now);
        assert_eq!(asked.borrow().len(), 6);
    }

    #[test]
    fn a_registry_error_is_a_warning_not_a_guess() {
        let tmp = tempfile::tempdir().unwrap();
        let good = fake_pip(&tmp.path().join("py"), "browser-use", "1.0.9", "browser-use");
        let servers = vec![entry("claude-code", "bu", &good.to_string_lossy(), &[])];
        let r = check_mcp_updates(
            &McpUpdateCheck {
                servers: &servers,
                roots: &InstallerRoots::default(),
                cache_path: &tmp.path().join("c.json"),
                now: time::OffsetDateTime::now_utc(),
                force: true,
            },
            &|_, _| Err("offline".into()),
            &|_| Probe { health: "starts".into(), detail: None },
        );
        assert_eq!(r.servers[0].update_available, None);
        assert_eq!(r.servers[0].latest_version, None);
        assert_eq!(r.warnings, ["Couldn't ask pypi about browser-use: offline"]);
        // Later the same day the reason is still shown, without asking again.
        let again = check_mcp_updates(
            &McpUpdateCheck {
                servers: &servers,
                roots: &InstallerRoots::default(),
                cache_path: &tmp.path().join("c.json"),
                now: time::OffsetDateTime::now_utc(),
                force: false,
            },
            &|_, _| panic!("asked again the same day"),
            &|_| Probe { health: "starts".into(), detail: None },
        );
        assert_eq!(again.warnings, r.warnings);
    }

    /// A launcher whose child keeps the pipes open must not hold the probe past its timeout,
    /// whether the launcher waits for the child or exits right away.
    #[cfg(windows)]
    #[test]
    fn probe_timeout_holds_when_a_child_keeps_the_pipes() {
        let tmp = tempfile::tempdir().unwrap();
        let waits = tmp.path().join("waits.cmd");
        std::fs::write(&waits, "@echo off\r\nping -n 30 127.0.0.1\r\n").unwrap();
        let leaves = tmp.path().join("leaves.cmd");
        std::fs::write(&leaves, "@echo off\r\nstart /b ping -n 30 127.0.0.1\r\n").unwrap();
        for f in [&waits, &leaves] {
            let t0 = Instant::now();
            let p = probe_with_timeout(f, Duration::from_secs(2));
            let took = t0.elapsed();
            assert!(took < Duration::from_secs(6), "{f:?} took {took:?}");
            assert_eq!(p.health, "starts", "{f:?}");
        }
    }

    /// Runs real programs: a working one, one that can't start, and one that rejects the flag.
    #[test]
    fn probe_runs_real_programs() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("gone.exe");
        let p = probe_entry_point(&missing);
        assert_eq!(p.health, "fails");
        assert!(p.detail.unwrap().starts_with("Can't start"));
        // A file that isn't a program.
        let junk = tmp.path().join("junk.exe");
        std::fs::write(&junk, "not a program").unwrap();
        assert_eq!(probe_entry_point(&junk).health, "fails");
        // git is on PATH wherever these tests run (the update check already needs it).
        if let Some(git) = which("git", &InstallerRoots::detect().path_dirs) {
            let p = probe_entry_point(&git);
            assert_eq!(p.health, "starts");
            assert!(p.detail.unwrap().starts_with("git version"));
        }
    }
}
