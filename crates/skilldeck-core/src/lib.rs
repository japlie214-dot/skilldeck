pub mod adapters;
pub mod config;
pub mod db;
pub mod error;
pub mod frontmatter;
pub mod lockfile;
pub mod paths;
pub mod slug;

pub use adapters::{AdaptersRegistry, ResolvedTarget, TargetDef};
pub use config::GlobalConfig;
pub use db::{
    ActivityRecord, ProfileRecord, ProjectRecord, ProjectionRecord, QuarantineItemRecord,
    ScanBaselineRecord, SkillGroupRecord, SkillRecord, VaultDb, new_uuid_v7, now_rfc3339,
};
pub use error::{ExitCode, Result, SkillError};
pub use frontmatter::{
    AllowedTools, ParsedSkillMd, SkillFrontmatter, estimate_tokens, parse_skill_md,
    serialize_skill_md, split_respecting_parens,
};
pub use lockfile::{LockEntry, SkillLockfile};
pub use paths::{
    VaultLayout, expand_tilde, normalize_path_key, normalize_path_str, to_extended_length_path,
    user_home_dir, validate_single_segment_id, validate_skill_rel_path,
};
pub use slug::{SkillSlug, SlugWarning};
