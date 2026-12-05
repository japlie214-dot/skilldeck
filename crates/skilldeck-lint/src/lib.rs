pub mod linter;
pub mod rules;
pub mod sanitize;
pub mod scanner;

pub use linter::{
    LintIssue, TargetBudgetStatus, TriggerOverlap, compute_target_budgets,
    detect_trigger_overlaps, frontmatter_from_json, lint_single_skill, lint_status_from_issues,
};
pub use rules::{CompiledRule, RuleEngine, RuleScope, Severity, classify_rel_path};
pub use sanitize::sanitize_terminal_text;
pub use scanner::{
    ScanReport, SecurityFinding, classify_allowed_tools, compute_finding_fingerprint,
    scan_skill_dir,
};
