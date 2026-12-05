export type DriftState =
  | 'synced'
  | 'pending'
  | 'vault_ahead'
  | 'target_modified'
  | 'conflict'
  | 'missing';

export type RiskGrade = 'clean' | 'low' | 'medium' | 'high' | 'critical';
export type LintStatus = 'clean' | 'warn' | 'error';

export interface HealthResponse {
  version: string;
  home: string;
  db_status: string;
  quarantine_count: number;
  skills_count: number;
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

export interface SkillRecord {
  slug: string;
  display_name: string;
  description: string;
  description_chars: number;
  body_tokens_est: number;
  frontmatter_json: string;
  has_scripts: boolean;
  has_openai_yaml: boolean;
  source_type: string;
  source_locator: string | null;
  source_url: string | null;
  source_ref: string | null;
  source_commit: string | null;
  source_skill_path: string | null;
  vault_hash: string;
  lint_status: LintStatus;
  risk_grade: RiskGrade;
  created_at: string;
  updated_at: string;
}

export interface ProjectionRecord {
  id: string;
  skill_slug: string;
  target_id: string;
  scope: 'global' | 'project';
  project_id: string | null;
  enabled: boolean;
  sync_mode: 'copy' | 'symlink' | 'codex_config';
  git_exclude: boolean;
  last_synced_hash: string | null;
  live_hash: string | null;
  drift_state: DriftState;
  last_synced_at: string | null;
}

export interface MatrixSkillRow {
  skill: SkillRecord;
  creator: string;
  projections: Record<string, ProjectionRecord>;
  overlap_warnings: string[];
}

export interface TriggerOverlap {
  skill_a: string;
  skill_b: string;
  similarity: number;
  shared_terms: string[];
  shared_targets: string[];
}

export interface MatrixResponse {
  scope: 'global' | 'project';
  project_id: string | null;
  targets: TargetInfo[];
  rows: MatrixSkillRow[];
  pending_count: number;
  conflict_count: number;
  trigger_overlaps: TriggerOverlap[];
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

export interface ProjectionWithPath extends ProjectionRecord {
  resolved_path: string;
  target_label: string;
}

export interface SkillFileEntry {
  rel_path: string;
  size_bytes: number;
}

export interface SkillDetailResponse {
  skill: SkillRecord;
  frontmatter: SkillFrontmatter;
  body_markdown: string;
  files: SkillFileEntry[];
  projections: ProjectionWithPath[];
  scan_report: ScanReport;
  lint_issues: LintIssue[];
  baselines: ScanBaselineRecord[];
  trigger_overlaps: TriggerOverlap[];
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
}

export interface QuarantineDetail {
  item: QuarantineItemRecord;
  scan_report: ScanReport;
  lint_issues: LintIssue[];
  files: string[];
  update_diff: DirectoryDiff | null;
  token_delta: number | null;
  new_findings: SecurityFinding[];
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

export interface SyncBlockedItem {
  projection_id: string;
  skill_slug: string;
  target_id: string;
  scope: string;
  drift_state: string;
  reason: string;
}

export interface SyncSummary {
  dry_run: boolean;
  pushed: number;
  removed: number;
  unchanged: number;
  blocked_conflicts: SyncBlockedItem[];
  warnings: string[];
}

export interface ReconcileSummary {
  checked: number;
  synced: number;
  pending: number;
  vault_ahead: number;
  target_modified: number;
  conflict: number;
  missing: number;
}

export interface ProjectSummary {
  id: string;
  name: string;
  display_path: string;
  norm_path: string;
  git_common_dir: string | null;
  active_profile_id: string | null;
  created_at: string;
  committed_count: number;
  git_excluded_count: number;
  is_worktree: boolean;
}

export interface ProfileRecord {
  id: string;
  name: string;
  description: string;
  created_at: string;
  updated_at: string;
  skill_slugs: string[];
}

export interface ApplyProfilePreview {
  dry_run: boolean;
  profile_name: string;
  to_enable: string[];
  to_disable: string[];
}

export interface DiscoveredInstance {
  target_id: string;
  target_label: string;
  scope: string;
  project_id: string | null;
  folder_name: string;
  path: string;
  hash: string;
  display_name: string;
  description: string;
  description_chars: number;
  body_tokens_est: number;
  creator: string;
  risk_grade: RiskGrade;
  findings: SecurityFinding[];
  warnings: Array<{ code: string; message: string }>;
}

export interface AdoptReadyGroup {
  slug: string;
  canonical_hash: string;
  instances: DiscoveredInstance[];
  already_in_vault: boolean;
  overlap_warnings: string[];
}

export interface AdoptConflictGroup {
  slug: string;
  instances: DiscoveredInstance[];
  diffs: DirectoryDiff[];
  overlap_warnings: string[];
}

export interface AdoptScanResult {
  ready: AdoptReadyGroup[];
  conflicts: AdoptConflictGroup[];
  skipped_invalid: string[];
}

export interface ActivityRecord {
  id: number;
  action: string;
  skill_slug: string | null;
  target_id: string | null;
  summary: string;
  created_at: string;
}

export interface PluginSkillEntry {
  runtime: 'claude-desktop' | 'claude-code' | 'antigravity' | string;
  plugin_id: string;
  plugin_name: string;
  plugin_version: string | null;
  creator: string;
  enabled: boolean;
  skill_slug: string;
  display_name: string;
  description: string;
  description_chars: number;
  body_tokens_est: number;
  skill_dir: string;
  skill_md_path: string;
  content_hash: string;
  risk_grade: RiskGrade;
  findings_count: number;
  findings: SecurityFinding[];
  already_in_vault: boolean;
  vault_matches_hash: boolean;
}

export interface PluginDiscoveryResult {
  skills: PluginSkillEntry[];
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
  files: SkillFileEntry[];
  scan_report: ScanReport;
  lint_issues: LintIssue[];
}

export interface WorkbenchSnapshot {
  scope: 'global' | 'project';
  project_id: string | null;
  cached_at: string | null;
  from_cache: boolean;
  refreshing: boolean;
  refresh_error: string | null;
  health: HealthResponse;
  matrix: MatrixResponse;
  adopt_scan: AdoptScanResult;
  plugins: PluginDiscoveryResult;
  quarantine: QuarantineItemRecord[];
  projects: ProjectSummary[];
  profiles: ProfileRecord[];
  groups: SkillGroupRecord[];
}

export interface WorkbenchRefreshResponse {
  refreshing: boolean;
  started: boolean;
  cached_at: string | null;
}
