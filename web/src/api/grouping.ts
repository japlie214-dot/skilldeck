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
  | 'custom'
  | 'creator'
  | 'origin'
  | 'runtime'
  | 'risk'
  | 'none';

export type SkillOriginKind = 'vault' | 'local' | 'local_conflict' | 'plugin' | 'builtin';

const LEGACY_TOKEN_TO_HEX: Record<string, string> = {
  violet: '#8b5cf6',
  blue: '#3b82f6',
  teal: '#14b8a6',
  amber: '#f59e0b',
  emerald: '#10b981',
  rose: '#f43f5e',
  orange: '#f97316',
  slate: '#64748b',
};

const CONTRAST_CANDIDATES: string[] = [
  '#3b82f6', // Blue
  '#f59e0b', // Amber
  '#10b981', // Emerald
  '#ec4899', // Pink
  '#8b5cf6', // Violet
  '#06b6d4', // Cyan
  '#ef4444', // Red
  '#84cc16', // Lime
  '#f97316', // Orange
  '#6366f1', // Indigo
  '#14b8a6', // Teal
  '#d946ef', // Fuchsia
  '#eab308', // Yellow
  '#0ea5e9', // Sky
  '#22c55e', // Green
  '#e11d48', // Rose
];

const ORIGIN_HEX: Record<string, string> = {
  'In Vault': '#10b981',
  Local: '#f59e0b',
  Conflict: '#ef4444',
  Plugin: '#3b82f6',
  'Built-in': '#8b5cf6',
};

const RISK_HEX: Record<string, string> = {
  clean: '#10b981',
  low: '#06b6d4',
  medium: '#f59e0b',
  high: '#f97316',
  critical: '#ef4444',
};

export function resolveHexColor(colorKey: string | null | undefined, fallbackLabel = ''): string {
  if (colorKey) {
    const trimmed = colorKey.trim().toLowerCase();
    if (/^#[0-9a-f]{6}$/.test(trimmed)) return trimmed;
    if (LEGACY_TOKEN_TO_HEX[trimmed]) return LEGACY_TOKEN_TO_HEX[trimmed];
  }
  return hashPaletteHex(fallbackLabel);
}

export function hashPaletteHex(label: string): string {
  let h = 0;
  for (let i = 0; i < label.length; i += 1) {
    h = (h * 31 + label.charCodeAt(i)) >>> 0;
  }
  return CONTRAST_CANDIDATES[h % CONTRAST_CANDIDATES.length];
}

function parseHexRgb(hex: string): [number, number, number] {
  const clean = hex.replace(/^#/, '');
  const r = parseInt(clean.slice(0, 2), 16) || 0;
  const g = parseInt(clean.slice(2, 4), 16) || 0;
  const b = parseInt(clean.slice(4, 6), 16) || 0;
  return [r, g, b];
}

function perceptualDistance(hexA: string, hexB: string): number {
  const [r1, g1, b1] = parseHexRgb(hexA);
  const [r2, g2, b2] = parseHexRgb(hexB);
  const rMean = (r1 + r2) / 2;
  const dr = r1 - r2;
  const dg = g1 - g2;
  const db = b1 - b2;
  // Redmean perceptual color distance formula
  return Math.sqrt(
    (2 + rMean / 256) * dr * dr + 4 * dg * dg + (2 + (255 - rMean) / 256) * db * db,
  );
}

/**
 * Picks the single color from the palette that maximizes the minimum perceptual distance
 * against every color already assigned to existing groups.
 */
export function pickMostContrastingColor(usedHexColors: string[]): string {
  const normalized = usedHexColors
    .map((c) => resolveHexColor(c, ''))
    .filter((c) => /^#[0-9a-f]{6}$/.test(c));
  if (normalized.length === 0) return CONTRAST_CANDIDATES[0];

  let bestColor = CONTRAST_CANDIDATES[0];
  let bestMinDist = -1;

  for (const cand of CONTRAST_CANDIDATES) {
    let minDist = Infinity;
    for (const used of normalized) {
      const d = perceptualDistance(cand, used);
      if (d < minDist) minDist = d;
    }
    if (minDist > bestMinDist) {
      bestMinDist = minDist;
      bestColor = cand;
    }
  }
  return bestColor;
}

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
  runtimeLabel: string;
  customGroup: string | null;
  customColorHex: string | null;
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
  const groupHexMap = new Map<string, string>();
  for (const g of snapshot.groups ?? []) {
    groupMap.set(g.item_key, g);
    if (g.color_key && !groupHexMap.has(g.group_name)) {
      groupHexMap.set(g.group_name, resolveHexColor(g.color_key, g.group_name));
    }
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
      runtimeLabel: 'Managed Vault',
      customGroup: grp?.group_name ?? null,
      customColorHex: grp
        ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
        : null,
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
      runtimeLabel: g.instances.map((i) => i.target_label).join(', '),
      customGroup: grp?.group_name ?? null,
      customColorHex: grp
        ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
        : null,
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
      runtimeLabel: c.instances.map((i) => i.target_label).join(', '),
      customGroup: grp?.group_name ?? null,
      customColorHex: grp
        ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
        : null,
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
      runtimeLabel: RUNTIME_DISPLAY[p.runtime] ?? p.runtime,
      customGroup: grp?.group_name ?? null,
      customColorHex: grp
        ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
        : null,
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
  colorHex: string | null;
  rows: UnifiedSkillRow[];
}

function colorForBucket(
  mode: GroupByMode,
  label: string,
  list: UnifiedSkillRow[],
  fallbackIndex: number,
): string | null {
  if (mode === 'none') return null;
  if (mode === 'custom') {
    if (label === 'Ungrouped') return null;
    const explicit = list.find((i) => i.customColorHex)?.customColorHex;
    return explicit ?? CONTRAST_CANDIDATES[fallbackIndex % CONTRAST_CANDIDATES.length];
  }
  if (mode === 'origin') return ORIGIN_HEX[label] ?? hashPaletteHex(label);
  if (mode === 'risk') return RISK_HEX[label] ?? hashPaletteHex(label);
  return CONTRAST_CANDIDATES[fallbackIndex % CONTRAST_CANDIDATES.length];
}

export function groupUnifiedRows(rows: UnifiedSkillRow[], mode: GroupByMode): SkillGroupBucket[] {
  if (mode === 'none') {
    return [
      {
        key: '__all__',
        label: 'All skills',
        colorHex: null,
        rows,
      },
    ];
  }

  const buckets = new Map<string, UnifiedSkillRow[]>();
  for (const r of rows) {
    let key: string;
    switch (mode) {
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

  return entries.map(([label, list], idx) => ({
    key: label,
    label,
    colorHex: colorForBucket(mode, label, list, idx),
    rows: list,
  }));
}
