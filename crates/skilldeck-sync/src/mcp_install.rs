//! Adding an MCP server that was scanned in Quarantine to an agent, through the agent's own CLI.
//!
//! The launch command comes only from the scanned source's `server.json` (the MCP registry
//! format), never from the browser, so what gets registered is what was vetted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::marketplace::NativeCliCommandSpec;

/// What Skilldeck would register for a scanned MCP server, or why it can't.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpProposal {
    /// Short name the agents will know it by (last part of the registry name).
    pub name: String,
    /// `stdio` when there is a package to launch; otherwise only a remote URL exists.
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    /// Streamable-HTTP endpoint, when the server also runs as a hosted service.
    pub remote_url: Option<String>,
    /// Environment variable names the server says it needs. Values are never read or stored.
    pub required_env: Vec<String>,
    /// Set when the server can't be added automatically, with the reason.
    pub blocked: Option<String>,
}

fn clean_name(raw: &str) -> Option<String> {
    let last = raw.rsplit('/').next()?.trim().to_ascii_lowercase();
    let ok = !last.is_empty()
        && !last.starts_with('-')
        && !last.starts_with('.')
        && last.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    ok.then_some(last)
}

/// An argument value is usable only when it is a literal: no `{placeholder}` for the user to fill.
fn literal(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    (!s.is_empty() && !s.contains('{') && !s.contains('}')).then(|| s.to_string())
}

/// Reads `server.json` at the root of a scanned source. `None` when there is none.
pub fn mcp_proposal(src_dir: &Path) -> Option<McpProposal> {
    let text = std::fs::read_to_string(src_dir.join("server.json")).ok()?;
    let mut p = McpProposal {
        name: String::new(),
        transport: "stdio".into(),
        command: None,
        args: Vec::new(),
        remote_url: None,
        required_env: Vec::new(),
        blocked: None,
    };
    let json: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => {
            p.blocked = Some("server.json isn't valid JSON.".into());
            return Some(p);
        }
    };
    p.remote_url = json["remotes"]
        .as_array()
        .and_then(|r| r.iter().find(|x| x["type"] == "streamable-http"))
        .and_then(|x| x["url"].as_str())
        .filter(|u| u.starts_with("https://"))
        .map(str::to_string);
    match json["name"].as_str().and_then(clean_name) {
        Some(n) => p.name = n,
        None => {
            p.blocked = Some("server.json has no usable name.".into());
            return Some(p);
        }
    }

    let Some(pkg) = json["packages"].as_array().and_then(|a| {
        a.iter()
            .find(|x| x["transport"]["type"].as_str().unwrap_or("stdio") == "stdio")
    }) else {
        p.transport = "http".into();
        if p.remote_url.is_none() {
            p.blocked = Some("server.json lists no package to launch and no hosted URL.".into());
        }
        return Some(p);
    };

    let ident = pkg["identifier"].as_str().unwrap_or("").trim();
    if ident.is_empty() || ident.starts_with('-') || ident.contains(char::is_whitespace) {
        p.blocked = Some("server.json's package name isn't usable.".into());
        return Some(p);
    }
    let (cmd, mut args): (&str, Vec<String>) = match (
        pkg["registryType"].as_str().unwrap_or(""),
        pkg["runtimeHint"].as_str(),
    ) {
        ("pypi", Some("uvx") | None) => ("uvx", vec![ident.into()]),
        ("npm", Some("npx") | None) => ("npx", vec!["-y".into(), ident.into()]),
        ("oci", Some("docker") | None) => {
            ("docker", vec!["run".into(), "-i".into(), "--rm".into(), ident.into()])
        }
        (kind, hint) => {
            p.blocked = Some(format!(
                "Skilldeck doesn't know how to launch a {} package{}.",
                if kind.is_empty() { "unknown" } else { kind },
                hint.map(|h| format!(" with {h}")).unwrap_or_default()
            ));
            return Some(p);
        }
    };
    for a in pkg["packageArguments"].as_array().into_iter().flatten() {
        let value = a.get("value").and_then(literal);
        match (a["type"].as_str(), a["name"].as_str(), value) {
            (Some("positional"), _, Some(v)) => args.push(v),
            (Some("named"), Some(n), Some(v)) => {
                args.push(n.to_string());
                args.push(v);
            }
            (Some("named"), Some(n), None) if a.get("value").is_none() && a.get("isRequired") != Some(&Value::Bool(true)) => {
                args.push(n.to_string());
            }
            _ if a["isRequired"] == true => {
                p.blocked = Some("server.json needs an argument you have to fill in.".into());
                return Some(p);
            }
            _ => {}
        }
    }
    for e in pkg["environmentVariables"].as_array().into_iter().flatten() {
        if e["isRequired"] == true
            && let Some(n) = e["name"].as_str()
        {
            p.required_env.push(n.to_string());
        }
    }
    p.command = Some(cmd.into());
    p.args = args;
    Some(p)
}

/// Agents whose CLI can register an MCP server, verified against their `--help`.
pub fn mcp_add_support(harness_id: &str) -> std::result::Result<(), &'static str> {
    match harness_id {
        "claude-code" | "codex" => Ok(()),
        "antigravity-cli" => Err("Antigravity has no command to add an MCP server; add it in its MCP settings."),
        _ => Err("Skilldeck hasn't verified this agent's MCP command yet."),
    }
}

/// `claude mcp add -s user <name> -- <cmd> <args…>` or `codex mcp add <name> -- <cmd> <args…>`
/// (`--url` for hosted-only servers). Everything after `--` is passed through literally.
pub fn build_mcp_add_command(
    harness_id: &str,
    program: PathBuf,
    p: &McpProposal,
) -> skilldeck_core::Result<NativeCliCommandSpec> {
    use skilldeck_core::SkillError;
    mcp_add_support(harness_id).map_err(|why| SkillError::InvalidArgs(why.into()))?;
    if let Some(why) = &p.blocked {
        return Err(SkillError::InvalidArgs(why.clone()));
    }
    if clean_name(&p.name).as_deref() != Some(p.name.as_str()) {
        return Err(SkillError::InvalidArgs("unusable MCP server name".into()));
    }
    let mut args: Vec<String> = vec!["mcp".into(), "add".into()];
    if harness_id == "claude-code" {
        args.extend(["--scope".into(), "user".into()]);
    }
    match (&p.command, &p.remote_url) {
        (Some(cmd), _) => {
            args.push(p.name.clone());
            args.push("--".into());
            args.push(cmd.clone());
            args.extend(p.args.iter().cloned());
        }
        (None, Some(url)) => {
            if harness_id == "claude-code" {
                args.extend(["--transport".into(), "http".into()]);
                args.push(p.name.clone());
                args.push(url.clone());
            } else {
                args.push(p.name.clone());
                args.extend(["--url".into(), url.clone()]);
            }
        }
        (None, None) => return Err(SkillError::InvalidArgs("nothing to launch".into())),
    }
    let exe = program
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| program.to_string_lossy().to_string());
    Ok(NativeCliCommandSpec {
        harness_id: harness_id.into(),
        action: "mcp_add".into(),
        display_command: format!("{} {}", exe, args.join(" ")),
        program,
        args,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, body: &str) {
        std::fs::write(dir.join("server.json"), body).unwrap();
    }

    #[test]
    fn browser_use_style_server_json_becomes_a_uvx_launch() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            r#"{"name":"io.github.browser-use/browser-use","packages":[{"registryType":"pypi","identifier":"browser-use","runtimeHint":"uvx","packageArguments":[{"type":"positional","value":"--cli-mcp"}],"environmentVariables":[{"name":"OPENAI_API_KEY","isRequired":true}],"transport":{"type":"stdio"}}],"remotes":[{"type":"streamable-http","url":"https://api.browser-use.com/mcp"}]}"#,
        );
        let p = mcp_proposal(d.path()).unwrap();
        assert_eq!(p.name, "browser-use");
        assert_eq!(p.command.as_deref(), Some("uvx"));
        assert_eq!(p.args, vec!["browser-use", "--cli-mcp"]);
        assert_eq!(p.required_env, vec!["OPENAI_API_KEY"]);
        assert!(p.blocked.is_none());

        let c = build_mcp_add_command("claude-code", PathBuf::from("claude"), &p).unwrap();
        assert_eq!(c.args, vec!["mcp", "add", "--scope", "user", "browser-use", "--", "uvx", "browser-use", "--cli-mcp"]);
        let x = build_mcp_add_command("codex", PathBuf::from("codex"), &p).unwrap();
        assert_eq!(x.args, vec!["mcp", "add", "browser-use", "--", "uvx", "browser-use", "--cli-mcp"]);
    }

    #[test]
    fn placeholders_odd_names_unknown_runtimes_and_other_agents_are_refused() {
        let d = tempfile::tempdir().unwrap();
        // A required argument left as a placeholder: never guessed.
        write(d.path(), r#"{"name":"x/tool","packages":[{"registryType":"npm","identifier":"tool","packageArguments":[{"type":"named","name":"--root","value":"{path}","isRequired":true}]}]}"#);
        let p = mcp_proposal(d.path()).unwrap();
        assert!(p.blocked.is_some());
        assert!(build_mcp_add_command("claude-code", PathBuf::from("claude"), &p).is_err());

        // A name that would read as a CLI flag.
        write(d.path(), r#"{"name":"x/--evil","packages":[{"registryType":"npm","identifier":"tool"}]}"#);
        assert!(mcp_proposal(d.path()).unwrap().blocked.is_some());
        // Names that are only dots (path-like).
        write(d.path(), r#"{"name":"x/..","packages":[{"registryType":"npm","identifier":"tool"}]}"#);
        assert!(mcp_proposal(d.path()).unwrap().blocked.is_some());
        // A package name that would read as a flag.
        write(d.path(), r#"{"name":"x/tool","packages":[{"registryType":"npm","identifier":"--yes"}]}"#);
        assert!(mcp_proposal(d.path()).unwrap().blocked.is_some());
        // A runtime Skilldeck doesn't know.
        write(d.path(), r#"{"name":"x/tool","packages":[{"registryType":"nuget","identifier":"Tool"}]}"#);
        assert!(mcp_proposal(d.path()).unwrap().blocked.unwrap().contains("nuget"));
        // Bad JSON and no server.json.
        write(d.path(), "{nope");
        assert!(mcp_proposal(d.path()).unwrap().blocked.is_some());
        let empty = tempfile::tempdir().unwrap();
        assert!(mcp_proposal(empty.path()).is_none());

        // Agents without a verified command.
        write(d.path(), r#"{"name":"x/tool","packages":[{"registryType":"npm","identifier":"tool"}]}"#);
        let ok = mcp_proposal(d.path()).unwrap();
        assert!(build_mcp_add_command("antigravity-cli", PathBuf::from("agy"), &ok).is_err());
        assert!(build_mcp_add_command("cursor", PathBuf::from("cursor"), &ok).is_err());
        assert_eq!(ok.args, vec!["-y", "tool"]);
    }

    #[test]
    fn hosted_only_servers_use_the_url_and_only_https() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), r#"{"name":"x/hosted","remotes":[{"type":"streamable-http","url":"https://h.example/mcp"}]}"#);
        let p = mcp_proposal(d.path()).unwrap();
        let c = build_mcp_add_command("claude-code", PathBuf::from("claude"), &p).unwrap();
        assert_eq!(c.args, vec!["mcp", "add", "--scope", "user", "--transport", "http", "hosted", "https://h.example/mcp"]);
        let x = build_mcp_add_command("codex", PathBuf::from("codex"), &p).unwrap();
        assert_eq!(x.args, vec!["mcp", "add", "hosted", "--url", "https://h.example/mcp"]);

        write(d.path(), r#"{"name":"x/hosted","remotes":[{"type":"streamable-http","url":"http://plain.example/mcp"}]}"#);
        assert!(mcp_proposal(d.path()).unwrap().blocked.is_some());
    }
}
