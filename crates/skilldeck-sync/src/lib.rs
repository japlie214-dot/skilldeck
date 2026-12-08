pub mod codex_plugins;
pub mod diff;
pub mod fs_ops;
pub mod hash;
pub mod ingest;
pub mod inventory;
pub mod llm_review;
pub mod marketplace;
pub mod marketplace_updates;
pub mod mcp;
pub mod mcp_install;
pub mod mcp_updates;
pub mod pipeline;
pub mod plugins;
pub mod tools;

pub use diff::{DiffLine, DirectoryDiff, FileDiff, diff_skill_dirs};
pub use fs_ops::{
    backup_directory, copy_skill_dir, materialize_copy, materialize_symlink,
    remove_materialized_path, retry_fs_op, sweep_stale_staging_dirs,
};
pub use hash::{
    ROOT_SKILL_ALLOWLIST_DIRS, ROOT_SKILL_ALLOWLIST_FILES, collect_regular_files_sorted,
    compute_skill_hash, is_root_allowlisted,
};
pub use ingest::{
    DiscoveredSkillCandidate, IngestOutcome, IngestRequest, ParsedSource, QuarantineDetail,
    RepoInventory, classify_repo, extract_archive_safe, get_quarantine_detail,
    ingest_into_quarantine, ingest_markdown_into_quarantine, parse_source_spec,
    purge_expired_quarantine, reject_quarantine_item,
};
pub use inventory::{
    IndependentDiscoveryResult, IndependentSkillEntry, file_modified_iso, scan_independent_skills,
};
pub use llm_review::{
    ApiProviderOption, CliHarnessStatus, FieldNewRisk, FindingAnnotation, LlmVerdictReport,
    SanitizedCliSpec, build_bounded_review_prompt, build_cli_invocation_spec,
    build_roaming_cli_invocation_spec, detect_api_providers, detect_cli_harnesses,
    isolation_badge_for_harness, parse_llm_verdict_json, run_stage2_llm_review,
};
pub use marketplace::{
    CliExecutionResult, CompatibleHarnessOption, HarnessCapability, MarketplaceOpResponse,
    MarketplacesOverview, NativeCliCommandSpec, OrchestratorMode, build_install_commands,
    build_marketplace_add_command, build_uninstall_command, build_update_commands,
    detect_compatible_harnesses, enforce_quarantine_verdict_gate, ensure_native_cli_supported,
    execute_cli_spec, execute_cli_spec_env, list_harness_capabilities, marketplace_add_support,
    resolve_default_marketplace_plugin, resolve_marketplace_cli, run_cli_specs, run_cli_specs_all,
    sync_marketplaces_from_disk,
};
pub use mcp_install::{McpProposal, build_mcp_add_command, mcp_add_support, mcp_proposal};
pub use mcp_updates::{
    InstallerRoots, McpUpdateCheck, McpUpdateStatus, McpUpdatesResult, build_mcp_upgrade_command,
    check_mcp_updates, fetch_latest_version, probe_entry_point,
};
pub use marketplace_updates::{
    MarketplaceUpdateStatus, MarketplaceUpdatesResult, PluginUpdateStatus, UpdateCheck,
    check_marketplace_updates, ls_remote_head,
};
pub use mcp::{
    McpDiscoveryResult, McpRoots, McpServerEntry, redact_args, redact_url, scan_mcp_servers,
    scan_mcp_servers_with_roots,
};
pub use pipeline::{
    EngineRunStatus, Stage1ScanOutcome, TargetShape, detect_target_shape, run_stage1_scan,
    score_findings,
};
pub use plugins::{
    PluginBundleEntry, PluginComponentCounts, PluginDiscoveryResult, PluginRoots, PluginSkillEntry,
    scan_plugin_skills, scan_plugin_skills_with_roots,
};
pub use tools::{
    TOOL_IDS, ToolRuntimeInfo, ToolsOverview, build_tools_overview, check_tool_versions,
    compute_sha256_hex, is_check_timestamp_stale, is_wdac_policy_block, opengrep_binary_path,
    opengrep_hooks_rules_path, opengrep_rules_dir, parse_checksum_for_asset,
    skillspector_binary_path, trivy_binary_path, update_tools, uv_binary_path, verify_sha256_bytes,
};
