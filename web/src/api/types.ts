export type RiskGrade = 'clean' | 'low' | 'medium' | 'high' | 'critical';
export type LintStatus = 'clean' | 'warn' | 'error';
export type SecurityVerdict = 'APPROVE' | 'CAUTION' | 'REJECT';

export interface HealthResponse {
  version: string;
  home: string;
  db_status: string;
  quarantine_count: number;
  legacy_vault_present: boolean;
  bound_port: number;
}

export interface TargetDef {
  id: string;
  label: string;
  harnesses: string[];
  global_dir: string;
  project_dir: string;
  ignored_subdirs: string[];
  also_reads_targets: string[];
  supports_hot_reload: boolean;
  strict_folder_name: boolean;
  index_char_budget: number | null;
  secondary: boolean;
}

export interface TargetBudgetStatus {
  target_id: string;
  used_chars: number;
  budget_chars: number | null;
  over_budget: boolean;
}

export interface TargetInfo {
  def: TargetDef;
  resolved_global_dir: string;
  resolved_global_norm: string;
  resolved_codex_config_path: string | null;
  detected: boolean;
  detection_source: string;
  budget: TargetBudgetStatus;
}

export interface SkillFrontmatter {
  name: string;
  description: string;
  license?: string | null;
  compatibility?: string | null;
  'allowed-tools'?: string[] | string | null;
  metadata?: Record<string, string>;
  [extraKey: string]: unknown;
}

export interface SecurityFinding {
  rule_id: string;
  scope: string;
  severity: RiskGrade;
  rel_path: string;
  line: number;
  snippet: string;
  message: string;
  fingerprint: string;
  suppressed: boolean;
  suppression_reason: string | null;
}

export interface ScanReport {
  risk_grade: RiskGrade;
  findings: SecurityFinding[];
  unsuppressed_count: number;
  suppressed_count: number;
  tool_blast_radius: RiskGrade;
  tool_tokens: string[];
}

export interface LintIssue {
  rule_id: string;
  severity: 'info' | 'warn' | 'error';
  target_id: string | null;
  message: string;
}

export interface ScanBaselineRecord {
  id: string;
  skill_slug: string;
  rule_id: string;
  fingerprint: string;
  reason: string;
  accepted_at: string;
}

export interface TriggerOverlap {
  skill_a: string;
  skill_b: string;
  similarity: number;
  shared_terms: string[];
  shared_targets: string[];
}

export interface SkillFileEntry {
  rel_path: string;
  size_bytes: number;
}

export interface DiffLine {
  kind: 'equal' | 'delete' | 'insert';
  old_line: number | null;
  new_line: number | null;
  content: string;
}

export interface FileDiff {
  rel_path: string;
  status: 'added' | 'removed' | 'modified' | 'unchanged';
  binary: boolean;
  unified: string;
  lines: DiffLine[];
}

export interface DirectoryDiff {
  left_label: string;
  right_label: string;
  files: FileDiff[];
  has_changes: boolean;
}

export interface QuarantineItemRecord {
  id: string;
  proposed_slug: string;
  source_type: string;
  source_locator: string;
  source_url: string | null;
  source_ref: string | null;
  source_commit: string | null;
  source_skill_path: string | null;
  staged_hash: string;
  scan_report_json: string;
  risk_grade: RiskGrade;
  replaces_slug: string | null;
  created_at: string;
  input_kind?: string | null;
  expires_at?: string | null;
  latest_scan_run_id?: string | null;
  size_bytes?: number | null;
}

export interface QuarantineDetail {
  item: QuarantineItemRecord;
  scan_report: ScanReport;
  lint_issues: LintIssue[];
  files: string[];
  update_diff: DirectoryDiff | null;
  token_delta: number | null;
  new_findings: SecurityFinding[];
  repo_inventory?: RepoInventory | null;
}

export interface RepoInventory {
  detected_kind: 'plugin' | 'multi_skill_repo' | 'single_skill' | 'mcp_or_code_repo' | 'markdown_file' | string;
  manifests_found: string[];
  skills_found: string[];
  compatible_harnesses: string[];
  manual_setup_hints: string[];
  marketplace_name?: string | null;
  marketplace_plugins?: string[];
  hook_files?: string[];
  mcp_files?: string[];
  script_files?: string[];
  lockfiles?: string[];
}

export interface DiscoveredSkillCandidate {
  rel_skill_dir: string;
  skill_md_path: string;
  proposed_slug: string;
  description: string;
}

export type IngestOutcome =
  | { kind: 'staged'; items: QuarantineDetail[] }
  | { kind: 'needs_selection'; staging_id: string; candidates: DiscoveredSkillCandidate[] };

export interface ProjectSummary {
  id: string;
  name: string;
  display_path: string;
  norm_path: string;
  git_common_dir: string | null;
  created_at: string;
  is_worktree: boolean;
}

export interface IndependentSkillEntry {
  target_id: string;
  target_label: string;
  harnesses: string[];
  scope: string;
  project_id: string | null;
  folder_name: string;
  slug: string;
  display_name: string;
  description: string;
  description_chars: number;
  body_tokens_est: number;
  creator: string;
  declared_version: string | null;
  modified_at: string | null;
  path: string;
  content_hash: string;
  risk_grade: RiskGrade;
  findings_count: number;
  findings: SecurityFinding[];
  warnings: Array<{ code: string; message: string }>;
}

export interface IndependentDiscoveryResult {
  skills: IndependentSkillEntry[];
  skipped_invalid: string[];
}

export interface PluginComponentCounts {
  skills: number;
  hooks: number;
  mcp_servers: number;
  agents: number;
  scripts: number;
}

export interface PluginBundleEntry {
  key: string;
  runtime: string;
  plugin_id: string;
  plugin_name: string;
  version: string | null;
  creator: string;
  marketplace: string | null;
  repository: string | null;
  license: string | null;
  compatibility: string | null;
  enabled: boolean;
  root_path: string;
  content_hash: string;
  component_counts: PluginComponentCounts;
  assets: string[];
  modified_at: string | null;
}

export interface PluginSkillEntry {
  runtime: 'claude-desktop' | 'claude-code' | 'antigravity' | 'codex' | 'cursor' | string;
  plugin_id: string;
  plugin_name: string;
  plugin_version: string | null;
  creator: string;
  marketplace?: string | null;
  repository?: string | null;
  license?: string | null;
  compatibility?: string | null;
  enabled: boolean;
  skill_slug: string;
  display_name: string;
  description: string;
  description_chars: number;
  body_tokens_est: number;
  declared_version?: string | null;
  modified_at?: string | null;
  plugin_root?: string;
  skill_dir: string;
  skill_md_path: string;
  content_hash: string;
  risk_grade: RiskGrade;
  findings_count: number;
  findings: SecurityFinding[];
}

export interface PluginDiscoveryResult {
  skills: PluginSkillEntry[];
  bundles: PluginBundleEntry[];
  plugin_count: number;
  enabled_skill_count: number;
  total_description_chars: number;
  scanned_sources: string[];
  warnings: string[];
}

export interface SkillGroupRecord {
  item_key: string;
  group_name: string;
  color_key: string | null;
  updated_at: string;
}

export interface PathInspectResponse {
  path: string;
  slug_hint: string;
  frontmatter: SkillFrontmatter;
  body_markdown: string;
  description_chars: number;
  body_tokens_est: number;
  creator: string;
  declared_version: string | null;
  files: SkillFileEntry[];
  scan_report: ScanReport;
  lint_issues: LintIssue[];
}

export interface ScanRunRecord {
  id: string;
  target_kind: string;
  target_ref: string;
  content_hash: string;
  engines_used_json: string;
  llm_mode: string;
  llm_provider: string | null;
  llm_model: string | null;
  llm_effort: string | null;
  verdict: SecurityVerdict;
  risk_score: number;
  summary: string;
  llm_details_json: string;
  created_at: string;
}

export interface ToolVersionRecord {
  tool_id: string;
  installed_version: string | null;
  latest_version: string | null;
  binary_path: string | null;
  last_checked_at: string | null;
  status: string;
}

export interface ToolRuntimeInfo extends ToolVersionRecord {
  display_name: string;
  role: string;
  rules_present: boolean;
  policy_note: string | null;
}

export interface ToolsOverview {
  tools: ToolRuntimeInfo[];
  tools_dir: string;
  check_stale: boolean;
  docker_available: boolean;
}

export interface LlmConfig {
  mode: 'off' | 'cli' | 'api' | string;
  cli_harness: 'cc' | 'agy' | 'codex' | string;
  api_provider: string;
  model: string | null;
  reasoning_effort: 'low' | 'medium' | 'high' | string;
}

export interface CliHarnessStatus {
  id: string;
  label: string;
  installed: boolean;
  binary_path: string | null;
  isolation_level: 'full' | 'prompt_only' | 'partial' | string;
  isolation_badge: string;
  isolation_note: string;
  recommended_models: string[];
}

export interface ApiProviderOption {
  id: string;
  label: string;
  env_hint: string;
  key_present: boolean;
  recommended_models: string[];
}

export interface LlmSettingsResponse {
  config: LlmConfig;
  cli_harnesses: CliHarnessStatus[];
  api_providers: ApiProviderOption[];
}

export interface ScanFindingRecord {
  id: string;
  scan_run_id: string;
  engine: string;
  rule_id: string;
  category: string;
  severity: RiskGrade;
  file_path: string;
  start_line: number;
  message: string;
  fingerprint: string;
}

export interface ScanRunWithFindings extends ScanRunRecord {
  findings: ScanFindingRecord[];
}

export interface SecurityOverviewResponse {
  tools: ToolsOverview;
  llm: LlmConfig;
  cli_harnesses: CliHarnessStatus[];
  api_providers: ApiProviderOption[];
  scan_runs: ScanRunWithFindings[];
}

export interface NormalizedFinding {
  id: string;
  engines: string[];
  engine_display: string;
  rule_id: string;
  category: string;
  severity: RiskGrade;
  file_path: string;
  start_line: number;
  message: string;
  fingerprint: string;
  attack_surface?: AttackSurface;
}

export type AttackSurface = 'config_hooks' | 'skills' | 'code' | 'deps_secrets' | string;

export interface FindingAnnotation {
  fingerprint: string;
  disposition: 'confirmed' | 'likely_false_positive' | 'needs_human_review' | string;
  evidence: string;
}

export interface FieldNewRisk {
  severity: string;
  file_path: string;
  line: number;
  title: string;
  evidence: string;
}

export interface EngineRunStatus {
  engine: string;
  status: string;
  findings_count: number;
  note: string | null;
}

export interface LlmVerdictReport {
  mode: string;
  provider_or_harness: string;
  model: string | null;
  effort: string;
  verdict: SecurityVerdict;
  summary: string;
  confirmed_risks: string[];
  likely_false_positives: string[];
  missed_risks: string[];
  isolation_badge: string;
  cli_sanitized: boolean;
  warnings: string[];
  finding_annotations?: FindingAnnotation[];
  new_risks?: FieldNewRisk[];
}

export interface FullSecurityScanResponse {
  run: ScanRunRecord;
  target_shape: 'markdown_only' | 'independent_with_code' | 'full_plugin_or_repo' | string;
  engine_statuses: EngineRunStatus[];
  findings: NormalizedFinding[];
  warnings: string[];
  llm_report: LlmVerdictReport | null;
  llm_error: string | null;
}

export interface MarketplaceRecord {
  id: string;
  harness_id: string;
  name: string;
  source_url: string;
  auto_update: boolean;
  last_synced_at: string;
}

export interface HarnessCapability {
  harness_id: string;
  label: string;
  mode: 'full_native_cli' | 'observe_only';
  cli_installed: boolean;
  binary_path: string | null;
  note: string;
}

export interface MarketplacesOverview {
  marketplaces: MarketplaceRecord[];
  harnesses: HarnessCapability[];
}

export interface CompatibleHarnessOption {
  harness_id: string;
  label: string;
  cli_installed: boolean;
  compatible: boolean;
  reason: string;
  preview_command: string;
}

export interface QuarantineCompatibleResponse {
  quarantine_id: string;
  verdict: SecurityVerdict;
  source_hint: string;
  compatible_harnesses: CompatibleHarnessOption[];
  default_plugin?: string | null;
  /** What the scanned source is: any of marketplace, plugin, mcp_server, skills. */
  kinds: Array<'marketplace' | 'plugin' | 'mcp_server' | 'skills'>;
  marketplace_name: string | null;
  marketplace_plugins: string[];
  skills: string[];
  mcp: McpProposal | null;
  agents_with_cli: string[];
}

/** What Skilldeck would register for a scanned MCP server (from its server.json). */
export interface McpProposal {
  name: string;
  transport: string;
  command: string | null;
  args: string[];
  remote_url: string | null;
  /** Names only; values are never read. */
  required_env: string[];
  blocked: string | null;
}

export interface CliExecutionResult {
  harness_id: string;
  action: string;
  command_line: string;
  exit_code: number;
  success: boolean;
  stdout: string;
  stderr: string;
  duration_ms: number;
}

export interface MarketplaceOpResponse {
  results: CliExecutionResult[];
  overview: MarketplacesOverview;
}

export interface WorkbenchSnapshot {
  scope: 'global' | 'project';
  project_id: string | null;
  cached_at: string | null;
  from_cache: boolean;
  refreshing: boolean;
  refresh_error: string | null;
  health: HealthResponse;
  targets: TargetInfo[];
  independent: IndependentDiscoveryResult;
  plugins: PluginDiscoveryResult;
  quarantine: QuarantineItemRecord[];
  projects: ProjectSummary[];
  groups: SkillGroupRecord[];
  trigger_overlaps: TriggerOverlap[];
  scan_runs: ScanRunRecord[];
  tool_versions: ToolVersionRecord[];
  llm_config: LlmConfig;
}

export interface WorkbenchRefreshResponse {
  refreshing: boolean;
  started: boolean;
  cached_at: string | null;
}

export interface McpServerEntry {
  runtime: 'claude-desktop' | 'claude-code' | 'codex' | 'antigravity-cli' | string;
  runtime_label: string;
  scope: 'user' | 'project' | 'extension' | string;
  project_path: string | null;
  name: string;
  transport: string;
  command: string | null;
  args: string[];
  url: string | null;
  env_keys: string[];
  header_keys: string[];
  enabled: boolean;
  command_found: boolean | null;
  version: string | null;
  source_file: string;
  /** Attached client-side from the MCP update check. */
  status?: McpUpdateStatus;
}

/** Version, health and update status of one MCP registration (GET /api/v1/mcp-servers/updates). */
export interface McpUpdateStatus {
  runtime: string;
  name: string;
  scope: string;
  installer: 'pip' | 'uv_tool' | 'npm_global' | 'uvx' | 'npx' | 'script' | 'remote' | 'orphan' | 'unknown' | string;
  package: string | null;
  installed_version: string | null;
  latest_version: string | null;
  update_available: boolean | null;
  health: 'starts' | 'fails' | 'not_checked' | string;
  health_detail: string | null;
  upgrade_command: string | null;
  note: string | null;
}

export interface McpUpdatesResult {
  servers: McpUpdateStatus[];
  checked_at: string | null;
  checked_now: boolean;
  warnings: string[];
}

export interface McpDiscoveryResult {
  servers: McpServerEntry[];
  scanned_sources: string[];
  warnings: string[];
}

export interface PluginUpdateStatus {
  plugin_id: string;
  scope: string;
  installed_version: string | null;
  latest_version: string | null;
  update_available: boolean | null;
  note: string | null;
}

export interface MarketplaceUpdateStatus {
  harness_id: string;
  name: string;
  source_url: string;
  source_kind: string;
  catalog_behind: boolean | null;
  note: string | null;
  plugins: PluginUpdateStatus[];
  update_available: boolean;
}

export interface MarketplaceUpdatesResult {
  marketplaces: MarketplaceUpdateStatus[];
  remote_checked_at: string | null;
  remote_checked_now: boolean;
  warnings: string[];
}
