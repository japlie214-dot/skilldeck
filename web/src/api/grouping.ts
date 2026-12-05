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
  'In Vault + Plugin': '#06b6d4',
  'In Vault + Local': '#14b8a6',
  Local: '#f59e0b',
  'Local + Plugin': '#f97316',
  Conflict: '#ef4444',
  'Conflict + Plugin': '#ef4444',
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
  coLocatedLabel?: string;
  coLocatedTone?: 'local' | 'plugin' | 'disabled' | 'builtin';
}

export interface UnifiedSkillRow {
  itemKey: string;
  sourceKeys: string[];
  kind: SkillOriginKind;
  origins: SkillOriginKind[];
  originLabel: string;
  slug: string;
  displayName: string;
  description: string;
  creator: string;
  runtimeLabel: string;
  copyCount: number;
  hasHashDivergence: boolean;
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
  pluginEntries: PluginSkillEntry[];
}

export const RUNTIME_DISPLAY: Record<string, string> = {
  'claude-desktop': 'Claude Desktop',
  'claude-code': 'Claude Code',
  antigravity: 'Antigravity',
};

const ORIGIN_PRIORITY: Record<SkillOriginKind, number> = {
  vault: 0,
  local_conflict: 1,
  local: 2,
  plugin: 3,
  builtin: 4,
};

const RISK_RANK: Record<RiskGrade, number> = {
  clean: 0,
  low: 1,
  medium: 2,
  high: 3,
  critical: 4,
};

function runtimeToTargetId(runtime: string): string {
  if (runtime === 'claude-desktop' || runtime === 'claude-code') return 'claude';
  if (runtime === 'antigravity') return 'antigravity';
  return runtime;
}

export function normalizeIdentityPart(value: string): string {
  return value.trim().toLowerCase();
}

export function buildSlugCreatorMergeKey(slug: string, creator: string): string {
  return `${normalizeIdentityPart(slug)}\u0000${normalizeIdentityPart(creator)}`;
}

function fnv1aHex(input: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, '0');
}

function staticTonePriority(tone?: UnifiedTargetCell['staticTone']): number {
  switch (tone) {
    case 'local':
      return 4;
    case 'builtin':
      return 3;
    case 'plugin':
      return 2;
    case 'disabled':
      return 1;
    default:
      return 0;
  }
}

function mergeTargetCell(
  targetMap: Record<string, UnifiedTargetCell>,
  targetId: string,
  incoming: UnifiedTargetCell,
): void {
  const existing = targetMap[targetId];
  if (!existing) {
    targetMap[targetId] = { ...incoming };
    return;
  }
  if (existing.interactive) {
    if (!incoming.interactive && incoming.staticLabel) {
      if (
        !existing.coLocatedLabel ||
        staticTonePriority(incoming.staticTone) > staticTonePriority(existing.coLocatedTone)
      ) {
        existing.coLocatedLabel = incoming.staticLabel;
        existing.coLocatedTone = incoming.staticTone;
      }
    }
    return;
  }
  if (incoming.interactive) {
    targetMap[targetId] = {
      ...incoming,
      coLocatedLabel: existing.staticLabel ?? incoming.coLocatedLabel,
      coLocatedTone: existing.staticTone ?? incoming.coLocatedTone,
    };
    return;
  }
  // Prefer local/conflict over plugin, and enabled plugin over disabled
  const existingConflict = existing.staticLabel === 'conflict' ? 1 : 0;
  const incomingConflict = incoming.staticLabel === 'conflict' ? 1 : 0;
  if (
    incomingConflict > existingConflict ||
    (incomingConflict === existingConflict &&
      staticTonePriority(incoming.staticTone) > staticTonePriority(existing.staticTone))
  ) {
    targetMap[targetId] = { ...incoming };
  }
}

function formatMergedOriginLabel(origins: SkillOriginKind[]): string {
  const hasVault = origins.includes('vault');
  const hasConflict = origins.includes('local_conflict');
  const hasLocal = origins.includes('local');
  const hasPlugin = origins.includes('plugin');
  const hasBuiltin = origins.includes('builtin');

  if (hasVault) {
    if (hasConflict) return 'In Vault + Local';
    if (hasLocal) return 'In Vault + Local';
    if (hasPlugin || hasBuiltin) return 'In Vault + Plugin';
    return 'In Vault';
  }
  if (hasConflict) return hasPlugin || hasBuiltin ? 'Conflict + Plugin' : 'Conflict';
  if (hasLocal) return hasPlugin || hasBuiltin ? 'Local + Plugin' : 'Local';
  if (hasPlugin) return 'Plugin';
  return 'Built-in';
}

interface CandidateRow {
  itemKey: string;
  kind: SkillOriginKind;
  slug: string;
  displayName: string;
  description: string;
  creator: string;
  runtimeParts: string[];
  descriptionChars: number;
  bodyTokensEst: number;
  riskGrade: RiskGrade;
  findings: SecurityFinding[];
  primaryPath: string | null;
  vaultMatchesHash: boolean;
  alreadyInVault: boolean;
  overlapWarnings: string[];
  targetCells: Record<string, UnifiedTargetCell>;
  hashes: string[];
  copyCount: number;
  vaultRow?: MatrixSkillRow;
  localReady?: AdoptReadyGroup;
  localConflict?: AdoptConflictGroup;
  pluginEntry?: PluginSkillEntry;
}

function candidatePriority(c: CandidateRow): number {
  const base = ORIGIN_PRIORITY[c.kind] * 10;
  if (c.pluginEntry && !c.pluginEntry.enabled) return base + 5;
  return base;
}

function mergeCandidates(
  candidates: CandidateRow[],
  groupMap: Map<string, SkillGroupRecord>,
  groupHexMap: Map<string, string>,
): UnifiedSkillRow {
  const sorted = [...candidates].sort(
    (a, b) =>
      candidatePriority(a) - candidatePriority(b) ||
      a.itemKey.localeCompare(b.itemKey),
  );
  const lead = sorted[0];

  const sourceKeys: string[] = [];
  const originSet = new Set<SkillOriginKind>();
  const runtimeSet = new Set<string>();
  const overlapSet = new Set<string>();
  const hashSet = new Set<string>();
  const findingSeen = new Set<string>();
  const findings: SecurityFinding[] = [];
  const targetCells: Record<string, UnifiedTargetCell> = {};
  const pluginEntries: PluginSkillEntry[] = [];

  let vaultRow: MatrixSkillRow | undefined;
  let localReady: AdoptReadyGroup | undefined;
  let localConflict: AdoptConflictGroup | undefined;
  let maxRisk: RiskGrade = lead.riskGrade;
  let totalCopies = 0;
  let vaultMatchesHash = true;
  let alreadyInVault = false;

  for (const c of sorted) {
    if (!sourceKeys.includes(c.itemKey)) sourceKeys.push(c.itemKey);
    originSet.add(c.kind);
    for (const rt of c.runtimeParts) {
      if (rt) runtimeSet.add(rt);
    }
    for (const ow of c.overlapWarnings) overlapSet.add(ow);
    for (const h of c.hashes) {
      if (h) hashSet.add(h);
    }
    totalCopies += c.copyCount;

    if (RISK_RANK[c.riskGrade] > RISK_RANK[maxRisk]) {
      maxRisk = c.riskGrade;
    }
    for (const f of c.findings) {
      const fKey = `${f.rule_id}\u0000${f.rel_path}\u0000${f.line}\u0000${f.fingerprint}`;
      if (!findingSeen.has(fKey)) {
        findingSeen.add(fKey);
        findings.push(f);
      }
    }
    for (const [tid, cell] of Object.entries(c.targetCells)) {
      mergeTargetCell(targetCells, tid, cell);
    }

    if (c.vaultRow && !vaultRow) vaultRow = c.vaultRow;
    if (c.localReady && !localReady) localReady = c.localReady;
    if (c.localConflict && !localConflict) localConflict = c.localConflict;
    if (c.pluginEntry) pluginEntries.push(c.pluginEntry);
    if (c.alreadyInVault) alreadyInVault = true;
    if (!c.vaultMatchesHash) vaultMatchesHash = false;
  }

  pluginEntries.sort(
    (a, b) =>
      a.runtime.localeCompare(b.runtime) ||
      a.plugin_id.localeCompare(b.plugin_id) ||
      a.skill_dir.localeCompare(b.skill_dir),
  );

  const origins = Array.from(originSet).sort(
    (a, b) => ORIGIN_PRIORITY[a] - ORIGIN_PRIORITY[b],
  );
  const primaryKind = origins[0];

  const canonicalItemKey =
    sorted.length === 1
      ? lead.itemKey
      : primaryKind === 'vault'
        ? `vault:${lead.slug}`
        : primaryKind === 'local' || primaryKind === 'local_conflict'
          ? `local:${lead.slug}`
          : `skill:${normalizeIdentityPart(lead.slug)}::${fnv1aHex(normalizeIdentityPart(lead.creator))}`;

  let grp = groupMap.get(canonicalItemKey);
  if (!grp) {
    for (const k of sourceKeys) {
      const hit = groupMap.get(k);
      if (hit) {
        grp = hit;
        break;
      }
    }
  }

  const hasHashDivergence =
    hashSet.size > 1 ||
    originSet.has('local_conflict') ||
    (Boolean(vaultRow) && pluginEntries.some((p) => !p.vault_matches_hash));

  return {
    itemKey: canonicalItemKey,
    sourceKeys,
    kind: primaryKind,
    origins,
    originLabel: formatMergedOriginLabel(origins),
    slug: lead.slug,
    displayName: lead.displayName,
    description: lead.description,
    creator: lead.creator,
    runtimeLabel: Array.from(runtimeSet).join(', '),
    copyCount: totalCopies,
    hasHashDivergence,
    customGroup: grp?.group_name ?? null,
    customColorHex: grp
      ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
      : null,
    descriptionChars: lead.descriptionChars,
    bodyTokensEst: lead.bodyTokensEst,
    riskGrade: maxRisk,
    findings,
    primaryPath: lead.primaryPath,
    vaultMatchesHash: vaultRow ? pluginEntries.every((p) => p.vault_matches_hash) : vaultMatchesHash,
    alreadyInVault: Boolean(vaultRow) || alreadyInVault,
    overlapWarnings: Array.from(overlapSet),
    targetCells,
    vaultRow,
    localReady,
    localConflict,
    pluginEntry: pluginEntries[0],
    pluginEntries,
  };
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
  const candidates: CandidateRow[] = [];

  // 1. Vault canonical skills
  for (const r of snapshot.matrix.rows) {
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const [tid, proj] of Object.entries(r.projections)) {
      targetCells[tid] = { interactive: true, projection: proj };
    }
    candidates.push({
      itemKey: `vault:${r.skill.slug}`,
      kind: 'vault',
      slug: r.skill.slug,
      displayName: r.skill.display_name,
      description: r.skill.description,
      creator: r.creator || 'You (Vault)',
      runtimeParts: ['Managed Vault'],
      descriptionChars: r.skill.description_chars,
      bodyTokensEst: r.skill.body_tokens_est,
      riskGrade: r.skill.risk_grade,
      findings: [],
      primaryPath: homeBase ? `${homeBase}\\store\\${r.skill.slug}` : null,
      vaultMatchesHash: true,
      alreadyInVault: true,
      overlapWarnings: r.overlap_warnings,
      targetCells,
      hashes: r.skill.vault_hash ? [r.skill.vault_hash] : [],
      copyCount: 1,
      vaultRow: r,
    });
  }

  // 2. Unmanaged local skills ready to adopt
  for (const g of snapshot.adopt_scan.ready) {
    const primary = g.instances[0];
    if (!primary) continue;
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const inst of g.instances) {
      targetCells[inst.target_id] = {
        interactive: false,
        staticLabel: 'local',
        staticTone: 'local',
        localPath: inst.path,
      };
    }
    candidates.push({
      itemKey: `local:${g.slug}`,
      kind: 'local',
      slug: g.slug,
      displayName: primary.display_name,
      description: primary.description,
      creator: primary.creator || 'You (Local)',
      runtimeParts: g.instances.map((i) => i.target_label),
      descriptionChars: primary.description_chars || primary.description.length,
      bodyTokensEst: primary.body_tokens_est,
      riskGrade: primary.risk_grade || 'clean',
      findings: primary.findings ?? [],
      primaryPath: primary.path,
      vaultMatchesHash: false,
      alreadyInVault: g.already_in_vault,
      overlapWarnings: g.overlap_warnings,
      targetCells,
      hashes: g.instances.map((i) => i.hash).filter(Boolean),
      copyCount: g.instances.length,
      localReady: g,
    });
  }

  // 3. Unmanaged divergent local conflicts
  for (const c of snapshot.adopt_scan.conflicts) {
    const primary = c.instances[0];
    if (!primary) continue;
    const targetCells: Record<string, UnifiedTargetCell> = {};
    for (const inst of c.instances) {
      targetCells[inst.target_id] = {
        interactive: false,
        staticLabel: 'conflict',
        staticTone: 'local',
        localPath: inst.path,
      };
    }
    candidates.push({
      itemKey: `local:${c.slug}`,
      kind: 'local_conflict',
      slug: c.slug,
      displayName: primary.display_name,
      description: primary.description,
      creator: primary.creator || 'You (Local)',
      runtimeParts: c.instances.map((i) => i.target_label),
      descriptionChars: primary.description_chars || primary.description.length,
      bodyTokensEst: primary.body_tokens_est,
      riskGrade: primary.risk_grade || 'clean',
      findings: primary.findings ?? [],
      primaryPath: primary.path,
      vaultMatchesHash: false,
      alreadyInVault: false,
      overlapWarnings: c.overlap_warnings,
      targetCells,
      hashes: c.instances.map((i) => i.hash).filter(Boolean),
      copyCount: c.instances.length,
      localConflict: c,
    });
  }

  // 4. Plugin & Built-in skills
  for (const p of snapshot.plugins.skills) {
    const isBuiltin = p.plugin_id === 'antigravity-builtin';
    const targetId = runtimeToTargetId(p.runtime);
    const targetCells: Record<string, UnifiedTargetCell> = {
      [targetId]: {
        interactive: false,
        staticLabel: isBuiltin ? 'built-in' : p.enabled ? 'plugin' : 'disabled',
        staticTone: isBuiltin ? 'builtin' : p.enabled ? 'plugin' : 'disabled',
        localPath: p.skill_dir,
      },
    };
    candidates.push({
      itemKey: `plugin:${p.runtime}:${p.plugin_id}:${p.skill_slug}`,
      kind: isBuiltin ? 'builtin' : 'plugin',
      slug: p.skill_slug,
      displayName: p.display_name,
      description: p.description,
      creator: p.creator || p.plugin_name,
      runtimeParts: [RUNTIME_DISPLAY[p.runtime] ?? p.runtime],
      descriptionChars: p.description_chars,
      bodyTokensEst: p.body_tokens_est,
      riskGrade: p.risk_grade,
      findings: p.findings ?? [],
      primaryPath: p.skill_dir,
      vaultMatchesHash: p.vault_matches_hash,
      alreadyInVault: p.already_in_vault,
      overlapWarnings: [],
      targetCells,
      hashes: p.content_hash ? [p.content_hash] : [],
      copyCount: 1,
      pluginEntry: p,
    });
  }

  // Merge candidates strictly by normalized (slug, creator) so same-slug/different-creator
  // and different-slug/same-creator never collide.
  const mergedBuckets = new Map<string, CandidateRow[]>();
  for (const c of candidates) {
    const key = buildSlugCreatorMergeKey(c.slug, c.creator);
    const list = mergedBuckets.get(key) ?? [];
    list.push(c);
    mergedBuckets.set(key, list);
  }

  return Array.from(mergedBuckets.values()).map((group) =>
    mergeCandidates(group, groupMap, groupHexMap),
  );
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
        'Conflict + Plugin': 1,
        'In Vault + Local': 2,
        'In Vault + Plugin': 3,
        'In Vault': 4,
        'Local + Plugin': 5,
        Local: 6,
        Plugin: 7,
        'Built-in': 8,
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
