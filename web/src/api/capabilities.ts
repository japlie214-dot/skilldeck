// One row per capability (skill or MCP server), one column per agent.
// Answers "what can each of my agents do right now?" from evidence already on disk:
// skill folders map to the agents that read them, plugins and MCP servers to their runtime.
import { normalizeWorkbenchRows, type UnifiedSkillRow } from './grouping.ts';
import type { McpDiscoveryResult, McpServerEntry, TargetInfo, WorkbenchSnapshot } from './types.ts';

export interface AgentDef {
  id: string;
  label: string;
}

/** Display order; agents not listed here are appended by id. */
export const KNOWN_AGENTS: AgentDef[] = [
  { id: 'claude-code', label: 'Claude Code' },
  { id: 'claude-desktop', label: 'Claude Desktop' },
  { id: 'codex', label: 'Codex' },
  { id: 'antigravity', label: 'Antigravity' },
  { id: 'gemini-cli', label: 'Gemini CLI' },
  { id: 'cursor', label: 'Cursor' },
  { id: 'github-copilot', label: 'GitHub Copilot' },
  { id: 'windsurf', label: 'Windsurf' },
  { id: 'opencode', label: 'OpenCode' },
];

/** Harness / runtime ids from adapters, plugins and MCP configs → canonical agent id. */
export function agentIdOf(harnessOrRuntime: string): string {
  switch (harnessOrRuntime) {
    case 'claude-code':
    case 'claude-desktop-code': // Desktop's Code tab runs Claude Code and reads ~/.claude/skills
      return 'claude-code';
    case 'antigravity':
    case 'antigravity-cli':
    case 'antigravity-ide':
      return 'antigravity';
    case 'copilot':
      return 'github-copilot';
    default:
      return harnessOrRuntime;
  }
}

export type CellState = 'yes' | 'off' | 'differs';
export type CapabilityStatus = 'ok' | 'risk' | 'drift' | 'broken';

export interface CapabilityLocation {
  agentId: string;
  /** One-line "where": a folder path, `plugin name vX`, or an MCP launch line. */
  detail: string;
  enabled: boolean;
}

export interface CapabilityRow {
  key: string;
  kind: 'skill' | 'mcp';
  name: string;
  description: string;
  creator: string;
  status: CapabilityStatus;
  /** Plain-language reason for a non-ok status. */
  attention: string | null;
  cells: Record<string, CellState>;
  locations: CapabilityLocation[];
  skill?: UnifiedSkillRow;
  mcp?: McpServerEntry[];
}

export interface CapabilityModel {
  agents: AgentDef[];
  rows: CapabilityRow[];
}

/** Which agents read a skill folder target: its own harnesses plus targets that also read it. */
function folderReaders(targets: TargetInfo[], targetId: string): string[] {
  const out = new Set<string>();
  for (const t of targets) {
    if (t.def.id === targetId || (t.def.also_reads_targets ?? []).includes(targetId)) {
      for (const h of t.def.harnesses) out.add(agentIdOf(h));
    }
  }
  return [...out];
}

function mergeCell(prev: CellState | undefined, next: CellState): CellState {
  if (prev === 'differs' || next === 'differs') return 'differs';
  if (prev === 'yes' || next === 'yes') return 'yes';
  return 'off';
}

function skillRow(row: UnifiedSkillRow, targets: TargetInfo[]): CapabilityRow {
  const locations: CapabilityLocation[] = [];
  for (const c of row.copies) {
    const agents =
      c.kind === 'local' ? folderReaders(targets, c.targetId) : [agentIdOf(c.runtime)];
    const detail =
      c.kind === 'local'
        ? c.path
        : c.kind === 'builtin'
          ? 'built-in'
          : `plugin ${c.pluginName ?? c.qualifier}${c.version ? ` v${c.version}` : ''}`;
    for (const agentId of agents) locations.push({ agentId, detail, enabled: c.enabled });
  }
  const drift = row.hasHashDivergence || row.hasVersionDrift;
  const cells: Record<string, CellState> = {};
  for (const l of locations) {
    cells[l.agentId] = mergeCell(cells[l.agentId], l.enabled ? (drift ? 'differs' : 'yes') : 'off');
  }
  const risky = row.riskGrade === 'high' || row.riskGrade === 'critical';
  const status: CapabilityStatus = risky ? 'risk' : drift ? 'drift' : 'ok';
  const topFinding = row.findings[0];
  const attention = risky
    ? `Risk: ${topFinding?.message ?? `${row.riskGrade} findings`}. Review before trusting.`
    : drift
      ? row.hasHashDivergence
        ? 'Copies differ between agents.'
        : 'Agents have different versions.'
      : null;
  return {
    key: `skill:${row.itemKey}`,
    kind: 'skill',
    name: row.displayName || row.slug,
    description: row.description,
    creator: row.creator,
    status,
    attention,
    cells,
    locations,
    skill: row,
  };
}

function launchLine(e: McpServerEntry): string {
  if (e.command) return [e.command, ...e.args].join(' ');
  return e.url ?? '';
}

function baseName(cmd: string): string {
  return cmd.split(/[\\/]/).pop() ?? cmd;
}

function mcpRows(entries: McpServerEntry[]): CapabilityRow[] {
  const groups = new Map<string, McpServerEntry[]>();
  for (const e of entries) {
    const k = e.name.toLowerCase();
    groups.set(k, [...(groups.get(k) ?? []), e]);
  }
  return [...groups.entries()].map(([k, list]) => {
    const differs = new Set(list.map(launchLine)).size > 1;
    const broken = list.some((e) => e.command_found === false);
    const cells: Record<string, CellState> = {};
    const locations: CapabilityLocation[] = list.map((e) => ({
      agentId: agentIdOf(e.runtime),
      detail: launchLine(e),
      enabled: e.enabled,
    }));
    for (const l of locations) {
      cells[l.agentId] = mergeCell(cells[l.agentId], l.enabled ? (differs ? 'differs' : 'yes') : 'off');
    }
    const first = list[0];
    const description = first.command
      ? `${first.transport} · ${baseName(first.command)}`
      : `${first.transport} · ${first.url ?? ''}`;
    const scopes = new Set(list.map((e) => e.scope));
    const creator = scopes.has('extension')
      ? 'Desktop extension'
      : scopes.has('project')
        ? 'Project config'
        : 'Agent config';
    return {
      key: `mcp:${k}`,
      kind: 'mcp' as const,
      name: first.name,
      description,
      creator,
      status: broken ? 'broken' : differs ? 'drift' : 'ok',
      attention: broken
        ? 'A launch command points to a file that no longer exists.'
        : differs
          ? 'Each agent launches it differently.'
          : null,
      cells,
      locations,
      mcp: list,
    };
  });
}

function detectedAgents(
  snapshot: WorkbenchSnapshot | null,
  mcp: McpDiscoveryResult | null,
  rows: CapabilityRow[],
): AgentDef[] {
  const ids = new Set<string>();
  // A detected folder only proves an agent exists when it is that agent's own folder. Shared
  // folders like ~/.agents/skills exist without Cursor or Gemini CLI being installed.
  for (const t of snapshot?.targets ?? []) {
    const readers = new Set(t.def.harnesses.map(agentIdOf));
    if (t.detected && readers.size === 1) ids.add([...readers][0]);
  }
  for (const p of snapshot?.plugins?.skills ?? []) ids.add(agentIdOf(p.runtime));
  for (const e of mcp?.servers ?? []) ids.add(agentIdOf(e.runtime));
  // Only keep agents that are known or actually hold a capability (drops unrelated
  // harness ids such as `amp` that are merely listed as readers of a shared folder).
  const used = new Set(rows.flatMap((r) => Object.keys(r.cells)));
  const known = KNOWN_AGENTS.filter((a) => ids.has(a.id));
  const extra = [...ids]
    .filter((id) => !KNOWN_AGENTS.some((a) => a.id === id) && used.has(id))
    .sort()
    .map((id) => ({ id, label: id }));
  return [...known, ...extra];
}

const STATUS_RANK: Record<CapabilityStatus, number> = { risk: 0, broken: 1, drift: 2, ok: 3 };

export function needsAttention(row: CapabilityRow): boolean {
  return row.status !== 'ok';
}

export function buildCapabilities(
  snapshot: WorkbenchSnapshot | null,
  mcp: McpDiscoveryResult | null,
): CapabilityModel {
  const targets = snapshot?.targets ?? [];
  const rows = [
    ...normalizeWorkbenchRows(snapshot).map((r) => skillRow(r, targets)),
    ...mcpRows(mcp?.servers ?? []),
  ].sort(
    (a, b) =>
      a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }) ||
      a.kind.localeCompare(b.kind),
  );
  const agents = detectedAgents(snapshot, mcp, rows);
  // Cells for agents that are not shown (not detected) are dropped so counts stay honest.
  const shown = new Set(agents.map((a) => a.id));
  for (const r of rows) {
    for (const id of Object.keys(r.cells)) if (!shown.has(id)) delete r.cells[id];
  }
  return { agents, rows };
}

export function compareByAttention(a: CapabilityRow, b: CapabilityRow): number {
  return STATUS_RANK[a.status] - STATUS_RANK[b.status];
}
