use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::rules::Severity;
use crate::scanner::SecurityFinding;

/// Embedded custom Opengrep rules targeting malicious plugin hooks (`hooks/`).
pub const HOOKS_RULES_YAML: &str = include_str!("hooks_rules.yaml");

/// Normalized security finding produced by deduplicating Stage 1 engines
/// (`Built-in`, `SkillSpector`, `Trivy`, `Opengrep`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NormalizedFinding {
    pub id: String,
    pub engines: Vec<String>,
    pub engine_display: String,
    pub rule_id: String,
    pub category: String,
    #[serde(default = "default_attack_surface")]
    pub attack_surface: String,
    pub severity: Severity,
    pub file_path: String,
    pub start_line: usize,
    pub message: String,
    pub fingerprint: String,
}

fn default_attack_surface() -> String {
    "code".into()
}

/// Assigns each normalized finding to one of the four v0.6.1 UI attack-surface buckets:
/// `config_hooks` | `skills` | `code` | `deps_secrets`.
pub fn classify_attack_surface(file_path: &str, category: &str) -> &'static str {
    let lower = file_path.replace('\\', "/").to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    let is_config_or_hook = lower.starts_with(".claude-plugin/")
        || lower.starts_with(".codex-plugin/")
        || lower.starts_with(".cursor-plugin/")
        || lower.starts_with(".github/plugin/")
        || lower.starts_with("hooks/")
        || lower.contains("/hooks/")
        || matches!(
            file_name,
            "plugin.json"
                | "marketplace.json"
                | "gemini-extension.json"
                | "hooks.json"
                | ".mcp.json"
                | "mcp.json"
                | "mcp-tools.json"
        );

    if category == "vulnerability"
        || category == "secret"
        || category == "secret_leak"
        || matches!(
            file_name,
            "package-lock.json"
                | "pnpm-lock.yaml"
                | "yarn.lock"
                | "uv.lock"
                | "requirements.txt"
                | "cargo.lock"
                | "poetry.lock"
                | ".env"
                | ".env.local"
                | ".env.example"
        )
        || lower.ends_with(".lock")
        || lower.starts_with("dockerfile")
        || lower.contains("/dockerfile")
    {
        return "deps_secrets";
    }

    if is_config_or_hook {
        return "config_hooks";
    }

    if category == "misconfig" || category == "misconfiguration" {
        return "deps_secrets";
    }

    if file_name == "skill.md"
        || lower.starts_with("skills/")
        || lower.starts_with("skill-data/")
        || lower.contains("/references/")
        || lower.ends_with(".md")
    {
        return "skills";
    }

    "code"
}

#[derive(Debug, Deserialize)]
struct SarifDocument {
    #[serde(default)]
    runs: Vec<SarifRun>,
}

#[derive(Debug, Deserialize)]
struct SarifRun {
    tool: Option<SarifTool>,
    #[serde(default)]
    results: Vec<SarifResult>,
    #[serde(default)]
    invocations: Vec<SarifInvocation>,
}

#[derive(Debug, Deserialize)]
struct SarifInvocation {
    #[serde(rename = "executionSuccessful", default = "default_true_sarif")]
    execution_successful: bool,
    #[serde(rename = "toolExecutionNotifications", default)]
    tool_execution_notifications: Vec<SarifNotification>,
}

fn default_true_sarif() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct SarifNotification {
    #[serde(default)]
    level: Option<String>,
    message: Option<SarifMessage>,
}

#[derive(Debug, Deserialize)]
struct SarifTool {
    driver: Option<SarifDriver>,
}

#[derive(Debug, Deserialize)]
struct SarifDriver {
    #[serde(default)]
    name: String,
    #[serde(default)]
    rules: Vec<SarifRuleDescriptor>,
}

#[derive(Debug, Deserialize)]
struct SarifRuleDescriptor {
    #[serde(default)]
    id: String,
    #[serde(rename = "shortDescription")]
    short_description: Option<SarifMessage>,
    #[serde(rename = "defaultConfiguration")]
    default_configuration: Option<SarifConfiguration>,
    #[serde(default)]
    properties: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct SarifConfiguration {
    level: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SarifMessage {
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SarifResult {
    #[serde(rename = "ruleId", default)]
    rule_id: Option<String>,
    #[serde(default)]
    level: Option<String>,
    message: Option<SarifMessage>,
    #[serde(default)]
    locations: Vec<SarifLocation>,
    #[serde(default)]
    fingerprints: BTreeMap<String, String>,
    #[serde(rename = "partialFingerprints", default)]
    partial_fingerprints: BTreeMap<String, String>,
    #[serde(default)]
    properties: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct SarifLocation {
    #[serde(rename = "physicalLocation")]
    physical_location: Option<SarifPhysicalLocation>,
}

#[derive(Debug, Deserialize)]
struct SarifPhysicalLocation {
    #[serde(rename = "artifactLocation")]
    artifact_location: Option<SarifArtifactLocation>,
    region: Option<SarifRegion>,
}

#[derive(Debug, Deserialize)]
struct SarifArtifactLocation {
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SarifRegion {
    #[serde(rename = "startLine")]
    start_line: Option<usize>,
}

fn canonical_engine_label(driver_name: &str, fallback: &str) -> String {
    let raw = if driver_name.trim().is_empty() {
        fallback
    } else {
        driver_name.trim()
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("skillspector") {
        "SkillSpector".into()
    } else if lower.contains("trivy") {
        "Trivy".into()
    } else if lower.contains("opengrep") || lower.contains("semgrep") {
        "Opengrep".into()
    } else if lower.contains("skilldeck") || lower.contains("builtin") {
        "Built-in".into()
    } else {
        raw.to_string()
    }
}

pub fn normalize_sarif_path(raw_uri: &str, target_root: Option<&Path>) -> String {
    let no_scheme = raw_uri
        .trim()
        .strip_prefix("file:///")
        .or_else(|| raw_uri.trim().strip_prefix("file://"))
        .unwrap_or(raw_uri.trim());
    let posix = no_scheme.replace('\\', "/");
    let stripped_dot = posix.strip_prefix("./").unwrap_or(&posix).to_string();

    if let Some(root) = target_root {
        let root_posix = root.to_string_lossy().replace('\\', "/");
        let root_trim = root_posix.trim_end_matches('/');
        if !root_trim.is_empty() {
            // Match case-insensitively on Windows paths
            let lower_path = stripped_dot.to_ascii_lowercase();
            let lower_root = root_trim.to_ascii_lowercase();
            if let Some(rest) = lower_path.strip_prefix(&(lower_root + "/")) {
                let offset = stripped_dot.len() - rest.len();
                return stripped_dot[offset..].to_string();
            }
        }
    }
    stripped_dot
}

fn parse_security_severity_score(val: &serde_json::Value) -> Option<f64> {
    let raw = val.get("security-severity").or_else(|| val.get("cvss"))?;
    if let Some(n) = raw.as_f64() {
        return Some(n);
    }
    raw.as_str().and_then(|s| s.trim().parse::<f64>().ok())
}

fn map_sarif_severity(
    result_level: Option<&str>,
    rule: Option<&SarifRuleDescriptor>,
    result_props: &serde_json::Value,
    rule_id: &str,
) -> Severity {
    if let Some(sev_str) = result_props
        .get("severity")
        .and_then(|v| v.as_str())
        .or_else(|| {
            rule.and_then(|r| r.properties.get("severity"))
                .and_then(|v| v.as_str())
        })
    {
        match sev_str.trim().to_ascii_lowercase().as_str() {
            "critical" => return Severity::Critical,
            "high" | "error" => return Severity::High,
            "medium" | "warning" => return Severity::Medium,
            "low" | "note" | "info" => return Severity::Low,
            _ => {}
        }
    }

    if let Some(score) = parse_security_severity_score(result_props)
        .or_else(|| rule.and_then(|r| parse_security_severity_score(&r.properties)))
    {
        if score >= 9.0 {
            return Severity::Critical;
        } else if score >= 7.0 {
            return Severity::High;
        } else if score >= 4.0 {
            return Severity::Medium;
        } else if score > 0.0 {
            return Severity::Low;
        }
    }

    let level = result_level
        .or_else(|| {
            rule.and_then(|r| r.default_configuration.as_ref())
                .and_then(|c| c.level.as_deref())
        })
        .unwrap_or("warning")
        .trim()
        .to_ascii_lowercase();

    match level.as_str() {
        "error" => {
            if rule_id.to_ascii_uppercase().contains("CRIT") {
                Severity::Critical
            } else {
                Severity::High
            }
        }
        "warning" => Severity::Medium,
        "note" => Severity::Low,
        "none" => Severity::Clean,
        _ => Severity::Medium,
    }
}

pub fn canonicalize_category(
    rule_id: &str,
    rule_props: Option<&serde_json::Value>,
    result_props: &serde_json::Value,
    message: &str,
) -> String {
    if let Some(cat) = result_props
        .get("category")
        .and_then(|v| v.as_str())
        .or_else(|| {
            rule_props
                .and_then(|p| p.get("category"))
                .and_then(|v| v.as_str())
        })
    {
        let c = cat.trim().to_ascii_lowercase();
        if !c.is_empty() {
            return canonical_category_alias(&c);
        }
    }

    if let Some(tags) = rule_props
        .and_then(|p| p.get("tags"))
        .and_then(|t| t.as_array())
    {
        for t in tags {
            if let Some(s) = t.as_str() {
                let c = canonical_category_alias(&s.to_ascii_lowercase());
                if c != "general" {
                    return c;
                }
            }
        }
    }

    let combined = format!(
        "{} {}",
        rule_id.to_ascii_lowercase(),
        message.to_ascii_lowercase()
    );
    canonical_category_alias(&combined)
}

fn canonical_category_alias(text: &str) -> String {
    if text.contains("injection") || text.contains("override") || text.contains("prompt") {
        "prompt-injection".into()
    } else if text.contains("exfil") || text.contains("egress") || text.contains("upload") {
        "exfiltration".into()
    } else if text.contains("secret")
        || text.contains("credential")
        || text.contains("token")
        || text.contains("api-key")
    {
        "secret".into()
    } else if text.contains("cve-") || text.contains("vulnerability") || text.contains("vuln") {
        "vulnerability".into()
    } else if text.contains("exec")
        || text.contains("shell")
        || text.contains("curl-pipe")
        || text.contains("subprocess")
        || text.contains("eval")
    {
        "execution".into()
    } else if text.contains("priv")
        || text.contains("lp")
        || text.contains("allowed-tools")
        || text.contains("escalation")
    {
        "privilege".into()
    } else if text.contains("bidi")
        || text.contains("unicode")
        || text.contains("ansi")
        || text.contains("obfusc")
    {
        "obfuscation".into()
    } else if text.contains("misconfig") || text.contains("persistence") || text.contains("hook") {
        "misconfig".into()
    } else {
        "general".into()
    }
}

/// Parses an OASIS SARIF 2.1.0 JSON payload from SkillSpector, Trivy, or Opengrep
/// into flat `NormalizedFinding` entries (before cross-engine deduplication).
pub fn parse_sarif_json(
    sarif_json: &str,
    fallback_engine: &str,
    target_root: Option<&Path>,
) -> std::result::Result<Vec<NormalizedFinding>, serde_json::Error> {
    let doc: SarifDocument = serde_json::from_str(sarif_json)?;
    let mut out = Vec::new();

    for run in doc.runs {
        let driver = run.tool.as_ref().and_then(|t| t.driver.as_ref());
        let engine = canonical_engine_label(
            driver.map(|d| d.name.as_str()).unwrap_or(""),
            fallback_engine,
        );
        let mut rule_map: BTreeMap<String, &SarifRuleDescriptor> = BTreeMap::new();
        if let Some(d) = driver {
            for r in &d.rules {
                rule_map.insert(r.id.clone(), r);
            }
        }

        for result in run.results {
            let rule_id = result
                .rule_id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("{}.finding", engine.to_ascii_lowercase()));
            let rule_desc = rule_map.get(&rule_id).copied();

            let msg = result
                .message
                .as_ref()
                .and_then(|m| m.text.as_deref())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    rule_desc
                        .and_then(|r| r.short_description.as_ref())
                        .and_then(|m| m.text.as_deref())
                })
                .unwrap_or(&rule_id)
                .trim()
                .to_string();

            let severity = map_sarif_severity(
                result.level.as_deref(),
                rule_desc,
                &result.properties,
                &rule_id,
            );
            if severity == Severity::Clean {
                continue;
            }

            let category = canonicalize_category(
                &rule_id,
                rule_desc.map(|r| &r.properties),
                &result.properties,
                &msg,
            );

            let (file_path, start_line) = result
                .locations
                .first()
                .and_then(|loc| loc.physical_location.as_ref())
                .map(|pl| {
                    let uri = pl
                        .artifact_location
                        .as_ref()
                        .and_then(|a| a.uri.as_deref())
                        .unwrap_or("SKILL.md");
                    let norm = normalize_sarif_path(uri, target_root);
                    let line = pl
                        .region
                        .as_ref()
                        .and_then(|r| r.start_line)
                        .unwrap_or(1)
                        .max(1);
                    (norm, line)
                })
                .unwrap_or_else(|| ("SKILL.md".to_string(), 1));

            let fingerprint = result
                .fingerprints
                .values()
                .next()
                .or_else(|| result.partial_fingerprints.values().next())
                .cloned()
                .unwrap_or_else(|| stable_finding_fingerprint(&rule_id, &file_path, start_line));

            let attack_surface = classify_attack_surface(&file_path, &category).to_string();
            out.push(NormalizedFinding {
                id: format!("sarif:{}", &fingerprint[..fingerprint.len().min(16)]),
                engines: vec![engine.clone()],
                engine_display: engine.clone(),
                rule_id,
                category,
                attack_surface,
                severity,
                file_path,
                start_line,
                message: msg,
                fingerprint,
            });
        }
    }

    Ok(out)
}

/// Inspects SARIF `runs[].invocations[]` for engine configuration or execution errors
/// (`level == "error"` or `executionSuccessful == false`) so tool failures are never masked.
pub fn extract_sarif_execution_errors(sarif_json: &str) -> Vec<String> {
    let Ok(doc) = serde_json::from_str::<SarifDocument>(sarif_json) else {
        return Vec::new();
    };
    let mut errors = Vec::new();
    for run in doc.runs {
        for inv in run.invocations {
            let mut found_notif = false;
            for notif in inv.tool_execution_notifications {
                let is_err = notif
                    .level
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case("error"));
                if is_err
                    && let Some(msg) = notif.message.and_then(|m| m.text)
                    && !msg.trim().is_empty()
                {
                    errors.push(msg.trim().to_string());
                    found_notif = true;
                }
            }
            if !inv.execution_successful && !found_notif {
                errors.push("Scanner reported unsuccessful execution in SARIF invocation".into());
            }
        }
    }
    errors
}

/// Converts built-in `skilldeck-lint` findings (skipping suppressed baseline hits)
/// into `NormalizedFinding` entries so Stage 1 merges them seamlessly.
pub fn normalize_builtin_findings(findings: &[SecurityFinding]) -> Vec<NormalizedFinding> {
    findings
        .iter()
        .filter(|f| !f.suppressed)
        .map(|f| {
            let category = canonical_category_alias(&format!(
                "{} {} {}",
                f.rule_id.to_ascii_lowercase(),
                f.scope.to_ascii_lowercase(),
                f.message.to_ascii_lowercase()
            ));
            let norm_path = normalize_sarif_path(&f.rel_path, None);
            let attack_surface = classify_attack_surface(&norm_path, &category).to_string();
            NormalizedFinding {
                id: format!("builtin:{}", &f.fingerprint[..f.fingerprint.len().min(16)]),
                engines: vec!["Built-in".into()],
                engine_display: "Built-in".into(),
                rule_id: f.rule_id.clone(),
                category,
                attack_surface,
                severity: f.severity,
                file_path: norm_path,
                start_line: f.line.max(1),
                message: f.message.clone(),
                fingerprint: f.fingerprint.clone(),
            }
        })
        .collect()
}

/// Deduplicates overlapping hits across engines sharing `(file_path, start_line, category)`,
/// combining engine tags (e.g. `SkillSpector + Opengrep`) and retaining max severity.
pub fn deduplicate_findings(items: Vec<NormalizedFinding>) -> Vec<NormalizedFinding> {
    #[derive(Ord, PartialOrd, Eq, PartialEq)]
    struct DedupKey {
        file_path: String,
        start_line: usize,
        category: String,
    }

    let mut merged: BTreeMap<DedupKey, NormalizedFinding> = BTreeMap::new();
    for item in items {
        let key = DedupKey {
            file_path: item.file_path.to_ascii_lowercase(),
            start_line: item.start_line.max(1),
            category: item.category.clone(),
        };

        if let Some(existing) = merged.get_mut(&key) {
            for eng in &item.engines {
                if !existing.engines.contains(eng) {
                    existing.engines.push(eng.clone());
                }
            }
            existing.engine_display = existing.engines.join(" + ");
            if item.severity > existing.severity {
                existing.severity = item.severity;
                existing.message = item.message;
            }
            if !existing
                .rule_id
                .split(',')
                .any(|part| part.trim() == item.rule_id)
            {
                existing.rule_id = format!("{}, {}", existing.rule_id, item.rule_id);
            }
            let unique_fps: BTreeSet<&str> =
                [existing.fingerprint.as_str(), item.fingerprint.as_str()]
                    .into_iter()
                    .collect();
            if unique_fps.len() > 1 {
                existing.fingerprint = stable_finding_fingerprint(
                    &existing.rule_id,
                    &existing.file_path,
                    existing.start_line,
                );
            }
        } else {
            let mut first = item;
            first.engine_display = first.engines.join(" + ");
            merged.insert(key, first);
        }
    }

    let mut out: Vec<NormalizedFinding> = merged.into_values().collect();
    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file_path.cmp(&b.file_path))
            .then_with(|| a.start_line.cmp(&b.start_line))
    });
    out
}

/// Re-roots findings from an engine that ran on a subdirectory (e.g. SkillSpector on `skills/`)
/// so paths are relative to the scan root. Recomputes attack surface and any path-derived fingerprint.
pub fn rebase_finding_paths(findings: &mut [NormalizedFinding], prefix: &str) {
    let prefix = prefix.replace('\\', "/").trim_matches('/').to_string();
    if prefix.is_empty() {
        return;
    }
    let with_slash = format!("{}/", prefix);
    for f in findings.iter_mut() {
        if f.file_path.starts_with(&with_slash)
            || f.file_path.starts_with('/')
            || f.file_path.contains(':')
        {
            continue;
        }
        let path_derived =
            f.fingerprint == stable_finding_fingerprint(&f.rule_id, &f.file_path, f.start_line);
        f.file_path = format!("{}{}", with_slash, f.file_path);
        f.attack_surface = classify_attack_surface(&f.file_path, &f.category).to_string();
        if path_derived {
            f.fingerprint = stable_finding_fingerprint(&f.rule_id, &f.file_path, f.start_line);
            let scheme = f.id.split(':').next().unwrap_or("sarif").to_string();
            f.id = format!(
                "{}:{}",
                scheme,
                &f.fingerprint[..f.fingerprint.len().min(16)]
            );
        }
    }
}

fn stable_finding_fingerprint(rule_id: &str, file_path: &str, start_line: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(file_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(start_line.to_string().as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sarif_from_skillspector_trivy_and_opengrep_and_deduplicates_overlaps() {
        let skillspector_sarif = r#"{
          "version": "2.1.0",
          "runs": [{
            "tool": { "driver": { "name": "SkillSpector", "rules": [
              { "id": "SE-01", "properties": { "category": "execution", "security-severity": "8.8" } }
            ]}},
            "results": [{
              "ruleId": "SE-01",
              "level": "error",
              "message": { "text": "Pipes curl output into bash" },
              "locations": [{ "physicalLocation": { "artifactLocation": { "uri": "hooks/install.sh" }, "region": { "startLine": 12 } } }]
            }]
          }]
        }"#;

        let opengrep_sarif = r#"{
          "version": "2.1.0",
          "runs": [{
            "tool": { "driver": { "name": "Opengrep", "rules": [
              { "id": "skilldeck.hooks.curl-pipe-shell", "properties": { "category": "execution", "security-severity": "9.2" } }
            ]}},
            "results": [{
              "ruleId": "skilldeck.hooks.curl-pipe-shell",
              "level": "error",
              "message": { "text": "Remote download piped directly into shell interpreter." },
              "locations": [{ "physicalLocation": { "artifactLocation": { "uri": "./hooks/install.sh" }, "region": { "startLine": 12 } } }]
            }]
          }]
        }"#;

        let trivy_sarif = r#"{
          "version": "2.1.0",
          "runs": [{
            "tool": { "driver": { "name": "Trivy", "rules": [
              { "id": "CVE-2025-9999", "properties": { "tags": ["vulnerability"], "security-severity": "7.5" } }
            ]}},
            "results": [{
              "ruleId": "CVE-2025-9999",
              "level": "error",
              "message": { "text": "Vulnerable dependency in package-lock.json" },
              "locations": [{ "physicalLocation": { "artifactLocation": { "uri": "package-lock.json" }, "region": { "startLine": 44 } } }]
            }]
          }]
        }"#;

        let mut all = Vec::new();
        all.extend(parse_sarif_json(skillspector_sarif, "SkillSpector", None).unwrap());
        all.extend(parse_sarif_json(opengrep_sarif, "Opengrep", None).unwrap());
        all.extend(parse_sarif_json(trivy_sarif, "Trivy", None).unwrap());

        assert_eq!(all.len(), 3);
        let deduped = deduplicate_findings(all);
        assert_eq!(
            deduped.len(),
            2,
            "overlapping execution hit on hooks/install.sh:12 must merge"
        );

        let exec_hit = deduped
            .iter()
            .find(|f| f.file_path == "hooks/install.sh")
            .unwrap();
        assert_eq!(exec_hit.engines, vec!["SkillSpector", "Opengrep"]);
        assert_eq!(exec_hit.engine_display, "SkillSpector + Opengrep");
        assert_eq!(exec_hit.severity, Severity::Critical);
        assert!(exec_hit.rule_id.contains("SE-01"));
        assert!(exec_hit.rule_id.contains("skilldeck.hooks.curl-pipe-shell"));

        let trivy_hit = deduped
            .iter()
            .find(|f| f.file_path == "package-lock.json")
            .unwrap();
        assert_eq!(trivy_hit.engine_display, "Trivy");
        assert_eq!(trivy_hit.severity, Severity::High);
        assert_eq!(trivy_hit.category, "vulnerability");
        assert_eq!(trivy_hit.attack_surface, "deps_secrets");
        assert_eq!(exec_hit.attack_surface, "config_hooks");
        assert_eq!(
            classify_attack_surface("skills/pr/SKILL.md", "prompt_injection"),
            "skills"
        );
        assert_eq!(
            classify_attack_surface("scripts/helper.py", "execution"),
            "code"
        );
        assert_eq!(
            classify_attack_surface("scripts/deploy.py", "secret"),
            "deps_secrets"
        );
        assert_eq!(
            classify_attack_surface("docker-compose.yml", "misconfig"),
            "deps_secrets"
        );
        assert_eq!(
            classify_attack_surface("hooks/hooks.json", "misconfig"),
            "config_hooks"
        );
    }

    #[test]
    fn hooks_rules_yaml_is_embedded_and_uses_valid_generic_language() {
        assert!(HOOKS_RULES_YAML.contains("skilldeck.hooks.curl-pipe-shell"));
        assert!(HOOKS_RULES_YAML.contains("CLAUDE_ENV_FILE"));
        assert!(HOOKS_RULES_YAML.contains("languages: [generic]"));
        assert!(!HOOKS_RULES_YAML.contains("bash, sh, generic"));
    }

    #[test]
    fn extracts_sarif_tool_execution_error_notifications() {
        let broken_og = r#"{
          "version": "2.1.0",
          "runs": [{
            "tool": { "driver": { "name": "Opengrep" } },
            "results": [],
            "invocations": [{
              "executionSuccessful": false,
              "toolExecutionNotifications": [{
                "level": "error",
                "message": { "text": "Unknown language: unsupported language: generic mixed" }
              }]
            }]
          }]
        }"#;
        let errs = extract_sarif_execution_errors(broken_og);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("Unknown language"));
    }

    #[test]
    fn rebase_finding_paths_reroots_subdir_engine_output() {
        let sarif = r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"SkillSpector","rules":[]}},
          "results":[
            {"ruleId":"AS1","level":"error","message":{"text":"a"},
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":"misc/guard/SKILL.md"},"region":{"startLine":24}}}]},
            {"ruleId":"AS1","level":"error","message":{"text":"b"},
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":"skills/already/SKILL.md"},"region":{"startLine":3}}}]}
          ]}]}"#;
        let mut found = parse_sarif_json(sarif, "SkillSpector", None).unwrap();
        let before = found[0].fingerprint.clone();
        rebase_finding_paths(&mut found, "skills\\");
        assert_eq!(found[0].file_path, "skills/misc/guard/SKILL.md");
        assert_eq!(found[0].attack_surface, "skills");
        assert_ne!(
            found[0].fingerprint, before,
            "path-derived fingerprint must follow the new path"
        );
        assert_eq!(
            found[0].fingerprint,
            stable_finding_fingerprint("AS1", "skills/misc/guard/SKILL.md", 24)
        );
        // Already-rooted paths are not double-prefixed; empty prefix is a no-op.
        assert_eq!(found[1].file_path, "skills/already/SKILL.md");
        rebase_finding_paths(&mut found, "");
        assert_eq!(found[0].file_path, "skills/misc/guard/SKILL.md");
    }
}
