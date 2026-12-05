import type {
  AdoptConflictGroup,
  AdoptReadyGroup,
  MatrixSkillRow,
  PluginSkillEntry,
  ProjectionRecord,
  RiskGrade,
  SecurityFinding,
  SkillGroupRecord,
  WorkbenchSnapshot,
} from './types';

export type GroupByMode =
  | 'use_case'
  | 'custom'
  | 'creator'
  | 'origin'
  | 'runtime'
  | 'risk'
  | 'none';

export type SkillOriginKind = 'vault' | 'local' | 'local_conflict' | 'plugin' | 'builtin';

export type GroupColorKey =
  | 'violet'
  | 'blue'
  | 'teal'
  | 'amber'
  | 'emerald'
  | 'rose'
  | 'orange'
  | 'slate';

export const GROUP_COLORS: GroupColorKey[] = [
  'violet',
  'blue',
  'teal',
  'amber',
  'emerald',
  'rose',
  'orange',
  'slate',
];

export interface UnifiedTargetCell {
  interactive: boolean;
  projection?: ProjectionRecord;
  staticLabel?: string;
  staticTone?: 'local' | 'plugin' | 'disabled' | 'builtin';
  localPath?: string;
}

export interface UnifiedSkillRow {
  itemKey: string;
  kind: SkillOriginKind;
  originLabel: string;
  slug: string;
  displayName: string;
  description: string;
  creator: string;
  useCase: string;
  runtimeLabel: string;
  customGroup: string | null;
  customColor: GroupColorKey | null;
  descriptionChars: number;
  bodyTokensEst: number;
  riskGrade: RiskGrade;
  findings: SecurityFinding[];
  primaryPath: string | null;
  vaultMatchesHash: boolean;
  alreadyInVault: boolean;
  overlapWarnings: string[];
  targetCells: Record<string, UnifiedTargetCell>;
  vaultRow?: MatrixSkillRow;
  localReady?: AdoptReadyGroup;
  localConflict?: AdoptConflictGroup;
  pluginEntry?: PluginSkillEntry;
}

const USE_CASE_COLORS: Record<string, GroupColorKey> = {
  'UI & Design': 'violet',
  'Workflow & Planning': 'blue',
  'Data & Engineering': 'teal',
  'Docs & Media': 'amber',
  'Agent & Security': 'emerald',
};

const ORIGIN_COLORS: Record<string, GroupColorKey> = {
  'In Vault': 'emerald',
  Local: 'amber',
  Conflict: 'rose',
  Plugin: 'blue',
  'Built-in': 'slate',
};

const RISK_COLORS: Record<string, GroupColorKey> = {
  clean: 'emerald',
  low: 'teal',
  medium: 'amber',
  high: 'orange',
  critical: 'rose',
};

export function classifyUseCase(slug: string, description: string, pluginName?: string): string {
  const hay = `${slug} ${pluginName ?? ''} ${description}`.toLowerCase();

  if (
    /\b(ui|ux|css|tailwind|streamlit|design|unslop|frontend|component|deckanim|animation|figma|chrome[- ]extension|web|browser|popover|contrast)\b/.test(
      hay,
    )
  ) {
    return 'UI & Design';
  }
  if (
    /\b(kanban|swarm|coom|plan|planning|workflow|orchestrat|relay|automation|migrate|grill|ticket|schedule)\b/.test(
      hay,
    )
  ) {
    return 'Workflow & Planning';
  }
  if (
    /\b(snowflake|sql|mcda|qa|mcp|rust|python|git|debug|test|sdk|api|database|informatica|snowball|memb|audit)\b/.test(
      hay,
    )
  ) {
    return 'Data & Engineering';
  }
  if (
    /\b(watch|video|whisper|ffmpeg|writing|write|guide|docs|documentation|semantic-docs|pdf|markdown|diagram)\b/.test(
      hay,
    )
  ) {
    return 'Docs & Media';
  }
  if (
    /\b(agy-|antigravity|plugin|skill|cowork|council|permission|security|hook|settings|conversation|generative_ui)\b/.test(
      hay,
    )
  ) {
    return 'Agent & Security';
  }
  return 'General Utilities';
}

export function hashPaletteColor(label: string): GroupColorKey {
  let h = 0;
  for (let i = 0; i < label.length; i += 1) {
    h = (h * 31 + label.charCodeAt(i)) >>> 0;
  }
  return GROUP_COLORS[h % (GROUP_COLORS.length - 1)] ?? 'slate';
}

export function colorForGroup(
  mode: GroupByMode,
  groupName: string,
  items: UnifiedSkillRow[],
): GroupColorKey {
  if (mode === 'use_case') {
    return USE_CASE_COLORS[groupName] ?? 'slate';
  }
  if (mode === 'origin') {
    return ORIGIN_COLORS[groupName] ?? 'slate';
  }
  if (mode === 'risk') {
    return RISK_COLORS[groupName] ?? 'slate';
  }
  if (mode === 'custom') {
    if (groupName === 'Ungrouped') return 'slate';
    const override = items.find((i) => i.customColor)?.customColor;
    return override ?? hashPaletteColor(groupName);
  }
  return hashPaletteColor(groupName);
}

const RUNTIME_DISPLAY: Record<string, string> = {
  'claude-desktop': 'Claude Desktop',
  'claude-code': 'Claude Code',
  antigravity: 'Antigravity',
};

function runtimeToTargetId(runtime: string): string {
  if (runtime === 'claude-desktop' || runtime === 'claude-code') return 'claude';
  if (runtime === 'antigravity') return 'antigravity';
  return runtime;
}

export function normalizeWorkbenchRows(snapshot: WorkbenchSnapshot | null): UnifiedSkillRow[] {
  if (!snapshot) return [];
  const groupMap = new Map<string, SkillGroupRecord>();
  for (const g of snapshot.groups ?? []) {
    groupMap.set(g.item_key, g);
  }

  const homeBase = snapshot.health?.home?.replace(/[\\/]+$/, '') ?? '';
  const rows: UnifiedSkillRow[] = [];

  // 1. Vault canonical skills
  for (const r of snapshot.matrix.rows) {
    const itemKey = `vault:${r.skill.slug}`;
    const grp = groupMap.get(itemKey);
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const [tid, proj] of Object.entries(r.projections)) {
      targetCells[tid] = { interactive: true, projection: proj };
    }
    rows.push({
      itemKey,
      kind: 'vault',
      originLabel: 'In Vault',
      slug: r.skill.slug,
      displayName: r.skill.display_name,
      description: r.skill.description,
      creator: r.creator || 'You (Vault)',
      useCase: classifyUseCase(r.skill.slug, r.skill.description),
      runtimeLabel: 'Managed Vault',
      customGroup: grp?.group_name ?? null,
      customColor: (grp?.color_key as GroupColorKey | undefined) ?? null,
      descriptionChars: r.skill.description_chars,
      bodyTokensEst: r.skill.body_tokens_est,
      riskGrade: r.skill.risk_grade,
      findings: [],
      primaryPath: homeBase ? `${homeBase}\\store\\${r.skill.slug}` : null,
      vaultMatchesHash: true,
      alreadyInVault: true,
      overlapWarnings: r.overlap_warnings,
      targetCells,
      vaultRow: r,
    });
  }

  // 2. Unmanaged local skills ready to adopt
  for (const g of snapshot.adopt_scan.ready) {
    const primary = g.instances[0];
    if (!primary) continue;
    const itemKey = `local:${g.slug}`;
    const grp = groupMap.get(itemKey);
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const inst of g.instances) {
      targetCells[inst.target_id] = {
        interactive: false,
        staticLabel: 'local',
        staticTone: 'local',
        localPath: inst.path,
      };
    }
    rows.push({
      itemKey,
      kind: 'local',
      originLabel: 'Local',
      slug: g.slug,
      displayName: primary.display_name,
      description: primary.description,
      creator: primary.creator || 'You (Local)',
      useCase: classifyUseCase(g.slug, primary.description),
      runtimeLabel: g.instances.map((i) => i.target_label).join(', '),
      customGroup: grp?.group_name ?? null,
      customColor: (grp?.color_key as GroupColorKey | undefined) ?? null,
      descriptionChars: primary.description_chars || primary.description.length,
      bodyTokensEst: primary.body_tokens_est,
      riskGrade: primary.risk_grade || 'clean',
      findings: primary.findings ?? [],
      primaryPath: primary.path,
      vaultMatchesHash: false,
      alreadyInVault: g.already_in_vault,
      overlapWarnings: g.overlap_warnings,
      targetCells,
      localReady: g,
    });
  }

  // 3. Unmanaged divergent local conflicts
  for (const c of snapshot.adopt_scan.conflicts) {
    const primary = c.instances[0];
    if (!primary) continue;
    const itemKey = `local:${c.slug}`;
    const grp = groupMap.get(itemKey);
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const inst of c.instances) {
      targetCells[inst.target_id] = {
        interactive: false,
        staticLabel: 'conflict',
        staticTone: 'local',
        localPath: inst.path,
      };
    }
    rows.push({
      itemKey,
      kind: 'local_conflict',
      originLabel: 'Conflict',
      slug: c.slug,
      displayName: primary.display_name,
      description: primary.description,
      creator: primary.creator || 'You (Local)',
      useCase: classifyUseCase(c.slug, primary.description),
      runtimeLabel: c.instances.map((i) => i.target_label).join(', '),
      customGroup: grp?.group_name ?? null,
      customColor: (grp?.color_key as GroupColorKey | undefined) ?? null,
      descriptionChars: primary.description_chars || primary.description.length,
      bodyTokensEst: primary.body_tokens_est,
      riskGrade: primary.risk_grade || 'clean',
      findings: primary.findings ?? [],
      primaryPath: primary.path,
      vaultMatchesHash: false,
      alreadyInVault: false,
      overlapWarnings: c.overlap_warnings,
      targetCells,
      localConflict: c,
    });
  }

  // 4. Plugin & Built-in skills
  for (const p of snapshot.plugins.skills) {
    const isBuiltin = p.plugin_id === 'antigravity-builtin';
    const itemKey = `plugin:${p.runtime}:${p.plugin_id}:${p.skill_slug}`;
    const grp = groupMap.get(itemKey);
    const targetId = runtimeToTargetId(p.runtime);
    const targetCells: Record<string, UnifiedTargetCell> = {
      [targetId]: {
        interactive: false,
        staticLabel: isBuiltin ? 'built-in' : p.enabled ? 'plugin' : 'disabled',
        staticTone: isBuiltin ? 'builtin' : p.enabled ? 'plugin' : 'disabled',
        localPath: p.skill_dir,
      },
    };
    rows.push({
      itemKey,
      kind: isBuiltin ? 'builtin' : 'plugin',
      originLabel: isBuiltin ? 'Built-in' : 'Plugin',
      slug: p.skill_slug,
      displayName: p.display_name,
      description: p.description,
      creator: p.creator || p.plugin_name,
      useCase: classifyUseCase(p.skill_slug, p.description, p.plugin_name),
      runtimeLabel: RUNTIME_DISPLAY[p.runtime] ?? p.runtime,
      customGroup: grp?.group_name ?? null,
      customColor: (grp?.color_key as GroupColorKey | undefined) ?? null,
      descriptionChars: p.description_chars,
      bodyTokensEst: p.body_tokens_est,
      riskGrade: p.risk_grade,
      findings: p.findings ?? [],
      primaryPath: p.skill_dir,
      vaultMatchesHash: p.vault_matches_hash,
      alreadyInVault: p.already_in_vault,
      overlapWarnings: [],
      targetCells,
      pluginEntry: p,
    });
  }

  return rows;
}

export interface SkillGroupBucket {
  key: string;
  label: string;
  color: GroupColorKey;
  rows: UnifiedSkillRow[];
}

export function groupUnifiedRows(rows: UnifiedSkillRow[], mode: GroupByMode): SkillGroupBucket[] {
  if (mode === 'none') {
    return [
      {
        key: '__all__',
        label: 'All skills',
        color: 'slate',
        rows,
      },
    ];
  }

  const buckets = new Map<string, UnifiedSkillRow[]>();
  for (const r of rows) {
    let key: string;
    switch (mode) {
      case 'use_case':
        key = r.useCase;
        break;
      case 'custom':
        key = r.customGroup || 'Ungrouped';
        break;
      case 'creator':
        key = r.creator || 'Unknown';
        break;
      case 'origin':
        key = r.originLabel;
        break;
      case 'runtime':
        key = r.runtimeLabel;
        break;
      case 'risk':
        key = r.riskGrade;
        break;
    }
    const list = buckets.get(key) ?? [];
    list.push(r);
    buckets.set(key, list);
  }

  const entries = Array.from(buckets.entries());
  entries.sort(([aKey, aList], [bKey, bList]) => {
    if (aKey === 'Ungrouped') return 1;
    if (bKey === 'Ungrouped') return -1;
    if (mode === 'risk') {
      const order: Record<string, number> = {
        critical: 0,
        high: 1,
        medium: 2,
        low: 3,
        clean: 4,
      };
      return (order[aKey] ?? 9) - (order[bKey] ?? 9);
    }
    if (mode === 'origin') {
      const order: Record<string, number> = {
        Conflict: 0,
        'In Vault': 1,
        Local: 2,
        Plugin: 3,
        'Built-in': 4,
      };
      return (order[aKey] ?? 9) - (order[bKey] ?? 9);
    }
    return bList.length - aList.length || aKey.localeCompare(bKey);
  });

  return entries.map(([label, list]) => ({
    key: label,
    label,
    color: colorForGroup(mode, label, list),
    rows: list,
  }));
}
