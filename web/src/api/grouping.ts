import type {
  IndependentSkillEntry,
  PluginBundleEntry,
  McpDiscoveryResult,
  McpServerEntry,
  PluginSkillEntry,
  RiskGrade,
  SecurityFinding,
  SkillGroupRecord,
  WorkbenchSnapshot,
} from './types';

export type GroupByMode =
  | 'custom'
  | 'plugin'
  | 'marketplace'
  | 'creator'
  | 'origin'
  | 'runtime'
  | 'risk'
  | 'none';

export type SkillOriginKind = 'local' | 'plugin' | 'builtin' | 'mcp';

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
  Independent: '#f59e0b',
  'Independent + Plugin': '#06b6d4',
  Plugin: '#3b82f6',
  'Built-in': '#8b5cf6',
  'MCP server': '#14b8a6',
};

const RISK_HEX: Record<string, string> = {
  clean: '#10b981',
  low: '#06b6d4',
  medium: '#f59e0b',
  high: '#f97316',
  critical: '#ef4444',
  'not scanned': '#94a3b8',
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
  return Math.sqrt(
    (2 + rMean / 256) * dr * dr + 4 * dg * dg + (2 + (255 - rMean) / 256) * db * db,
  );
}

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
  staticLabel: string;
  staticTone: 'local' | 'plugin' | 'disabled' | 'builtin';
  versionTag?: string | null;
  localPath?: string;
}

export interface SkillSourceCopy {
  kind: SkillOriginKind;
  runtime: string;
  targetId: string;
  qualifier: string;
  version: string | null;
  hash: string;
  path: string;
  modifiedAt: string | null;
  enabled: boolean;
  marketplace?: string | null;
  repository?: string | null;
  license?: string | null;
  compatibility?: string | null;
  pluginId?: string;
  pluginName?: string;
  pluginRoot?: string;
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
  declaredVersion: string | null;
  copyCount: number;
  hasVersionDrift: boolean;
  hasHashDivergence: boolean;
  pluginGroupName: string | null;
  /** The marketplace (catalog) the plugin copy was installed from, if any. */
  marketplace: string | null;
  pluginBundles: PluginBundleEntry[];
  customGroup: string | null;
  customColorHex: string | null;
  descriptionChars: number;
  bodyTokensEst: number;
  riskGrade: RiskGrade;
  findings: SecurityFinding[];
  primaryPath: string | null;
  overlapWarnings: string[];
  targetCells: Record<string, UnifiedTargetCell>;
  copies: SkillSourceCopy[];
  independentEntries: IndependentSkillEntry[];
  pluginEntries: PluginSkillEntry[];
  /** Set only for MCP server rows: every registration of this server across agents. */
  mcpEntries?: McpServerEntry[];
}

export const RUNTIME_DISPLAY: Record<string, string> = {
  'claude-desktop': 'Claude Desktop',
  'claude-code': 'Claude Code',
  antigravity: 'Antigravity',
  codex: 'Codex CLI',
  cursor: 'Cursor',
  'gemini-cli': 'Gemini CLI',
  'github-copilot': 'GitHub Copilot',
};

const ORIGIN_PRIORITY: Record<SkillOriginKind, number> = {
  local: 0,
  plugin: 1,
  builtin: 2,
  mcp: 3,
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
  if (runtime === 'codex') return 'universal_agents';
  if (runtime === 'gemini-cli') return 'gemini_cli';
  if (runtime === 'github-copilot') return 'copilot';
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
  if (staticTonePriority(incoming.staticTone) > staticTonePriority(existing.staticTone)) {
    targetMap[targetId] = { ...incoming };
  }
}

function formatMergedOriginLabel(origins: SkillOriginKind[]): string {
  const hasLocal = origins.includes('local');
  const hasPlugin = origins.includes('plugin');
  const hasBuiltin = origins.includes('builtin');

  if (hasLocal && (hasPlugin || hasBuiltin)) return 'Independent + Plugin';
  if (hasLocal) return 'Independent';
  if (hasPlugin) return 'Plugin';
  if (origins.includes('mcp')) return 'MCP server';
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
  primaryPath: string;
  targetCells: Record<string, UnifiedTargetCell>;
  copy: SkillSourceCopy;
  independentEntry?: IndependentSkillEntry;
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
  bundleMap: Map<string, PluginBundleEntry>,
  overlapMap: Map<string, string[]>,
): UnifiedSkillRow {
  const sorted = [...candidates].sort(
    (a, b) => candidatePriority(a) - candidatePriority(b) || a.itemKey.localeCompare(b.itemKey),
  );
  const lead = sorted[0];

  const sourceKeys: string[] = [];
  const originSet = new Set<SkillOriginKind>();
  const runtimeSet = new Set<string>();
  const hashSet = new Set<string>();
  const versionSet = new Set<string>();
  const findingSeen = new Set<string>();
  const findings: SecurityFinding[] = [];
  const targetCells: Record<string, UnifiedTargetCell> = {};
  const copies: SkillSourceCopy[] = [];
  const independentEntries: IndependentSkillEntry[] = [];
  const pluginEntries: PluginSkillEntry[] = [];
  const pluginBundles: PluginBundleEntry[] = [];
  const seenBundleKeys = new Set<string>();

  let maxRisk: RiskGrade = lead.riskGrade;

  for (const c of sorted) {
    if (!sourceKeys.includes(c.itemKey)) sourceKeys.push(c.itemKey);
    originSet.add(c.kind);
    for (const rt of c.runtimeParts) {
      if (rt) runtimeSet.add(rt);
    }
    if (c.copy.hash) hashSet.add(c.copy.hash);
    if (c.copy.version) versionSet.add(c.copy.version);
    copies.push(c.copy);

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
    if (c.independentEntry) independentEntries.push(c.independentEntry);
    if (c.pluginEntry) {
      pluginEntries.push(c.pluginEntry);
      const bk = `${c.pluginEntry.runtime}:${c.pluginEntry.plugin_id}`;
      const bundle = bundleMap.get(bk);
      if (bundle && !seenBundleKeys.has(bk)) {
        seenBundleKeys.add(bk);
        pluginBundles.push(bundle);
      }
    }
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
      : primaryKind === 'local' && sorted.every((c) => c.kind === 'local')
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

  const versions = Array.from(versionSet);
  const hasVersionDrift = versions.length > 1;
  const hasHashDivergence = !hasVersionDrift && hashSet.size > 1;
  const declaredVersion =
    versions.length === 1 ? versions[0] : versions.length > 1 ? versions.join(' / ') : null;

  const pluginGroupName =
    pluginEntries.length > 0 ? pluginEntries[0].plugin_name : null;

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
    declaredVersion,
    copyCount: copies.length,
    hasVersionDrift,
    hasHashDivergence,
    pluginGroupName,
    marketplace: pluginEntries.find((e) => e.marketplace)?.marketplace ?? null,
    pluginBundles,
    customGroup: grp?.group_name ?? null,
    customColorHex: grp
      ? groupHexMap.get(grp.group_name) ?? resolveHexColor(grp.color_key, grp.group_name)
      : null,
    descriptionChars: lead.descriptionChars,
    bodyTokensEst: lead.bodyTokensEst,
    riskGrade: maxRisk,
    findings,
    primaryPath: lead.primaryPath,
    overlapWarnings: overlapMap.get(lead.slug) ?? [],
    targetCells,
    copies,
    independentEntries,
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

  const bundleMap = new Map<string, PluginBundleEntry>();
  for (const b of snapshot.plugins?.bundles ?? []) {
    bundleMap.set(b.key, b);
  }

  const overlapMap = new Map<string, string[]>();
  for (const ov of snapshot.trigger_overlaps ?? []) {
    const pct = Math.round(ov.similarity * 100);
    const listA = overlapMap.get(ov.skill_a) ?? [];
    listA.push(`Overlaps with ${ov.skill_b} (${pct}%)`);
    overlapMap.set(ov.skill_a, listA);
    const listB = overlapMap.get(ov.skill_b) ?? [];
    listB.push(`Overlaps with ${ov.skill_a} (${pct}%)`);
    overlapMap.set(ov.skill_b, listB);
  }

  const candidates: CandidateRow[] = [];

  // 1. Independent standalone skills across harnesses
  for (const ind of snapshot.independent?.skills ?? []) {
    const targetCells: Record<string, UnifiedTargetCell> = {
      [ind.target_id]: {
        staticLabel: ind.declared_version ? `v${ind.declared_version}` : 'local',
        staticTone: 'local',
        versionTag: ind.declared_version,
        localPath: ind.path,
      },
    };
    candidates.push({
      itemKey: `local:${ind.target_id}:${ind.slug}`,
      kind: 'local',
      slug: ind.slug,
      displayName: ind.display_name,
      description: ind.description,
      creator: ind.creator || 'You (Local)',
      runtimeParts: [ind.target_label],
      descriptionChars: ind.description_chars || ind.description.length,
      bodyTokensEst: ind.body_tokens_est,
      riskGrade: ind.risk_grade || 'clean',
      findings: ind.findings ?? [],
      primaryPath: ind.path,
      targetCells,
      copy: {
        kind: 'local',
        runtime: ind.target_label,
        targetId: ind.target_id,
        qualifier: ind.target_label,
        version: ind.declared_version ?? null,
        hash: ind.content_hash,
        path: ind.path,
        modifiedAt: ind.modified_at ?? null,
        enabled: true,
      },
      independentEntry: ind,
    });
  }

  // 2. Plugin & Built-in skills across harnesses
  for (const p of snapshot.plugins?.skills ?? []) {
    const isBuiltin = p.plugin_id === 'antigravity-builtin';
    const targetId = runtimeToTargetId(p.runtime);
    const version = p.declared_version ?? p.plugin_version ?? null;
    const tone: UnifiedTargetCell['staticTone'] = isBuiltin
      ? 'builtin'
      : p.enabled
        ? 'plugin'
        : 'disabled';
    const staticLabel = isBuiltin
      ? 'built-in'
      : !p.enabled
        ? 'disabled'
        : version
          ? `v${version}`
          : 'plugin';

    const targetCells: Record<string, UnifiedTargetCell> = {
      [targetId]: {
        staticLabel,
        staticTone: tone,
        versionTag: version,
        localPath: p.skill_dir,
      },
    };
    const qualifier = p.plugin_id.includes('@')
      ? p.plugin_id.split('@')[1]?.trim() ?? p.plugin_name
      : p.plugin_name;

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
      targetCells,
      copy: {
        kind: isBuiltin ? 'builtin' : 'plugin',
        runtime: p.runtime,
        targetId,
        qualifier,
        version,
        hash: p.content_hash,
        path: p.skill_dir,
        modifiedAt: p.modified_at ?? null,
        enabled: p.enabled,
        marketplace: p.marketplace,
        repository: p.repository,
        license: p.license,
        compatibility: p.compatibility,
        pluginId: p.plugin_id,
        pluginName: p.plugin_name,
        pluginRoot: p.plugin_root,
      },
      pluginEntry: p,
    });
  }

  // Merge strictly by normalized (slug, creator)
  const mergedBuckets = new Map<string, CandidateRow[]>();
  for (const c of candidates) {
    const key = buildSlugCreatorMergeKey(c.slug, c.creator);
    const list = mergedBuckets.get(key) ?? [];
    list.push(c);
    mergedBuckets.set(key, list);
  }

  return Array.from(mergedBuckets.values())
    .map((group) => mergeCandidates(group, groupMap, groupHexMap, bundleMap, overlapMap))
    .sort(compareUnifiedRowsAlpha);
}

function mcpLaunchLine(e: McpServerEntry): string {
  return e.command ? [e.command, ...e.args].join(' ') : (e.url ?? '');
}

/**
 * MCP servers as first-class inventory rows: one row per server name across every agent,
 * so grouping, custom groups, filters and badges work exactly as they do for skills.
 * `hasHashDivergence` means the agents launch it differently (different command or args).
 */
export function mcpToUnifiedRows(
  mcp: McpDiscoveryResult | null,
  groups: SkillGroupRecord[] = [],
): UnifiedSkillRow[] {
  const byName = new Map<string, McpServerEntry[]>();
  for (const e of mcp?.servers ?? []) {
    const k = e.name.toLowerCase();
    byName.set(k, [...(byName.get(k) ?? []), e]);
  }
  const groupMap = new Map(groups.map((g) => [g.item_key, g]));
  return [...byName.entries()]
    .map(([k, list]) => {
      const first = list[0];
      const itemKey = `mcp:${k}`;
      const grp = groupMap.get(itemKey);
      const launches = new Set(list.map(mcpLaunchLine));
      const versions = [...new Set(list.map((e) => e.version).filter((v): v is string => Boolean(v)))];
      const runtimeLabels = [...new Set(list.map((e) => e.runtime_label))];
      const baseName = first.command ? (first.command.split(/[\\/]/).pop() ?? first.command) : (first.url ?? '');
      const scopes = new Set(list.map((e) => e.scope));
      const row: UnifiedSkillRow = {
        itemKey,
        sourceKeys: [itemKey],
        kind: 'mcp',
        origins: ['mcp'],
        originLabel: 'MCP server',
        slug: first.name,
        displayName: first.name,
        description: `${first.transport} server · ${baseName}`,
        creator: scopes.has('extension') ? 'Desktop extension' : scopes.has('project') ? 'Project config' : 'Agent config',
        runtimeLabel: runtimeLabels.join(', '),
        declaredVersion: versions.length === 1 ? versions[0] : versions.length > 1 ? versions.join(' / ') : null,
        copyCount: list.length,
        hasVersionDrift: versions.length > 1,
        hasHashDivergence: launches.size > 1,
        pluginGroupName: null,
        marketplace: null,
        pluginBundles: [],
        customGroup: grp?.group_name ?? null,
        customColorHex: grp ? resolveHexColor(grp.color_key, grp.group_name) : null,
        descriptionChars: 0,
        bodyTokensEst: 0,
        riskGrade: 'clean',
        findings: [],
        primaryPath: null,
        overlapWarnings: [],
        targetCells: {},
        copies: [],
        independentEntries: [],
        pluginEntries: [],
        mcpEntries: list,
      };
      return row;
    })
    .sort(compareUnifiedRowsAlpha);
}

export function compareUnifiedRowsAlpha(a: UnifiedSkillRow, b: UnifiedSkillRow): number {
  return (
    a.slug.localeCompare(b.slug, undefined, { sensitivity: 'base' }) ||
    a.creator.localeCompare(b.creator, undefined, { sensitivity: 'base' })
  );
}

export interface SkillGroupBucket {
  key: string;
  label: string;
  colorHex: string | null;
  pluginBundle?: PluginBundleEntry;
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
  if (mode === 'plugin' && label === 'Independent Skills') return '#f59e0b';
  if (mode === 'plugin' && label === 'MCP servers') return ORIGIN_HEX['MCP server'];
  if (mode === 'marketplace' && NON_MARKETPLACE_ORDER.includes(label)) return null;
  if (mode === 'origin') return ORIGIN_HEX[label] ?? hashPaletteHex(label);
  if (mode === 'risk') return RISK_HEX[label] ?? hashPaletteHex(label);
  return CONTRAST_CANDIDATES[fallbackIndex % CONTRAST_CANDIDATES.length];
}

/** Buckets that are not a marketplace, listed after every real marketplace in this order. */
export const NON_MARKETPLACE_ORDER = ['Plugins without a marketplace', 'Built-in', 'Independent Skills', 'MCP servers'];

export function marketplaceGroupKey(r: UnifiedSkillRow): string {
  if (r.marketplace) return r.marketplace;
  if (r.kind === 'mcp') return 'MCP servers';
  if (r.origins.includes('plugin')) return 'Plugins without a marketplace';
  if (r.origins.includes('builtin')) return 'Built-in';
  return 'Independent Skills';
}

export function groupUnifiedRows(rows: UnifiedSkillRow[], mode: GroupByMode): SkillGroupBucket[] {
  if (mode === 'none') {
    return [
      {
        key: '__all__',
        label: 'All skills',
        colorHex: null,
        rows: [...rows].sort(compareUnifiedRowsAlpha),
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
      case 'plugin':
        key = r.pluginGroupName || (r.kind === 'mcp' ? 'MCP servers' : 'Independent Skills');
        break;
      case 'marketplace':
        key = marketplaceGroupKey(r);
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
        // MCP servers are not scanned; never file them under a grade they were not given.
        key = r.kind === 'mcp' ? 'not scanned' : r.riskGrade;
        break;
    }
    const list = buckets.get(key) ?? [];
    list.push(r);
    buckets.set(key, list);
  }

  const entries = Array.from(buckets.entries());
  entries.sort(([aKey], [bKey]) => {
    if (aKey === 'Ungrouped') return 1;
    if (bKey === 'Ungrouped') return -1;
    if (mode === 'plugin') {
      if (aKey === 'MCP servers') return 1;
      if (bKey === 'MCP servers') return -1;
      if (aKey === 'Independent Skills') return 1;
      if (bKey === 'Independent Skills') return -1;
      if (aKey === 'antigravity-builtin') return 1;
      if (bKey === 'antigravity-builtin') return -1;
      return aKey.localeCompare(bKey, undefined, { sensitivity: 'base' });
    }
    if (mode === 'marketplace') {
      const rank = (k: string) => NON_MARKETPLACE_ORDER.indexOf(k);
      if (rank(aKey) !== rank(bKey)) return rank(aKey) - rank(bKey);
      return aKey.localeCompare(bKey, undefined, { sensitivity: 'base' });
    }
    if (mode === 'risk') {
      const order: Record<string, number> = {
        critical: 0,
        high: 1,
        medium: 2,
        low: 3,
        clean: 4,
        'not scanned': 5,
      };
      return (order[aKey] ?? 9) - (order[bKey] ?? 9);
    }
    if (mode === 'origin') {
      const order: Record<string, number> = {
        'Independent + Plugin': 0,
        Independent: 1,
        Plugin: 2,
        'Built-in': 3,
        'MCP server': 4,
      };
      return (order[aKey] ?? 9) - (order[bKey] ?? 9);
    }
    return aKey.localeCompare(bKey, undefined, { sensitivity: 'base' });
  });

  return entries.map(([label, list], idx) => {
    const bundle =
      mode === 'plugin'
        ? list.flatMap((r) => r.pluginBundles).find((b) => b.plugin_name === label)
        : undefined;
    return {
      key: label,
      label,
      colorHex: colorForBucket(mode, label, list, idx),
      pluginBundle: bundle,
      rows: [...list].sort(compareUnifiedRowsAlpha),
    };
  });
}

export function runtimeToCliHarnessId(runtime: string, pluginId?: string): string | null {
  if (pluginId === 'antigravity-builtin' || runtime === 'antigravity-builtin') {
    return null;
  }
  switch (runtime) {
    case 'claude-code':
      return 'claude-code';
    case 'codex':
      return 'codex';
    case 'antigravity':
      return 'antigravity-cli';
    case 'gemini-cli':
      return 'gemini-cli';
    case 'github-copilot':
      return 'github-copilot';
    default:
      return null;
  }
}
