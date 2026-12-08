// Maps inventory rows (skills and MCP servers) onto agent columns, so the table answers
// "what can each of my agents do right now?" from evidence already on disk:
// a skill folder counts for every agent that reads it; plugins and MCP servers for their runtime.
import type { UnifiedSkillRow, UnifiedTargetCell } from './grouping.ts';
import type { McpDiscoveryResult, McpServerEntry, McpUpdateStatus, McpUpdatesResult, TargetInfo } from './types.ts';

/** Puts each registration's update-check status on its entry; the installed version becomes its version. */
export function withMcpStatus(mcp: McpDiscoveryResult | null, updates: McpUpdatesResult | null): McpDiscoveryResult | null {
  if (!mcp || !updates) return mcp;
  const key = (r: { runtime: string; name: string; scope: string }) => `${r.runtime}\u0000${r.name}\u0000${r.scope}`;
  const byKey = new Map(updates.servers.map((s) => [key(s), s]));
  return {
    ...mcp,
    servers: mcp.servers.map((e) => {
      const status = byKey.get(key(e));
      return status ? { ...e, status, version: status.installed_version ?? e.version } : e;
    }),
  };
}

/** True when uvx / npx fetch the newest release on every start (nothing pinned). */
function selfUpdating(s: McpUpdateStatus): boolean {
  return (s.installer === 'uvx' || s.installer === 'npx') && !s.installed_version;
}

/** What an MCP cell says: won't start, its version, "latest" for uvx/npx, else the transport. */
export function mcpCell(e: McpServerEntry): UnifiedTargetCell {
  const launch = e.command ? [e.command, ...e.args].join(' ') : (e.url ?? '');
  const s = e.status;
  if (!e.enabled) return { staticLabel: 'disabled', staticTone: 'disabled', versionTag: e.version, localPath: launch };
  if (s?.installer === 'orphan') {
    // No installer owns the file, so Skilldeck doesn't run it; it's flagged instead.
    return { staticLabel: 'orphaned', staticTone: 'broken', versionTag: e.version, localPath: launch, note: s.note ?? undefined };
  }
  if (s?.health === 'fails') {
    return {
      staticLabel: "won't start",
      staticTone: 'broken',
      versionTag: e.version,
      localPath: launch,
      note: s.health_detail ?? undefined,
    };
  }
  const label = e.version ? `v${e.version}` : s && selfUpdating(s) ? 'latest' : e.transport;
  const note =
    s?.update_available && s.latest_version
      ? `${s.latest_version} is out.`
      : (s?.note ?? undefined);
  return { staticLabel: label, staticTone: 'plugin', versionTag: e.version, localPath: launch, note };
}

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

function readersOf(t: TargetInfo): Set<string> {
  return new Set(t.def.harnesses.map(agentIdOf));
}

/** Agents that read a skill folder target: its own harnesses plus targets that also read it. */
export function folderReaders(targets: TargetInfo[], targetId: string): string[] {
  const out = new Set<string>();
  for (const t of targets) {
    if (t.def.id === targetId || (t.def.also_reads_targets ?? []).includes(targetId)) {
      for (const a of readersOf(t)) out.add(a);
    }
  }
  return [...out];
}

/** The folder that belongs to one agent alone (e.g. ~/.claude/skills for Claude Code). */
export function agentHomeTarget(targets: TargetInfo[], agentId: string): TargetInfo | null {
  return (
    targets.find((t) => {
      const r = readersOf(t);
      return r.size === 1 && r.has(agentId);
    }) ?? null
  );
}

/** Every skill folder an agent reads, for the column tooltip. */
export function agentFolders(targets: TargetInfo[], agentId: string): string[] {
  const ids = new Set<string>();
  for (const t of targets) {
    if (!readersOf(t).has(agentId)) continue;
    ids.add(t.def.id);
    for (const extra of t.def.also_reads_targets ?? []) ids.add(extra);
  }
  return targets.filter((t) => ids.has(t.def.id)).map((t) => t.def.global_dir);
}

export interface AgentCell extends UnifiedTargetCell {
  /** How many copies / registrations this agent has of the row (2+ means duplicates). */
  count: number;
  /** Set when the agent gets this through another agent's install, e.g. Desktop's Code tab. */
  via?: string;
}

/** Claude Desktop's Code tab runs Claude Code on the same ~/.claude: same skills and plugins. */
export const DESKTOP_CODE_TAB = 'Code tab';

const TONE_RANK: Record<UnifiedTargetCell['staticTone'], number> = {
  local: 0,
  plugin: 1,
  builtin: 2,
  disabled: 3,
  broken: 4,
};

function putCell(cells: Record<string, AgentCell>, agentId: string, cell: UnifiedTargetCell, via?: string) {
  const prev = cells[agentId];
  if (!prev) {
    cells[agentId] = { ...cell, count: 1, ...(via ? { via } : {}) };
    return;
  }
  // What an agent sees through another agent's install is not a copy of its own: it never adds
  // to the count (duplicates show in the owning agent's column), and its own copy replaces it.
  if (via) return;
  if (prev.via) {
    cells[agentId] = { ...cell, count: 1 };
    return;
  }
  // Keep the most "live" copy as the label (an enabled copy beats a disabled one).
  const keep = TONE_RANK[cell.staticTone] < TONE_RANK[prev.staticTone] ? cell : prev;
  cells[agentId] = { ...keep, count: prev.count + 1 };
}

/** Per-agent cells for one row: version label, tone, path tooltip, and duplicate count. */
export function agentCellsForRow(row: UnifiedSkillRow, targets: TargetInfo[]): Record<string, AgentCell> {
  const cells: Record<string, AgentCell> = {};
  if (row.mcpEntries) {
    for (const e of row.mcpEntries) {
      putCell(cells, agentIdOf(e.runtime), mcpCell(e));
    }
    return cells;
  }
  for (const c of row.copies) {
    const agents = c.kind === 'local' ? folderReaders(targets, c.targetId) : [agentIdOf(c.runtime)];
    const cell: UnifiedTargetCell =
      c.kind === 'builtin'
        ? { staticLabel: 'built-in', staticTone: 'builtin', versionTag: c.version, localPath: c.path }
        : !c.enabled
          ? { staticLabel: 'disabled', staticTone: 'disabled', versionTag: c.version, localPath: c.path }
          : {
              staticLabel: c.version ? `v${c.version}` : c.kind === 'local' ? 'local' : 'plugin',
              staticTone: c.kind === 'local' ? 'local' : 'plugin',
              versionTag: c.version,
              localPath: c.path,
            };
    for (const a of agents) putCell(cells, a, cell);
    // What Claude Code has from ~/.claude, Desktop's Code tab has too.
    const viaCodeTab =
      c.kind === 'local'
        ? targets.some(
            (t) =>
              t.def.harnesses.includes('claude-desktop-code') &&
              (t.def.id === c.targetId || (t.def.also_reads_targets ?? []).includes(c.targetId)),
          )
        : c.runtime === 'claude-code';
    if (viaCodeTab) putCell(cells, 'claude-desktop', cell, DESKTOP_CODE_TAB);
  }
  return cells;
}

/**
 * Agent columns: an agent is shown when its own folder exists or something is registered for it.
 * A shared folder such as ~/.agents/skills does not prove Cursor or OpenCode is installed.
 */
export function detectAgents(
  targets: TargetInfo[],
  rowCells: Array<Record<string, AgentCell>>,
  showAll = false,
): AgentDef[] {
  if (showAll) return KNOWN_AGENTS;
  const ids = new Set<string>();
  for (const t of targets) {
    const r = readersOf(t);
    if (t.detected && r.size === 1) ids.add([...r][0]);
  }
  for (const cells of rowCells) {
    for (const [id, cell] of Object.entries(cells)) {
      // A local copy in a shared folder lists every possible reader; only count real installs.
      // Seeing something through Desktop's Code tab doesn't prove Desktop is installed either.
      if (cell.staticTone !== 'local' && !cell.via) ids.add(id);
    }
  }
  const known = KNOWN_AGENTS.filter((a) => ids.has(a.id));
  const extra = [...ids]
    .filter((id) => !KNOWN_AGENTS.some((a) => a.id === id))
    .sort()
    .map((id) => ({ id, label: id }));
  return [...known, ...extra];
}
