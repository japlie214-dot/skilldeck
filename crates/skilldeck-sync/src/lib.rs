pub mod adopt;
pub mod codex;
pub mod diff;
pub mod drift;
pub mod fs_ops;
pub mod git_exclude;
pub mod hash;
pub mod ingest;
pub mod plugins;

pub use adopt::{
    AdoptApplyResult, AdoptConflictGroup, AdoptReadyGroup, AdoptScanResult, AdoptSelection,
    DiscoveredInstance, apply_adopt, scan_adoptable,
};
pub use codex::{apply_codex_config_toggle, upsert_codex_skill_toggle};
pub use diff::{DiffLine, DirectoryDiff, FileDiff, diff_skill_dirs};
pub use drift::{
    ReconcileSummary, ResolveAction, SyncBlockedItem, SyncSummary, compute_drift_state,
    reconcile_all, refresh_project_git_exclude, resolve_drift, resolve_target_skill_dir,
    sync_all, sync_single_projection,
};
pub use fs_ops::{
    backup_directory, copy_skill_dir, materialize_copy, materialize_symlink,
    remove_materialized_path, retry_fs_op, sweep_stale_staging_dirs,
};
pub use git_exclude::{resolve_git_common_dir, sync_managed_git_exclude};
pub use hash::{
    ROOT_SKILL_ALLOWLIST_DIRS, ROOT_SKILL_ALLOWLIST_FILES, collect_regular_files_sorted,
    compute_skill_hash, is_root_allowlisted,
};
pub use ingest::{
    BaselineAcceptance, DiscoveredSkillCandidate, IngestOutcome, IngestRequest, ParsedSource,
    QuarantineDetail, approve_quarantine_item, check_updates_into_quarantine, extract_archive_safe,
    get_quarantine_detail, ingest_into_quarantine, parse_source_spec, reject_quarantine_item,
};
pub use plugins::{
    PluginDiscoveryResult, PluginRoots, PluginSkillEntry, scan_plugin_skills,
    scan_plugin_skills_with_roots,
};
