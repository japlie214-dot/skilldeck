//! Read-only discovery of standalone MCP servers registered in each runtime's own config.
//!
//! Plugin-bundled MCP servers are already counted by `plugins.rs`; this module covers servers
//! registered directly (e.g. `browser-use` in `claude_desktop_config.json`). Secrets never leave
//! this module: env/header values are dropped (keys only), URL credentials and query strings are
//! stripped, and secret-looking CLI arguments are replaced with `<redacted>`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

use skilldeck_core::user_home_dir;

const REDACTED: &str = "<redacted>";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerEntry {
    /// `claude-desktop` | `claude-code` | `codex` | `antigravity-cli` | `gemini-cli`
    pub runtime: String,
    pub runtime_label: String,
    /// `user` | `project` | `extension`
    pub scope: String,
    pub project_path: Option<String>,
    pub name: String,
    /// `stdio` | `http` | `sse` | other transport string from the config
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub env_keys: Vec<String>,
    pub header_keys: Vec<String>,
    pub enabled: bool,
    /// `Some(false)` when an absolute command path does not exist; `None` when resolved via PATH.
    pub command_found: Option<bool>,
    pub version: Option<String>,
    pub source_file: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpDiscoveryResult {
    pub servers: Vec<McpServerEntry>,
    pub scanned_sources: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct McpRoots {
    pub claude_desktop_dir: Option<PathBuf>,
    pub claude_code_json: Option<PathBuf>,
    pub codex_config_toml: Option<PathBuf>,
    pub antigravity_mcp_config: Option<PathBuf>,
    pub gemini_settings: Option<PathBuf>,
}

impl McpRoots {
    pub fn detect() -> Self {
        let home = user_home_dir();
        let claude_desktop_dir = crate::plugins::PluginRoots::detect().claude_desktop_dir;
        // Claude Code keeps `.claude.json` beside `~/.claude/`, or inside CLAUDE_CONFIG_DIR when set.
        let claude_code_json = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(".claude.json"))
            .or_else(|| home.as_ref().map(|h| h.join(".claude.json")));
        let codex_config_toml = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.as_ref().map(|h| h.join(".codex")))
            .map(|p| p.join("config.toml"));
        Self {
            claude_desktop_dir,
            claude_code_json,
            codex_config_toml,
            antigravity_mcp_config: home
                .as_ref()
                .map(|h| h.join(".gemini/config/mcp_config.json")),
            gemini_settings: home.as_ref().map(|h| h.join(".gemini/settings.json")),
        }
    }
}

pub fn scan_mcp_servers() -> McpDiscoveryResult {
    scan_mcp_servers_with_roots(&McpRoots::detect())
}

pub fn scan_mcp_servers_with_roots(roots: &McpRoots) -> McpDiscoveryResult {
    let mut out = McpDiscoveryResult::default();

    if let Some(dir) = &roots.claude_desktop_dir {
        let cfg = dir.join("claude_desktop_config.json");
        if let Some(json) = read_json(&cfg, &mut out) {
            push_json_servers(
                &mut out,
                &json,
                "claude-desktop",
                "Claude Desktop",
                "user",
                None,
                &cfg,
            );
        }
        scan_desktop_extensions(dir, &mut out);
    }

    if let Some(cfg) = &roots.claude_code_json
        && let Some(json) = read_json(cfg, &mut out)
    {
        push_json_servers(
            &mut out,
            &json,
            "claude-code",
            "Claude Code",
            "user",
            None,
            cfg,
        );
        if let Some(projects) = json.get("projects").and_then(Value::as_object) {
            for (project, pv) in projects {
                push_json_servers(
                    &mut out,
                    pv,
                    "claude-code",
                    "Claude Code",
                    "project",
                    Some(project),
                    cfg,
                );
                let shared = Path::new(project).join(".mcp.json");
                if shared.is_file()
                    && let Some(sj) = read_json(&shared, &mut out)
                {
                    push_json_servers(
                        &mut out,
                        &sj,
                        "claude-code",
                        "Claude Code",
                        "project",
                        Some(project),
                        &shared,
                    );
                }
            }
        }
    }

    if let Some(cfg) = &roots.codex_config_toml {
        scan_codex_toml(cfg, &mut out);
    }

    if let Some(cfg) = &roots.antigravity_mcp_config
        && let Some(json) = read_json(cfg, &mut out)
    {
        push_json_servers(
            &mut out,
            &json,
            "antigravity-cli",
            "Antigravity CLI",
            "user",
            None,
            cfg,
        );
    }

    if let Some(cfg) = &roots.gemini_settings
        && let Some(json) = read_json(cfg, &mut out)
    {
        push_json_servers(
            &mut out,
            &json,
            "gemini-cli",
            "Gemini CLI",
            "user",
            None,
            cfg,
        );
    }

    // A project `.mcp.json` can be reached twice when the same project appears under two key spellings.
    out.servers.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.runtime.cmp(&b.runtime))
            .then_with(|| a.source_file.cmp(&b.source_file))
            .then_with(|| a.project_path.cmp(&b.project_path))
    });
    out.servers.dedup_by(|a, b| {
        a.name == b.name
            && a.runtime == b.runtime
            && a.source_file.eq_ignore_ascii_case(&b.source_file)
            && a.project_path.as_deref().map(str::to_ascii_lowercase)
                == b.project_path.as_deref().map(str::to_ascii_lowercase)
    });
    out
}

fn read_json(path: &Path, out: &mut McpDiscoveryResult) -> Option<Value> {
    if !path.is_file() {
        return None;
    }
    out.scanned_sources
        .push(path.to_string_lossy().into_owned());
    let raw = match std::fs::read_to_string(path) {
        Ok(r) => r,
        Err(e) => {
            out.warnings.push(format!("{}: {}", path.display(), e));
            return None;
        }
    };
    match serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
        Ok(v) => Some(v),
        Err(e) => {
            out.warnings
                .push(format!("{}: invalid JSON ({})", path.display(), e));
            None
        }
    }
}

fn push_json_servers(
    out: &mut McpDiscoveryResult,
    container: &Value,
    runtime: &str,
    label: &str,
    scope: &str,
    project: Option<&str>,
    source: &Path,
) {
    let Some(map) = container.get("mcpServers").and_then(Value::as_object) else {
        return;
    };
    for (name, cfg) in map {
        out.servers.push(entry_from_json(
            name, cfg, runtime, label, scope, project, source, None,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn entry_from_json(
    name: &str,
    cfg: &Value,
    runtime: &str,
    label: &str,
    scope: &str,
    project: Option<&str>,
    source: &Path,
    version: Option<String>,
) -> McpServerEntry {
    let command = cfg
        .get("command")
        .and_then(Value::as_str)
        .map(str::to_string);
    let args: Vec<String> = cfg
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let raw_url = ["url", "serverUrl", "httpUrl"]
        .iter()
        .find_map(|k| cfg.get(*k).and_then(Value::as_str));
    let transport = cfg
        .get("type")
        .or_else(|| cfg.get("transport"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if raw_url.is_some() {
                "http".into()
            } else {
                "stdio".into()
            }
        });
    let enabled = !cfg
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    McpServerEntry {
        runtime: runtime.into(),
        runtime_label: label.into(),
        scope: scope.into(),
        project_path: project.map(str::to_string),
        name: name.to_string(),
        transport,
        command_found: command.as_deref().and_then(command_found),
        command,
        args: redact_args(&args),
        url: raw_url.map(redact_url),
        env_keys: object_keys(cfg.get("env")),
        header_keys: object_keys(cfg.get("headers")),
        enabled,
        version,
        source_file: source.to_string_lossy().into_owned(),
    }
}

fn object_keys(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// Claude Desktop extensions (`.dxt`/`.mcpb`): `Claude Extensions/<id>/manifest.json` + settings file.
fn scan_desktop_extensions(desktop_dir: &Path, out: &mut McpDiscoveryResult) {
    let ext_root = desktop_dir.join("Claude Extensions");
    let Ok(entries) = std::fs::read_dir(&ext_root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let manifest_path = dir.join("manifest.json");
        if !dir.is_dir() || !manifest_path.is_file() {
            continue;
        }
        let Some(manifest) = read_json(&manifest_path, out) else {
            continue;
        };
        let Some(mcp_cfg) = manifest.pointer("/server/mcp_config") else {
            continue;
        };
        let dir_str = dir.to_string_lossy().into_owned();
        let mut cfg = mcp_cfg.clone();
        if let Some(cmd) = cfg.get("command").and_then(Value::as_str) {
            cfg["command"] = Value::String(cmd.replace("${__dirname}", &dir_str));
        }
        if let Some(args) = cfg.get_mut("args").and_then(Value::as_array_mut) {
            for a in args.iter_mut() {
                if let Some(s) = a.as_str() {
                    *a = Value::String(s.replace("${__dirname}", &dir_str));
                }
            }
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let settings_path = desktop_dir
            .join("Claude Extensions Settings")
            .join(format!("{id}.json"));
        let enabled = std::fs::read_to_string(&settings_path)
            .ok()
            .and_then(|r| serde_json::from_str::<Value>(&r).ok())
            .and_then(|v| v.get("isEnabled").and_then(Value::as_bool))
            .unwrap_or(true);
        let name = manifest
            .get("display_name")
            .or_else(|| manifest.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let version = manifest
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut e = entry_from_json(
            &name,
            &cfg,
            "claude-desktop",
            "Claude Desktop",
            "extension",
            None,
            &manifest_path,
            version,
        );
        e.enabled = enabled;
        out.servers.push(e);
    }
}

fn scan_codex_toml(path: &Path, out: &mut McpDiscoveryResult) {
    if !path.is_file() {
        return;
    }
    out.scanned_sources
        .push(path.to_string_lossy().into_owned());
    let raw = match std::fs::read_to_string(path) {
        Ok(r) => r,
        Err(e) => {
            out.warnings.push(format!("{}: {}", path.display(), e));
            return;
        }
    };
    let doc = match raw.parse::<toml_edit::DocumentMut>() {
        Ok(d) => d,
        Err(e) => {
            // toml_edit's Display echoes the offending source line, which may hold a secret.
            let line = e
                .span()
                .map(|sp| raw[..sp.start.min(raw.len())].matches('\n').count() + 1);
            out.warnings.push(format!(
                "{}: invalid TOML at line {}",
                path.display(),
                line.map_or_else(|| "?".to_string(), |l| l.to_string())
            ));
            return;
        }
    };
    let Some(servers) = doc.get("mcp_servers").and_then(|i| i.as_table_like()) else {
        return;
    };
    for (name, item) in servers.iter() {
        let Some(t) = item.as_table_like() else {
            continue;
        };
        let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let args: Vec<String> = t
            .get("args")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let keys = |k: &str| -> Vec<String> {
            t.get(k)
                .and_then(|v| v.as_table_like())
                .map(|tt| tt.iter().map(|(k, _)| k.to_string()).collect())
                .unwrap_or_default()
        };
        let command = s("command");
        let url = s("url");
        out.servers.push(McpServerEntry {
            runtime: "codex".into(),
            runtime_label: "Codex CLI".into(),
            scope: "user".into(),
            project_path: None,
            name: name.to_string(),
            transport: if url.is_some() {
                "http".into()
            } else {
                "stdio".into()
            },
            command_found: command.as_deref().and_then(command_found),
            command,
            args: redact_args(&args),
            url: url.as_deref().map(redact_url),
            env_keys: keys("env"),
            header_keys: keys("http_headers"),
            enabled: t.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            version: None,
            source_file: path.to_string_lossy().into_owned(),
        });
    }
}

fn command_found(cmd: &str) -> Option<bool> {
    let p = Path::new(cmd);
    p.is_absolute().then(|| p.is_file())
}

/// Flag/key names are split into words (`--api-key`, `GITHUB_TOKEN`, `openaiApiKey`) and matched
/// per word, so `--keyboard` or `--author` are not mistaken for secrets.
fn is_secret_flag(flag: &str) -> bool {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in flag.trim_start_matches('-').chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    const EXACT: &[&str] = &[
        "key",
        "apikey",
        "token",
        "secret",
        "password",
        "passwd",
        "pwd",
        "pass",
        "auth",
        "authorization",
        "credential",
        "credentials",
        "bearer",
        "cookie",
        "pat",
        "jwt",
    ];
    words.iter().any(|w| {
        // Plurals (`--api-keys`, `--access-tokens`, `--secrets`) count too.
        // Match the raw word as well as the de-pluralised one, so `pass` is not reduced to `pas`.
        let singular = w.strip_suffix('s').filter(|s| s.len() >= 3);
        [Some(w.as_str()), singular].into_iter().flatten().any(|w| {
            EXACT.contains(&w)
                || ["apikey", "token", "secret", "password"]
                    .iter()
                    .any(|s| w.ends_with(s))
        })
    })
}

fn looks_like_secret_value(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    if lower.contains("bearer ") || lower.contains("basic ") {
        return true;
    }
    let known_prefix = [
        "sk-",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xapp-",
        "AKIA",
        "AIza",
        "glpat-",
        "eyJ",
    ]
    .iter()
    .any(|p| v.trim_start_matches('-').starts_with(p));
    let body = v.trim_start_matches('-');
    let opaque_blob = body.len() >= 32
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && body.chars().any(|c| c.is_ascii_digit())
        && body.chars().any(|c| c.is_ascii_alphabetic());
    known_prefix || opaque_blob
}

/// Redacts one argument that is not the value of a preceding secret flag.
fn redact_single_arg(a: &str) -> String {
    // `Authorization: Bearer x`, `X-Api-Key: x` (header-style).
    if let Some((k, _)) = a.split_once(':')
        && !k.contains("//")
        && !k.contains(['/', '\\'])
        && k.len() > 1
        && is_secret_flag(k.trim())
    {
        return format!("{}: {REDACTED}", k.trim());
    }
    // `--token=x`, `API_KEY=x`; other `--flag=value` keep the flag and redact inside the value.
    if let Some((k, v)) = a.split_once('=')
        && !k.contains("://")
    {
        if is_secret_flag(k) {
            return format!("{k}={REDACTED}");
        }
        if v.contains("://") || looks_like_secret_value(v) {
            return format!("{k}={}", redact_single_arg(v));
        }
    }
    if a.contains("://") {
        return redact_url(a);
    }
    if looks_like_secret_value(a) {
        return REDACTED.to_string();
    }
    a.to_string()
}

/// Replaces values of secret-named flags (`--api-key X`, `--token=X`, `API_KEY=X`), header-style
/// credentials, URL userinfo/queries and secret-looking literals with `<redacted>`, keeping flag
/// names visible. The value after a secret flag is always redacted, even if it starts with `-`.
pub fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for a in args {
        if redact_next {
            redact_next = false;
            out.push(REDACTED.to_string());
            continue;
        }
        if a.starts_with('-') && !a.contains('=') && is_secret_flag(a) {
            redact_next = true;
            out.push(a.clone());
            continue;
        }
        out.push(redact_single_arg(a));
    }
    out
}

/// True for a well-formed `host[:port]`: a hostname/IPv4 (`[A-Za-z0-9._~-]+`) or a bracketed
/// IPv6 literal, optionally followed by an all-digit port.
fn is_plain_authority(a: &str) -> bool {
    let all_digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit());
    if let Some(inner_and_port) = a.strip_prefix('[') {
        let Some((inner, after)) = inner_and_port.split_once(']') else {
            return false;
        };
        let inner_ok = !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
        return inner_ok && (after.is_empty() || after.strip_prefix(':').is_some_and(all_digits));
    }
    let (host, port) = match a.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (a, None),
    };
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~'))
        && port.is_none_or(all_digits)
}

/// Drops `user:pass@` credentials and any query string or fragment from a URL.
///
/// Fails closed instead of guessing: a well-formed `host[:port]` authority is kept; an authority
/// with `@` has its userinfo stripped (RFC 3986); a malformed authority (e.g. an unencoded `/`, `?`
/// or `]` inside a password) is stripped up to the first `@` that is followed by a well-formed
/// authority, and if there is none the whole remainder is redacted.
pub fn redact_url(url: &str) -> String {
    let Some(s) = url.find("://") else {
        return url.to_string();
    };
    let (scheme, rest) = (&url[..s + 3], &url[s + 3..]);
    fn authority_of(r: &str) -> &str {
        &r[..r.find(['/', '?', '#']).unwrap_or(r.len())]
    }
    let authority = authority_of(rest);
    let rest = if let Some(at) = authority.rfind('@') {
        &rest[at + 1..]
    } else if is_plain_authority(authority) {
        rest
    } else {
        let next_good_at = rest
            .match_indices('@')
            .map(|(i, _)| i)
            .find(|&i| is_plain_authority(authority_of(&rest[i + 1..])));
        match next_good_at {
            Some(i) => &rest[i + 1..],
            None if rest.contains('@') => return format!("{scheme}{REDACTED}"),
            None => rest,
        }
    };
    match rest.find(['?', '#']) {
        Some(i) => format!("{scheme}{}?{REDACTED}", &rest[..i]),
        None => format!("{scheme}{rest}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn redacts_secret_args_but_keeps_ordinary_ones() {
        let got = redact_args(&s(&[
            "--cli-mcp",
            "--api-key",
            "abc",
            "--token=xyz",
            "GITHUB_TOKEN=ghp_123",
            "sk-live-0000",
            "C:\\tools\\server.py",
            "--port",
            "8080",
            "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6",
        ]));
        assert_eq!(
            got,
            s(&[
                "--cli-mcp",
                "--api-key",
                REDACTED,
                "--token=<redacted>",
                "GITHUB_TOKEN=<redacted>",
                REDACTED,
                "C:\\tools\\server.py",
                "--port",
                "8080",
                REDACTED,
            ])
        );
        // The value after a secret flag is redacted even when it starts with '-' (QA C129 #1).
        assert_eq!(
            redact_args(&s(&["--token", "-abcDEF123"])),
            s(&["--token", REDACTED])
        );
    }

    #[test]
    fn redaction_closes_qa_c129_bypasses() {
        // #2 header-style credentials, standalone or after --header.
        assert_eq!(
            redact_args(&s(&["--header", "Authorization: Bearer abc.def"])),
            s(&["--header", "Authorization: <redacted>"])
        );
        assert_eq!(
            redact_args(&s(&["X-Api-Key: k123"])),
            s(&["X-Api-Key: <redacted>"])
        );
        assert_eq!(redact_args(&s(&["Bearer abc"])), s(&[REDACTED]));
        // #3 URL userinfo + query inside args, bare or as a flag value.
        assert_eq!(
            redact_args(&s(&["--server=https://u:p@host/x?k=v"])),
            s(&["--server=https://host/x?<redacted>"])
        );
        assert_eq!(
            redact_args(&s(&["postgres://u:p@h/db"])),
            s(&["postgres://h/db"])
        );
        // P2: no over-redaction of look-alike flag names.
        assert_eq!(
            redact_args(&s(&["--keyboard=us", "--author", "me", "--monkey-patch"])),
            s(&["--keyboard=us", "--author", "me", "--monkey-patch"])
        );
        for f in [
            "--api-key",
            "GITHUB_TOKEN",
            "openaiApiKey",
            "--client-secret",
            "PGPASSWORD",
        ] {
            assert!(is_secret_flag(f), "{f} should be secret");
        }
        // Ordinary values are untouched.
        assert_eq!(
            redact_args(&s(&[
                "C:\\tools\\server.py",
                "--port",
                "8080",
                "-y",
                "@scope/pkg"
            ])),
            s(&["C:\\tools\\server.py", "--port", "8080", "-y", "@scope/pkg"])
        );
    }

    #[test]
    fn invalid_codex_toml_warning_does_not_echo_source() {
        let tmp = tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(
            &cfg,
            "[mcp_servers.x]\ncommand = \"node\"\napi_key = sk-unquoted-SECRET\n",
        )
        .unwrap();
        let mut out = McpDiscoveryResult::default();
        scan_codex_toml(&cfg, &mut out);
        assert_eq!(out.warnings.len(), 1);
        assert!(
            out.warnings[0].contains("invalid TOML at line 3"),
            "{}",
            out.warnings[0]
        );
        assert!(!out.warnings[0].contains("SECRET"));
    }

    #[test]
    fn redaction_closes_qa_c130_findings() {
        // A: plural secret flags.
        assert_eq!(
            redact_args(&s(&[
                "--api-keys",
                "v1",
                "--access-tokens",
                "v2",
                "--secrets",
                "v3"
            ])),
            s(&[
                "--api-keys",
                REDACTED,
                "--access-tokens",
                REDACTED,
                "--secrets",
                REDACTED
            ])
        );
        // Negative: plural stripping must not create false positives.
        // C131: words ending in 's' that are secrets in their own right still match.
        assert_eq!(
            redact_args(&s(&[
                "--pass",
                "hunter2",
                "DB_PASS=x",
                "--credentials",
                "c"
            ])),
            s(&[
                "--pass",
                REDACTED,
                "DB_PASS=<redacted>",
                "--credentials",
                REDACTED
            ])
        );
        assert_eq!(redact_url("http://[::1]/a@b"), "http://[::1]/a@b");
        assert_eq!(redact_url("http://u:p@[::1]:8080/x"), "http://[::1]:8080/x");
        for f in ["--keyboards", "--ports", "--authors", "--paths"] {
            assert!(!is_secret_flag(f), "{f} must not be treated as secret");
        }
        // B: host:port and '@' in the path are not userinfo.
        assert_eq!(
            redact_url("https://host:8080/npm/@scope/pkg"),
            "https://host:8080/npm/@scope/pkg"
        );
        assert_eq!(
            redact_url("http://127.0.0.1:8080/a@b"),
            "http://127.0.0.1:8080/a@b"
        );
        assert_eq!(redact_url("https://u:p@host:8443/x"), "https://host:8443/x");
    }

    /// Every URL witness from QA Cases C129-C132 in one table, so a tweak for one case
    /// cannot silently regress another.
    #[test]
    fn redact_url_witness_table() {
        let cases = [
            // credentials stripped
            (
                "https://u:p@mcp.example.com/sse?key=1",
                "https://mcp.example.com/sse?<redacted>",
            ),
            ("https://u:p@host:8443/x", "https://host:8443/x"),
            ("https://u:pa?ss@host/x", "https://host/x"),
            ("https://u:pa/ss@host/x", "https://host/x"),
            ("http://u:p]/ss@host", "http://host"),
            ("http://u:p@[::1]:8080/x", "http://[::1]:8080/x"),
            ("postgres://u:p@h/db", "postgres://h/db"),
            ("http://[u:pa/ss@host/x", "http://host/x"),
            ("http://u:p]/ss@[bad/x", "http://<redacted>"),
            // ordinary URLs untouched
            ("https://mcp.example.com/mcp", "https://mcp.example.com/mcp"),
            ("https://h.example/a@b", "https://h.example/a@b"),
            (
                "https://host:8080/npm/@scope/pkg",
                "https://host:8080/npm/@scope/pkg",
            ),
            ("http://127.0.0.1:8080/a@b", "http://127.0.0.1:8080/a@b"),
            ("http://[::1]/a@b", "http://[::1]/a@b"),
            ("http://[::1]:3000/mcp", "http://[::1]:3000/mcp"),
        ];
        for (input, want) in cases {
            assert_eq!(redact_url(input), want, "redact_url({input})");
        }
    }

    #[test]
    fn redacts_url_credentials_and_query() {
        // P2: '?' or '/' inside the password must not leak a prefix of it.
        assert_eq!(redact_url("https://u:pa?ss@host/x"), "https://host/x");
        assert_eq!(redact_url("https://u:pa/ss@host/x"), "https://host/x");
        assert_eq!(
            redact_url("https://u:p@mcp.example.com/sse?key=1"),
            "https://mcp.example.com/sse?<redacted>"
        );
        assert_eq!(
            redact_url("https://mcp.example.com/mcp"),
            "https://mcp.example.com/mcp"
        );
        // Negative: an `@` in the path is not userinfo.
        assert_eq!(redact_url("https://h.example/a@b"), "https://h.example/a@b");
    }

    #[test]
    fn discovers_servers_across_runtimes_without_leaking_secrets() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();

        let desktop = root.join("Claude");
        std::fs::create_dir_all(desktop.join("Claude Extensions/ant.fs")).unwrap();
        std::fs::create_dir_all(desktop.join("Claude Extensions Settings")).unwrap();
        std::fs::write(
            desktop.join("claude_desktop_config.json"),
            r#"{"mcpServers":{"browser-use":{"command":"C:\\nope\\browser-use.exe","args":["--cli-mcp"],"env":{"BROWSER_USE_API_KEY":"bu_secret_value"}}}}"#,
        )
        .unwrap();
        std::fs::write(
            desktop.join("Claude Extensions/ant.fs/manifest.json"),
            r#"{"display_name":"Filesystem","version":"1.0","server":{"mcp_config":{"command":"node","args":["${__dirname}/dist/index.js"]}}}"#,
        )
        .unwrap();
        std::fs::write(
            desktop.join("Claude Extensions Settings/ant.fs.json"),
            r#"{"isEnabled":false}"#,
        )
        .unwrap();

        let project = root.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join(".mcp.json"),
            r#"{"mcpServers":{"shared":{"type":"http","url":"https://x.example/mcp?token=t"}}}"#,
        )
        .unwrap();
        let cc = root.join(".claude.json");
        let proj_key = project.to_string_lossy().replace('\\', "/");
        std::fs::write(
            &cc,
            format!(
                r#"{{"mcpServers":{{"powerpoint":{{"command":"python"}}}},"projects":{{"{proj_key}":{{"mcpServers":{{"local-db":{{"command":"npx","args":["db-mcp","--password","hunter2"]}}}}}}}}}}"#
            ),
        )
        .unwrap();

        let codex = root.join("config.toml");
        std::fs::write(
            &codex,
            "[mcp_servers.node_repl]\ncommand = \"node\"\nargs = [\"repl.js\"]\nenabled = false\n[mcp_servers.node_repl.env]\nSECRET = \"s\"\n",
        )
        .unwrap();

        let agy = root.join("mcp_config.json");
        std::fs::write(
            &agy,
            r#"{"mcpServers":{"browser-use":{"command":"browser-use.exe","args":["--cli-mcp"]}}}"#,
        )
        .unwrap();
        let gemini = root.join("settings.json");
        std::fs::write(&gemini, "not json").unwrap();

        let res = scan_mcp_servers_with_roots(&McpRoots {
            claude_desktop_dir: Some(desktop),
            claude_code_json: Some(cc),
            codex_config_toml: Some(codex),
            antigravity_mcp_config: Some(agy),
            gemini_settings: Some(gemini),
        });

        let names: Vec<(&str, &str, &str)> = res
            .servers
            .iter()
            .map(|e| (e.name.as_str(), e.runtime.as_str(), e.scope.as_str()))
            .collect();
        assert!(names.contains(&("browser-use", "claude-desktop", "user")));
        assert!(names.contains(&("browser-use", "antigravity-cli", "user")));
        assert!(names.contains(&("Filesystem", "claude-desktop", "extension")));
        assert!(names.contains(&("powerpoint", "claude-code", "user")));
        assert!(names.contains(&("local-db", "claude-code", "project")));
        assert!(names.contains(&("shared", "claude-code", "project")));
        assert!(names.contains(&("node_repl", "codex", "user")));

        let bu = res
            .servers
            .iter()
            .find(|e| e.runtime == "claude-desktop" && e.name == "browser-use")
            .unwrap();
        assert_eq!(bu.env_keys, vec!["BROWSER_USE_API_KEY".to_string()]);
        assert_eq!(
            bu.command_found,
            Some(false),
            "missing absolute binary is flagged"
        );
        let fs = res.servers.iter().find(|e| e.name == "Filesystem").unwrap();
        assert!(!fs.enabled);
        assert!(fs.args[0].ends_with("/dist/index.js") && !fs.args[0].contains("${__dirname}"));
        let db = res.servers.iter().find(|e| e.name == "local-db").unwrap();
        assert_eq!(db.args, s(&["db-mcp", "--password", REDACTED]));
        let shared = res.servers.iter().find(|e| e.name == "shared").unwrap();
        assert_eq!(
            shared.url.as_deref(),
            Some("https://x.example/mcp?<redacted>")
        );
        let codex_e = res.servers.iter().find(|e| e.name == "node_repl").unwrap();
        assert!(!codex_e.enabled);
        assert_eq!(codex_e.env_keys, vec!["SECRET".to_string()]);

        // Negative: no secret value appears anywhere in the serialized result; bad JSON is a warning.
        let blob = serde_json::to_string(&res).unwrap();
        for secret in ["bu_secret_value", "hunter2", "token=t", "\"s\""] {
            assert!(!blob.contains(secret), "leaked {secret}");
        }
        assert!(res.warnings.iter().any(|w| w.contains("invalid JSON")));
    }
}
