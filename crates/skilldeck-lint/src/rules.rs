use regex::{Regex, RegexSet};
use serde::{Deserialize, Serialize};
use std::path::Path;

use skilldeck_core::{Result, SkillError};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    #[default]
    Clean,
    Low,
    Medium,
    High,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "critical" => Self::Critical,
            "high" => Self::High,
            "medium" => Self::Medium,
            "low" => Self::Low,
            _ => Self::Clean,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleScope {
    AnyBytes,
    Frontmatter,
    Prose,
    Script,
}

#[derive(Debug, Clone, Deserialize)]
struct RulePackFile {
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawRule {
    id: String,
    scope: RuleScope,
    severity: Severity,
    pattern: String,
    message: String,
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub id: String,
    pub scope: RuleScope,
    pub severity: Severity,
    pub message: String,
    pub regex: Regex,
}

pub struct ScopeBucket {
    pub set: RegexSet,
    pub rules: Vec<CompiledRule>,
}

pub struct RuleEngine {
    pub any_bytes: ScopeBucket,
    pub frontmatter: ScopeBucket,
    pub prose: ScopeBucket,
    pub script: ScopeBucket,
}

impl RuleEngine {
    pub fn load_with_user_dir(rules_dir: Option<&Path>) -> Result<Self> {
        let mut raw_rules: Vec<RawRule> =
            toml::from_str::<RulePackFile>(include_str!("builtin_rules.toml"))
                .map_err(|e| SkillError::Config(format!("invalid builtin_rules.toml: {}", e)))?
                .rules;

        if let Some(dir) = rules_dir
            && dir.is_dir()
        {
            let mut files: Vec<_> = std::fs::read_dir(dir)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
                .collect();
            files.sort();
            for path in files {
                let raw = std::fs::read_to_string(&path)?;
                let pack: RulePackFile = toml::from_str(&raw).map_err(|e| {
                    SkillError::Config(format!("invalid rule pack '{}': {}", path.display(), e))
                })?;
                for rule in pack.rules {
                    if let Some(existing) = raw_rules.iter_mut().find(|r| r.id == rule.id) {
                        *existing = rule;
                    } else {
                        raw_rules.push(rule);
                    }
                }
            }
        }

        let mut any_rules = Vec::new();
        let mut fm_rules = Vec::new();
        let mut prose_rules = Vec::new();
        let mut script_rules = Vec::new();

        for r in raw_rules {
            let regex = Regex::new(&r.pattern).map_err(|e| {
                SkillError::Config(format!("invalid regex in rule '{}': {}", r.id, e))
            })?;
            let compiled = CompiledRule {
                id: r.id,
                scope: r.scope,
                severity: r.severity,
                message: r.message,
                regex,
            };
            match compiled.scope {
                RuleScope::AnyBytes => any_rules.push(compiled),
                RuleScope::Frontmatter => fm_rules.push(compiled),
                RuleScope::Prose => prose_rules.push(compiled),
                RuleScope::Script => script_rules.push(compiled),
            }
        }

        Ok(Self {
            any_bytes: build_bucket(any_rules)?,
            frontmatter: build_bucket(fm_rules)?,
            prose: build_bucket(prose_rules)?,
            script: build_bucket(script_rules)?,
        })
    }

    pub fn bucket_for(&self, scope: RuleScope) -> &ScopeBucket {
        match scope {
            RuleScope::AnyBytes => &self.any_bytes,
            RuleScope::Frontmatter => &self.frontmatter,
            RuleScope::Prose => &self.prose,
            RuleScope::Script => &self.script,
        }
    }
}

fn build_bucket(rules: Vec<CompiledRule>) -> Result<ScopeBucket> {
    let patterns: Vec<&str> = rules.iter().map(|r| r.regex.as_str()).collect();
    let set = RegexSet::new(patterns)
        .map_err(|e| SkillError::Config(format!("failed to build RegexSet: {}", e)))?;
    Ok(ScopeBucket { set, rules })
}

/// Classifies a relative POSIX path into a file class (`script` vs `prose`).
pub fn classify_rel_path(rel_posix: &str) -> RuleScope {
    let lower = rel_posix.to_ascii_lowercase();
    if lower.starts_with("scripts/")
        || lower.ends_with(".sh")
        || lower.ends_with(".bash")
        || lower.ends_with(".zsh")
        || lower.ends_with(".ps1")
        || lower.ends_with(".psm1")
        || lower.ends_with(".py")
        || lower.ends_with(".js")
        || lower.ends_with(".mjs")
        || lower.ends_with(".cjs")
        || lower.ends_with(".ts")
        || lower.ends_with(".bat")
        || lower.ends_with(".cmd")
    {
        RuleScope::Script
    } else {
        RuleScope::Prose
    }
}
