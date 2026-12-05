import type {
  ActivityRecord,
  AdoptScanResult,
  ApplyProfilePreview,
  DirectoryDiff,
  HealthResponse,
  IngestOutcome,
  MatrixResponse,
  PathInspectResponse,
  PluginDiscoveryResult,
  ProfileRecord,
  ProjectionRecord,
  ProjectSummary,
  QuarantineDetail,
  QuarantineItemRecord,
  ReconcileSummary,
  ScanBaselineRecord,
  SkillDetailResponse,
  SkillGroupRecord,
  SkillRecord,
  SyncSummary,
  TargetInfo,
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
  matrix: (scope: 'global' | 'project', projectId?: string | null) => {
    const qs = new URLSearchParams({ scope });
    if (scope === 'project' && projectId) qs.set('project_id', projectId);
    return request<MatrixResponse>('GET', `/api/v1/matrix?${qs.toString()}`);
  },
  reconcile: (scope?: string, projectId?: string | null) =>
    request<ReconcileSummary>('POST', '/api/v1/reconcile', { scope, project_id: projectId ?? null }),
  sync: (payload: { scope?: string; project_id?: string | null; target_id?: string; dry_run?: boolean }) =>
    request<SyncSummary>('POST', '/api/v1/sync', payload),

  listSkills: () => request<SkillRecord[]>('GET', '/api/v1/skills'),
  createSkill: (payload: {
    name: string;
    description: string;
    create_scripts?: boolean;
    create_references?: boolean;
    target_ids?: string[];
  }) => request<SkillRecord>('POST', '/api/v1/skills', payload),
  getSkill: (slug: string) => request<SkillDetailResponse>('GET', `/api/v1/skills/${encodeURIComponent(slug)}`),
  getSkillFile: (slug: string, relPath: string) =>
    request<{ rel_path: string; content: string }>(
      'GET',
      `/api/v1/skills/${encodeURIComponent(slug)}/files/${relPath.split('/').map(encodeURIComponent).join('/')}`,
    ),
  putSkillFile: (slug: string, relPath: string, content: string) =>
    request<SkillRecord>(
      'PUT',
      `/api/v1/skills/${encodeURIComponent(slug)}/files/${relPath.split('/').map(encodeURIComponent).join('/')}`,
      { content },
    ),
  deleteSkill: (slug: string, removeProjections = true) =>
    request<boolean>(
      'DELETE',
      `/api/v1/skills/${encodeURIComponent(slug)}?remove_projections=${removeProjections}`,
    ),

  putProjection: (payload: {
    skill_slug: string;
    target_id: string;
    scope: 'global' | 'project';
    project_id?: string | null;
    enabled: boolean;
    sync_mode?: 'copy' | 'symlink' | 'codex_config';
    git_exclude?: boolean;
  }) => request<ProjectionRecord>('PUT', '/api/v1/projections', payload),
  getProjectionDiff: (id: string) =>
    request<DirectoryDiff>('GET', `/api/v1/projections/${encodeURIComponent(id)}/diff`),
  resolveProjection: (id: string, action: 'promote' | 'revert') =>
    request<ProjectionRecord>('POST', `/api/v1/projections/${encodeURIComponent(id)}/resolve`, { action }),

  listQuarantine: () => request<QuarantineItemRecord[]>('GET', '/api/v1/quarantine'),
  ingestQuarantine: (payload: {
    source: string;
    source_type?: string;
    ref_name?: string;
    skill_path?: string;
    allow_multi?: boolean;
  }) => request<IngestOutcome>('POST', '/api/v1/quarantine/ingest', payload),
  getQuarantine: (id: string) =>
    request<QuarantineDetail>('GET', `/api/v1/quarantine/${encodeURIComponent(id)}`),
  getQuarantineFile: (id: string, relPath: string) =>
    request<{ rel_path: string; content: string }>(
      'GET',
      `/api/v1/quarantine/${encodeURIComponent(id)}/files/${relPath.split('/').map(encodeURIComponent).join('/')}`,
    ),
  approveQuarantine: (
    id: string,
    payload: {
      target_ids: string[];
      accept_baselines: Array<{ rule_id: string; fingerprint: string; reason: string }>;
      override_slug?: string;
      confirm_high_risk: boolean;
    },
  ) => request<SkillRecord>('POST', `/api/v1/quarantine/${encodeURIComponent(id)}/approve`, payload),
  rejectQuarantine: (id: string) =>
    request<boolean>('DELETE', `/api/v1/quarantine/${encodeURIComponent(id)}`),
  checkUpdates: (slug?: string) =>
    request<QuarantineDetail[]>('POST', '/api/v1/updates/check', { slug: slug ?? null }),

  adoptScan: (includeProjects = false) =>
    request<AdoptScanResult>('POST', '/api/v1/adopt/scan', { include_projects: includeProjects }),
  adoptApply: (
    selections: Array<{ slug: string; chosen_path: string; target_slug?: string }>,
    includeProjects = false,
  ) =>
    request<{ adopted_slugs: string[]; created_projections: number }>('POST', '/api/v1/adopt/apply', {
      selections,
      include_projects: includeProjects,
    }),

  listProjects: () => request<ProjectSummary[]>('GET', '/api/v1/projects'),
  createProject: (path: string, name?: string) =>
    request<ProjectSummary>('POST', '/api/v1/projects', { path, name }),
  deleteProject: (id: string) =>
    request<boolean>('DELETE', `/api/v1/projects/${encodeURIComponent(id)}`),
  exportLockfile: (projectId: string) =>
    request<unknown>('GET', `/api/v1/projects/${encodeURIComponent(projectId)}/lockfile`),
  installLockfile: (projectId: string, dryRun: boolean) =>
    request<{ dry_run: boolean; planned: string[]; missing_from_vault: string[] }>(
      'POST',
      `/api/v1/projects/${encodeURIComponent(projectId)}/lockfile/install`,
      { dry_run: dryRun },
    ),

  listProfiles: () => request<ProfileRecord[]>('GET', '/api/v1/profiles'),
  upsertProfile: (payload: { name: string; description: string; skill_slugs: string[] }) =>
    request<ProfileRecord>('POST', '/api/v1/profiles', payload),
  deleteProfile: (id: string) =>
    request<boolean>('DELETE', `/api/v1/profiles/${encodeURIComponent(id)}`),
  applyProfile: (
    id: string,
    payload: { scope: 'global' | 'project'; project_id?: string | null; target_ids: string[]; dry_run: boolean },
  ) => request<ApplyProfilePreview>('POST', `/api/v1/profiles/${encodeURIComponent(id)}/apply`, payload),

  createBaseline: (payload: { skill_slug: string; rule_id: string; fingerprint: string; reason: string }) =>
    request<ScanBaselineRecord>('POST', '/api/v1/baselines', payload),
  deleteBaseline: (id: string) =>
    request<boolean>('DELETE', `/api/v1/baselines/${encodeURIComponent(id)}`),

  listActivity: () => request<ActivityRecord[]>('GET', '/api/v1/activity'),
  plugins: () => request<PluginDiscoveryResult>('GET', '/api/v1/plugins'),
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
};
