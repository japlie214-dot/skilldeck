import type {
  DirectoryDiff,
  FullSecurityScanResponse,
  HealthResponse,
  IngestOutcome,
  LlmConfig,
  LlmSettingsResponse,
  MarketplaceOpResponse,
  MarketplacesOverview,
  MarketplaceUpdatesResult,
  PathInspectResponse,
  McpDiscoveryResult,
  McpUpdatesResult,
  CliExecutionResult,
  PluginDiscoveryResult,
  ProjectSummary,
  QuarantineCompatibleResponse,
  QuarantineDetail,
  QuarantineItemRecord,
  ScanBaselineRecord,
  SecurityOverviewResponse,
  SkillGroupRecord,
  TargetInfo,
  ToolsOverview,
  WorkbenchRefreshResponse,
  WorkbenchSnapshot,
} from './types';

export class ApiClientError extends Error {
  code: string;
  status: number;

  constructor(code: string, message: string, status: number) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (method !== 'GET' && method !== 'HEAD') {
    headers['Content-Type'] = 'application/json';
    headers['X-Skilldeck-Client'] = 'ui';
  }
  const res = await fetch(path, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : method !== 'GET' && method !== 'HEAD' ? '{}' : undefined,
  });
  const payload = await res.json().catch(() => null);
  if (!res.ok) {
    const code = payload?.error?.code ?? 'HTTP_ERROR';
    const message = payload?.error?.message ?? `Request failed with status ${res.status}`;
    throw new ApiClientError(code, message, res.status);
  }
  return payload.data as T;
}

export const api = {
  health: () => request<HealthResponse>('GET', '/api/v1/health'),
  targets: () => request<TargetInfo[]>('GET', '/api/v1/targets'),

  workbench: (scope: 'global' | 'project', projectId?: string | null, cacheOnly = false) => {
    const qs = new URLSearchParams({ scope });
    if (scope === 'project' && projectId) qs.set('project_id', projectId);
    if (cacheOnly) qs.set('cache_only', '1');
    return request<WorkbenchSnapshot>('GET', `/api/v1/workbench?${qs.toString()}`);
  },
  refreshWorkbench: (scope: 'global' | 'project', projectId?: string | null) =>
    request<WorkbenchRefreshResponse>('POST', '/api/v1/workbench/refresh', {
      scope,
      project_id: scope === 'project' ? projectId ?? null : null,
    }),

  getInventoryDiff: (left: string, right: string, leftLabel: string, rightLabel: string) => {
    const qs = new URLSearchParams({
      left,
      right,
      left_label: leftLabel,
      right_label: rightLabel,
    });
    return request<DirectoryDiff>('GET', `/api/v1/inventory/diff?${qs.toString()}`);
  },

  listQuarantine: () => request<QuarantineItemRecord[]>('GET', '/api/v1/quarantine'),
  ingestQuarantine: (payload: {
    source: string;
    source_type?: string;
    ref_name?: string;
    skill_path?: string;
    allow_multi?: boolean;
  }) => request<IngestOutcome>('POST', '/api/v1/quarantine/ingest', payload),
  quarantineGit: (payload: {
    url: string;
    ref_name?: string;
    skill_path?: string;
    allow_multi?: boolean;
  }) => request<IngestOutcome>('POST', '/api/v1/quarantine/git', payload),
  quarantineMarkdown: (payload: { filename: string; content: string }) =>
    request<QuarantineDetail>('POST', '/api/v1/quarantine/markdown', payload),
  purgeQuarantine: () => request<number>('POST', '/api/v1/quarantine/purge', {}),
  getQuarantine: (id: string) =>
    request<QuarantineDetail>('GET', `/api/v1/quarantine/${encodeURIComponent(id)}`),
  getQuarantineFile: (id: string, relPath: string) =>
    request<{ rel_path: string; content: string }>(
      'GET',
      `/api/v1/quarantine/${encodeURIComponent(id)}/files/${relPath.split('/').map(encodeURIComponent).join('/')}`,
    ),
  deleteQuarantine: (id: string) =>
    request<boolean>('DELETE', `/api/v1/quarantine/${encodeURIComponent(id)}`),

  listProjects: () => request<ProjectSummary[]>('GET', '/api/v1/projects'),
  createProject: (path: string, name?: string) =>
    request<ProjectSummary>('POST', '/api/v1/projects', { path, name }),
  deleteProject: (id: string) =>
    request<boolean>('DELETE', `/api/v1/projects/${encodeURIComponent(id)}`),

  createBaseline: (payload: { skill_slug: string; rule_id: string; fingerprint: string; reason: string }) =>
    request<ScanBaselineRecord>('POST', '/api/v1/baselines', payload),
  deleteBaseline: (id: string) =>
    request<boolean>('DELETE', `/api/v1/baselines/${encodeURIComponent(id)}`),

  plugins: () => request<PluginDiscoveryResult>('GET', '/api/v1/plugins'),
  mcpServers: () => request<McpDiscoveryResult>('GET', '/api/v1/mcp-servers'),
  mcpUpdates: (force = false) =>
    request<McpUpdatesResult>('GET', `/api/v1/mcp-servers/updates${force ? '?force=true' : ''}`),
  updateMcpServer: (payload: { runtime: string; name: string; scope: string }) =>
    request<CliExecutionResult[]>('POST', '/api/v1/mcp-servers/update', payload),
  setSkillGroup: (item_key: string, group_name: string, color_key?: string | null) =>
    request<SkillGroupRecord>('PUT', '/api/v1/groups', {
      item_key,
      group_name,
      color_key: color_key ?? null,
    }),
  deleteSkillGroup: (itemKey: string) =>
    request<boolean>(
      'DELETE',
      `/api/v1/groups/${itemKey.split('/').map(encodeURIComponent).join('/')}`,
    ),
  inspectPath: (skillPath: string) =>
    request<PathInspectResponse>('GET', `/api/v1/inspect?path=${encodeURIComponent(skillPath)}`),
  inspectPathFile: (skillPath: string, relPath: string) =>
    request<{ rel_path: string; content: string }>(
      'GET',
      `/api/v1/inspect/file?path=${encodeURIComponent(skillPath)}&rel_path=${encodeURIComponent(relPath)}`,
    ),

  getToolsStatus: () => request<ToolsOverview>('GET', '/api/v1/tools/status'),
  checkTools: () => request<ToolsOverview>('POST', '/api/v1/tools/check', {}),
  updateTools: (tool = 'all') => request<ToolsOverview>('POST', '/api/v1/tools/update', { tool }),

  getSecurityOverview: () => request<SecurityOverviewResponse>('GET', '/api/v1/security/overview'),
  runSecurityScan: (payload: {
    path: string;
    target_kind?: string;
    target_ref?: string;
    quarantine_id?: string;
    llm_mode?: string;
    llm_cli_harness?: string;
    llm_api_provider?: string;
    llm_model?: string | null;
    llm_effort?: string;
  }) => request<FullSecurityScanResponse>('POST', '/api/v1/security/scan', payload),

  getLlmSettings: () => request<LlmSettingsResponse>('GET', '/api/v1/settings/llm'),
  updateLlmSettings: (config: LlmConfig) =>
    request<LlmSettingsResponse>('PUT', '/api/v1/settings/llm', config),

  getQuarantineCompatible: (id: string) =>
    request<QuarantineCompatibleResponse>(
      'GET',
      `/api/v1/quarantine/${encodeURIComponent(id)}/compatible`,
    ),
  getMarketplaces: () => request<MarketplacesOverview>('GET', '/api/v1/marketplaces'),
  marketplaceUpdates: (force = false) =>
    request<MarketplaceUpdatesResult>('GET', `/api/v1/marketplaces/updates${force ? '?force=true' : ''}`),
  installMarketplace: (payload: {
    harness_ids: string[];
    plugin_or_source: string;
    marketplace?: string | null;
    scope?: string;
    quarantine_id?: string | null;
    confirm_caution?: boolean;
  }) => request<MarketplaceOpResponse>('POST', '/api/v1/marketplace/install', payload),
  updateMarketplace: (payload: {
    harness_id: string;
    plugin?: string | null;
    marketplace?: string | null;
    scope?: string;
  }) => request<MarketplaceOpResponse>('POST', '/api/v1/marketplace/update', payload),
  /** Adds a scanned marketplace; the server takes its Git URL from the Quarantine record. */
  addMarketplace: (payload: { harness_ids: string[]; quarantine_id: string; confirm_caution: boolean }) =>
    request<MarketplaceOpResponse>('POST', '/api/v1/marketplace/add', payload),
  /** Adds a scanned MCP server; the launch command comes from its server.json on the server. */
  addMcpServer: (payload: { harness_ids: string[]; quarantine_id: string; confirm_caution: boolean }) =>
    request<MarketplaceOpResponse>('POST', '/api/v1/mcp/add', payload),
  uninstallMarketplace: (payload: {
    harness_id: string;
    plugin: string;
    scope?: string;
  }) => request<MarketplaceOpResponse>('POST', '/api/v1/marketplace/uninstall', payload),
};
