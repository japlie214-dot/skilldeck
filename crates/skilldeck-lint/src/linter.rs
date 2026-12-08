use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use skilldeck_core::{GlobalConfig, ResolvedTarget, SkillFrontmatter, parse_skill_md};

const CLAUDE_ONLY_KEYS: &[&str] = &[
    "context",
    "hooks",
    "disable-model-invocation",
    "agent",
    "effort",
    "paths",
    "when_to_use",
];

static REL_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]\(([^)]+)\)").expect("valid link regex"));
static CLAUDE_BANG_CMD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\x60[^`\n]+\x60").expect("valid bang cmd regex"));

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintIssue {
    pub rule_id: String,
    pub severity: String, // "info" | "warn" | "error"
    pub target_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerOverlap {
    pub skill_a: String,
    pub skill_b: String,
    pub similarity: f64,
    pub shared_terms: Vec<String>,
    pub shared_targets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetBudgetStatus {
    pub target_id: String,
    pub used_chars: usize,
    pub budget_chars: Option<usize>,
    pub over_budget: bool,
}

/// Lints a single skill directory against its frontmatter, files, and enabled targets (Part 3 §4.3).
pub fn lint_single_skill(
    slug: &str,
    skill_dir: &Path,
    active_target_ids: &[String],
    resolved_targets: &[ResolvedTarget],
    config: &GlobalConfig,
) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let skill_md_path = skill_dir.join("SKILL.md");
    let Ok(raw) = std::fs::read_to_string(&skill_md_path) else {
        issues.push(LintIssue {
            rule_id: "spec.missing_skill_md".into(),
            severity: "error".into(),
            target_id: None,
            message: "SKILL.md is missing or unreadable".into(),
        });
        return issues;
    };

    let parsed = match parse_skill_md(&raw) {
        Ok(p) => p,
        Err(e) => {
            issues.push(LintIssue {
                rule_id: "spec.invalid_frontmatter".into(),
                severity: "error".into(),
                target_id: None,
                message: e.to_string(),
            });
            return issues;
        }
    };

    let fm = &parsed.frontmatter;
    if fm.description.trim().is_empty() {
        issues.push(LintIssue {
            rule_id: "spec.missing_description".into(),
            severity: "error".into(),
            target_id: None,
            message: "description is missing or whitespace-only".into(),
        });
    } else if parsed.description_chars > config.budgets.warn_description_chars {
        issues.push(LintIssue {
            rule_id: "spec.description_too_long".into(),
            severity: "warn".into(),
            target_id: None,
            message: format!(
                "description is {} chars (recommended <= {})",
                parsed.description_chars, config.budgets.warn_description_chars
            ),
        });
    }

    if let Some(compat) = &fm.compatibility
        && compat.chars().count() > 500
    {
        issues.push(LintIssue {
            rule_id: "spec.compatibility_too_long".into(),
            severity: "warn".into(),
            target_id: None,
            message: "compatibility field exceeds 500 chars".into(),
        });
    }

    if parsed.body_tokens_est > config.budgets.warn_body_tokens {
        issues.push(LintIssue {
            rule_id: "spec.body_token_budget".into(),
            severity: "warn".into(),
            target_id: None,
            message: format!(
                "SKILL.md body is ~{} est. tokens (recommended <= {}; consider splitting into references/)",
                parsed.body_tokens_est, config.budgets.warn_body_tokens
            ),
        });
    }

    if fm.name != slug {
        let strict_cursor = active_target_ids.iter().any(|tid| {
            resolved_targets
                .iter()
                .find(|t| t.def.id == *tid)
                .is_some_and(|t| t.def.strict_folder_name)
        });
        issues.push(LintIssue {
            rule_id: "spec.name_folder_mismatch".into(),
            severity: if strict_cursor { "error" } else { "warn" }.into(),
            target_id: if strict_cursor {
                Some("cursor".into())
            } else {
                None
            },
            message: format!(
                "frontmatter name '{}' does not match folder slug '{}'",
                fm.name, slug
            ),
        });
    }

    // Broken relative links in SKILL.md
    for cap in REL_LINK_RE.captures_iter(&parsed.body) {
        let raw_link = cap[1].trim();
        if raw_link.is_empty()
            || raw_link.starts_with('#')
            || raw_link.contains("://")
            || raw_link.starts_with("mailto:")
        {
            continue;
        }
        let clean = raw_link
            .split('#')
            .next()
            .unwrap_or(raw_link)
            .split('?')
            .next()
            .unwrap_or(raw_link);
        if clean.is_empty() {
            continue;
        }
        let candidate = skill_dir.join(clean);
        if !candidate.exists() {
            issues.push(LintIssue {
                rule_id: "spec.broken_relative_link".into(),
                severity: "warn".into(),
                target_id: None,
                message: format!(
                    "relative link '{}' does not exist inside skill directory",
                    raw_link
                ),
            });
        }
    }

    // Cross-harness portability checks
    let non_claude_targets: Vec<&str> = active_target_ids
        .iter()
        .map(String::as_str)
        .filter(|id| *id != "claude")
        .collect();
    if !non_claude_targets.is_empty() {
        let used_claude_keys: Vec<&str> = CLAUDE_ONLY_KEYS
            .iter()
            .copied()
            .filter(|k| fm.extra.contains_key(*k))
            .collect();
        let has_bang_cmd = CLAUDE_BANG_CMD_RE.is_match(&parsed.body);
        if !used_claude_keys.is_empty() || has_bang_cmd {
            let mut details = used_claude_keys
                .iter()
                .map(|k| format!("`{}`", k))
                .collect::<Vec<_>>();
            if has_bang_cmd {
                details.push("!`cmd` shell interpolation".into());
            }
            issues.push(LintIssue {
                rule_id: "portability.claude_only_key".into(),
                severity: "warn".into(),
                target_id: Some(non_claude_targets.join(", ")),
                message: format!(
                    "uses Claude-specific features ({}) while active on non-Claude target(s): {}",
                    details.join(", "),
                    non_claude_targets.join(", ")
                ),
            });
        }
    }

    let non_codex_targets: Vec<&str> = active_target_ids
        .iter()
        .map(String::as_str)
        .filter(|id| *id != "universal_agents")
        .collect();
    if !non_codex_targets.is_empty() && skill_dir.join("agents/openai.yaml").is_file() {
        issues.push(LintIssue {
            rule_id: "portability.codex_only_sidecar".into(),
            severity: "info".into(),
            target_id: Some(non_codex_targets.join(", ")),
            message: "contains agents/openai.yaml sidecar (ignored by non-Codex targets)".into(),
        });
    }

    // Duplicate overlap across targets read simultaneously by a detected harness
    let active_set: BTreeSet<&str> = active_target_ids.iter().map(String::as_str).collect();
    for t in resolved_targets {
        if !t.detected {
            continue;
        }
        let mut readers = Vec::new();
        if active_set.contains(t.def.id.as_str()) {
            readers.push(t.def.id.as_str());
        }
        for also in &t.def.also_reads_targets {
            if active_set.contains(also.as_str()) {
                readers.push(also.as_str());
            }
        }
        if readers.len() >= 2 {
            issues.push(LintIssue {
                rule_id: "target.duplicate_overlap".into(),
                severity: "warn".into(),
                target_id: Some(t.def.id.clone()),
                message: format!(
                    "{} reads multiple enabled targets ({}) for '{}'",
                    t.def.label,
                    readers.join(" + "),
                    slug
                ),
            });
        }
    }

    issues
}

/// Computes per-target catalog index char budgets across active skills.
pub fn compute_target_budgets(
    resolved_targets: &[ResolvedTarget],
    active_by_target: &BTreeMap<String, Vec<(String, usize)>>, // target_id -> [(slug, desc_chars)]
    default_ceiling: usize,
) -> Vec<TargetBudgetStatus> {
    resolved_targets
        .iter()
        .map(|t| {
            let entries = active_by_target.get(&t.def.id);
            let used_chars = entries
                .map(|list| {
                    list.iter()
                        .map(|(slug, desc_chars)| slug.len() + desc_chars + 16)
                        .sum()
                })
                .unwrap_or(0);
            let budget_chars = t.def.index_char_budget.or(Some(default_ceiling));
            let over_budget = budget_chars.is_some_and(|cap| used_chars > cap);
            TargetBudgetStatus {
                target_id: t.def.id.clone(),
                used_chars,
                budget_chars,
                over_budget,
            }
        })
        .collect()
}

/// Pure-CPU TF-IDF cosine similarity + word bigrams trigger-overlap detector (Part 3 §4.2).
pub fn detect_trigger_overlaps(
    skills: &[(String, String, Vec<String>)], // (slug, description, active_target_ids)
    threshold: f64,
) -> Vec<TriggerOverlap> {
    if skills.len() < 2 {
        return Vec::new();
    }

    let docs: Vec<Vec<String>> = skills
        .iter()
        .map(|(slug, desc, _)| tokenize_trigger_text(slug, desc))
        .collect();

    let n = docs.len() as f64;
    let mut df: HashMap<&str, usize> = HashMap::new();
    for doc in &docs {
        let uniq: BTreeSet<&str> = doc.iter().map(String::as_str).collect();
        for term in uniq {
            *df.entry(term).or_insert(0) += 1;
        }
    }

    let vectors: Vec<HashMap<&str, f64>> = docs
        .iter()
        .map(|doc| {
            let mut tf: HashMap<&str, usize> = HashMap::new();
            for t in doc {
                *tf.entry(t.as_str()).or_insert(0) += 1;
            }
            let len = doc.len().max(1) as f64;
            tf.into_iter()
                .map(|(term, count)| {
                    let idf = ((n + 1.0) / (df[term] as f64 + 1.0)).ln() + 1.0;
                    (term, (count as f64 / len) * idf)
                })
                .collect()
        })
        .collect();

    let norms: Vec<f64> = vectors
        .iter()
        .map(|v| v.values().map(|w| w * w).sum::<f64>().sqrt())
        .collect();

    let mut overlaps = Vec::new();
    for i in 0..skills.len() {
        for j in (i + 1)..skills.len() {
            let shared_targets: Vec<String> = skills[i]
                .2
                .iter()
                .filter(|t| skills[j].2.contains(*t))
                .cloned()
                .collect();
            if shared_targets.is_empty() {
                continue;
            }
            let denom = norms[i] * norms[j];
            if denom == 0.0 {
                continue;
            }
            let mut dot = 0.0;
            let mut shared_scored: Vec<(&str, f64)> = Vec::new();
            for (term, wi) in &vectors[i] {
                if let Some(wj) = vectors[j].get(term) {
                    let contrib = wi * wj;
                    dot += contrib;
                    shared_scored.push((term, contrib));
                }
            }
            let sim = dot / denom;
            if sim >= threshold {
                shared_scored
                    .sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                let shared_terms = shared_scored
                    .into_iter()
                    .take(6)
                    .map(|(t, _)| t.to_string())
                    .collect();
                overlaps.push(TriggerOverlap {
                    skill_a: skills[i].0.clone(),
                    skill_b: skills[j].0.clone(),
                    similarity: (sim * 1000.0).round() / 1000.0,
                    shared_terms,
                    shared_targets,
                });
            }
        }
    }

    overlaps.sort_by(|a, b| {
        b.similarity
            .partial_cmp(&a.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    overlaps
}

fn tokenize_trigger_text(slug: &str, desc: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "into", "is", "it",
        "of", "on", "or", "that", "the", "this", "to", "use", "when", "with", "skill", "user",
        "asks", "help", "agent",
    ];
    let combined = format!("{} {}", slug, desc).to_ascii_lowercase();
    let unigrams: Vec<String> = combined
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 2 && !STOP.contains(w))
        .map(str::to_string)
        .collect();

    let mut terms = unigrams.clone();
    for pair in unigrams.windows(2) {
        terms.push(format!("{}_{}", pair[0], pair[1]));
    }
    terms
}

pub fn lint_status_from_issues(issues: &[LintIssue]) -> &'static str {
    if issues.iter().any(|i| i.severity == "error") {
        "error"
    } else if issues.iter().any(|i| i.severity == "warn") {
        "warn"
    } else {
        "clean"
    }
}

pub fn frontmatter_from_json(raw: &str) -> Option<SkillFrontmatter> {
    serde_json::from_str(raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_overlap_detects_competing_descriptions() {
        let skills = vec![
            (
                "react-perf".into(),
                "Optimize React rendering performance, Core Web Vitals, and bundle size".into(),
                vec!["claude".into()],
            ),
            (
                "react-audit".into(),
                "Audit React rendering performance, Core Web Vitals, and bundle size".into(),
                vec!["claude".into()],
            ),
            (
                "rust-sql".into(),
                "Write SQLite migrations in Rust with rusqlite".into(),
                vec!["claude".into()],
            ),
        ];
        let overlaps = detect_trigger_overlaps(&skills, 0.45);
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].skill_a, "react-perf");
        assert_eq!(overlaps[0].skill_b, "react-audit");
        assert!(overlaps[0].similarity >= 0.45);
    }
}
