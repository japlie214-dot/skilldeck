use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::error::{Result, SkillError};

/// Handles all three real-world `allowed-tools` syntaxes (Part 1 §3.2):
/// 1. Space-separated string (agentskills.io spec): `"Read Grep Bash"`
/// 2. Comma-separated string (Claude legacy): `"Read,Write,Bash(git:*)"`
/// 3. Native YAML sequence (Claude Code v2.1+): `["Read", "Bash(git log:*)"]`
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AllowedTools {
    List(Vec<String>),
    Delimited(String),
}

impl AllowedTools {
    /// Splits into normalized tool tokens without breaking parenthesized scopes like `Bash(git log:*)`.
    pub fn normalized_tokens(&self) -> Vec<String> {
        match self {
            Self::List(items) => items
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            Self::Delimited(raw) => split_respecting_parens(raw),
        }
    }
}

/// Splits a delimited string on commas or whitespace outside parentheses `(...)`.
pub fn split_respecting_parens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut depth: usize = 0;

    for ch in raw.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' | ' ' | '\t' | '\n' | '\r' if depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    tokens.push(trimmed.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        tokens.push(trimmed.to_string());
    }
    tokens
}

/// Lossless frontmatter model. Standard `agentskills.io` fields are strongly typed;
/// all harness-specific extensions round-trip intact via `extra`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillFrontmatter {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<String>,
    #[serde(rename = "allowed-tools", default, skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<AllowedTools>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, serde_yaml_ng::Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml_ng::Value>,
}

impl SkillFrontmatter {
    /// Extracts creator / author attribution from `metadata` (`author`, `creator`, `owner`, `publisher`)
    /// or top-level frontmatter extension fields.
    pub fn creator_hint(&self) -> Option<String> {
        for key in ["author", "creator", "owner", "publisher"] {
            if let Some(v) = self.metadata.get(key).and_then(|val| val.as_str()) {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
            if let Some(v) = self.extra.get(key).and_then(|val| val.as_str()) {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    }

    /// Extracts declared version from `metadata.version` or top-level `version` field.
    pub fn version_hint(&self) -> Option<String> {
        for val in [self.metadata.get("version"), self.extra.get("version")].into_iter().flatten() {
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            } else if let Some(n) = val.as_u64() {
                return Some(n.to_string());
            } else if let Some(n) = val.as_f64() {
                return Some(n.to_string());
            }
        }
        None
    }
}

/// Result of parsing a `SKILL.md` file after BOM removal and CRLF normalization.
#[derive(Debug, Clone)]
pub struct ParsedSkillMd {
    pub frontmatter: SkillFrontmatter,
    pub body: String,
    pub description_chars: usize,
    pub body_tokens_est: usize,
}

/// Parses `SKILL.md` content, stripping optional UTF-8 BOM and normalizing `\r\n` -> `\n`.
pub fn parse_skill_md(raw: &str) -> Result<ParsedSkillMd> {
    let no_bom = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let normalized = no_bom.replace("\r\n", "\n");

    let after_start = normalized
        .strip_prefix("---\n")
        .ok_or_else(|| SkillError::Frontmatter("SKILL.md must begin with '---' YAML frontmatter".into()))?;

    let (yaml_block, body) = if let Some(idx) = after_start.find("\n---\n") {
        let yaml = &after_start[..idx];
        let rest = &after_start[idx + 5..];
        (yaml, rest.to_string())
    } else if let Some(idx) = after_start.find("\n---") {
        let tail = &after_start[idx + 4..];
        if tail.trim().is_empty() {
            (&after_start[..idx], String::new())
        } else {
            return Err(SkillError::Frontmatter(
                "closing frontmatter delimiter '---' must be followed by a newline".into(),
            ));
        }
    } else {
        return Err(SkillError::Frontmatter(
            "missing closing '---' YAML frontmatter delimiter".into(),
        ));
    };

    let frontmatter: SkillFrontmatter = serde_yaml_ng::from_str(yaml_block).or_else(|orig_err| {
        let sanitized = quote_unquoted_colon_scalars(yaml_block);
        serde_yaml_ng::from_str(&sanitized)
            .map_err(|_| SkillError::Frontmatter(format!("YAML parse error: {}", orig_err)))
    })?;

    if frontmatter.name.trim().is_empty() {
        return Err(SkillError::Frontmatter("frontmatter 'name' must be non-empty".into()));
    }

    let description_chars = frontmatter.description.chars().count();
    let body_tokens_est = estimate_tokens(&body);

    Ok(ParsedSkillMd {
        frontmatter,
        body,
        description_chars,
        body_tokens_est,
    })
}

/// Quotes single-line top-level scalar values like `description: foo (bar: baz)` that contain `: ` without YAML quotes.
fn quote_unquoted_colon_scalars(yaml: &str) -> String {
    yaml.lines()
        .map(|line| {
            if let Some((key, val)) = line.split_once(':') {
                let k_trim = key.trim();
                let v_trim = val.trim();
                if !key.starts_with(' ')
                    && !key.starts_with('\t')
                    && matches!(k_trim, "description" | "compatibility" | "license" | "name")
                    && !v_trim.is_empty()
                    && !v_trim.starts_with('"')
                    && !v_trim.starts_with('\'')
                    && !v_trim.starts_with('|')
                    && !v_trim.starts_with('>')
                    && !v_trim.starts_with('[')
                    && !v_trim.starts_with('{')
                    && v_trim.contains(": ")
                {
                    let escaped = v_trim.replace('\\', "\\\\").replace('"', "\\\"");
                    return format!("{}: \"{}\"", key, escaped);
                }
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Calibrated fast token estimator (`ceil(utf8_chars / 3.8)` per Part 3 §4.1).
pub fn estimate_tokens(text: &str) -> usize {
    let chars = text.chars().count();
    if chars == 0 {
        0
    } else {
        ((chars as f64) / 3.8).ceil() as usize
    }
}

/// Serializes a `SkillFrontmatter` and Markdown body into a canonical `SKILL.md` string.
pub fn serialize_skill_md(frontmatter: &SkillFrontmatter, body: &str) -> Result<String> {
    let yaml = serde_yaml_ng::to_string(frontmatter)
        .map_err(|e| SkillError::Serialization(format!("YAML serialize error: {}", e)))?;
    let yaml_trimmed = yaml.trim_end_matches('\n');
    let body_trimmed = body.trim_start_matches('\n');
    if body_trimmed.is_empty() {
        Ok(format!("---\n{}\n---\n", yaml_trimmed))
    } else {
        Ok(format!("---\n{}\n---\n\n{}", yaml_trimmed, body_trimmed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_allowed_tools_all_three_syntaxes() {
        let space = "\u{FEFF}---\r\nname: demo\r\ndescription: Space tools\r\nallowed-tools: Read Grep Bash\r\ncontext: fork\r\n---\r\n# Body\r\n";
        let comma = "---\nname: demo\ndescription: Comma tools\nallowed-tools: Read,Write,Bash(git log:*, status)\n---\nBody\n";
        let list = "---\nname: demo\ndescription: List tools\nallowed-tools:\n  - Read\n  - Bash(git log:*)\n---\nBody\n";

        let p1 = parse_skill_md(space).unwrap();
        assert_eq!(
            p1.frontmatter.allowed_tools.as_ref().unwrap().normalized_tokens(),
            vec!["Read", "Grep", "Bash"]
        );
        assert!(p1.frontmatter.extra.contains_key("context"));

        let p2 = parse_skill_md(comma).unwrap();
        assert_eq!(
            p2.frontmatter.allowed_tools.as_ref().unwrap().normalized_tokens(),
            vec!["Read", "Write", "Bash(git log:*, status)"]
        );

        let p3 = parse_skill_md(list).unwrap();
        assert_eq!(
            p3.frontmatter.allowed_tools.as_ref().unwrap().normalized_tokens(),
            vec!["Read", "Bash(git log:*)"]
        );

        let unquoted_colon = "---\nname: coom\ndescription: Coordination hub. (Full plugin name: coommunity). Use for DMs.\n---\n# Body\n";
        let p4 = parse_skill_md(unquoted_colon).unwrap();
        assert_eq!(p4.frontmatter.name, "coom");
        assert!(p4.frontmatter.description.contains("Full plugin name: coommunity"));
    }

    #[test]
    fn frontmatter_nested_metadata_map_parses_cleanly() {
        let nested = r#"---
name: pr
description: "Use when writing a PR body."
metadata:
  author: Matt Pocock
  version: 2
  credits:
    skill: show-me
    author: Dex Horthy
    organisation: Humanlayer
---
# PR Body
"#;
        let parsed = parse_skill_md(nested).unwrap();
        assert_eq!(parsed.frontmatter.name, "pr");
        assert_eq!(parsed.frontmatter.creator_hint().as_deref(), Some("Matt Pocock"));
        assert_eq!(parsed.frontmatter.version_hint().as_deref(), Some("2"));
        assert!(parsed.frontmatter.metadata.contains_key("credits"));
    }
}
