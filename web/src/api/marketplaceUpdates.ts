import { RUNTIME_DISPLAY, type UnifiedSkillRow } from './grouping.ts';
import type { MarketplaceUpdateStatus, MarketplaceUpdatesResult, PluginUpdateStatus } from './types.ts';

export interface RowUpdate {
  marketplace: MarketplaceUpdateStatus;
  plugin: PluginUpdateStatus;
}

/** The marketplace a plugin copy came from, as the update check reports it (Claude Code only today). */
export function marketplaceStatus(
  updates: MarketplaceUpdatesResult | null,
  name: string | null,
): MarketplaceUpdateStatus | null {
  if (!updates || !name) return null;
  return updates.marketplaces.find((m) => m.name === name) ?? null;
}

/** Update status for every installed plugin copy behind this row that the check knows about. */
export function rowUpdates(row: UnifiedSkillRow, updates: MarketplaceUpdatesResult | null): RowUpdate[] {
  if (!updates) return [];
  const out: RowUpdate[] = [];
  const seen = new Set<string>();
  for (const e of row.pluginEntries) {
    if (seen.has(e.plugin_id)) continue;
    // Claude Code and Codex record the marketplace; Antigravity plugins don't, so match by name.
    const candidates = updates.marketplaces.filter(
      (x) => x.harness_id === e.runtime && (e.marketplace ? x.name === e.marketplace : e.runtime === 'antigravity'),
    );
    for (const m of candidates) {
      const p = m.plugins.find((x) => x.plugin_id === e.plugin_id || (!e.marketplace && x.plugin_id === `${e.plugin_id}@${m.name}`));
      if (p) {
        seen.add(e.plugin_id);
        out.push({ marketplace: m, plugin: p });
        break;
      }
    }
  }
  return out;
}

/** "3h ago" style age for the last remote check. */
export function checkedAgo(iso: string | null, now = Date.now()): string | null {
  if (!iso) return null;
  const mins = Math.max(0, Math.round((now - Date.parse(iso)) / 60000));
  if (Number.isNaN(mins)) return null;
  if (mins < 1) return 'just now';
  if (mins < 60) return `${mins}m ago`;
  const h = Math.round(mins / 60);
  return h < 24 ? `${h}h ago` : `${Math.round(h / 24)}d ago`;
}

export interface MarketplaceSummary {
  text: string;
  tone: 'update' | 'ok' | 'unknown';
}

/** One honest line for a marketplace: "Up to date" only when every check actually confirmed it. */
export function marketplaceSummary(m: MarketplaceUpdateStatus): MarketplaceSummary {
  const pending = m.plugins.filter((p) => p.update_available === true).length;
  if (pending) return { text: `${pending} plugin update${pending === 1 ? '' : 's'}`, tone: 'update' };
  if (m.catalog_behind === true) return { text: 'Catalog has new commits', tone: 'update' };
  const unknownPlugin = m.plugins.find((p) => p.update_available === null);
  const catalogKnown = m.catalog_behind === false || m.source_kind === 'directory';
  if (catalogKnown && !unknownPlugin) {
    return { text: m.source_kind === 'directory' ? (m.note ?? 'Up to date') : 'Up to date', tone: 'ok' };
  }
  return {
    text: m.note ?? unknownPlugin?.note ?? "Can't tell if there are updates",
    tone: 'unknown',
  };
}

/**
 * Who an update reaches. A Claude Code plugin lives in ~/.claude, which Claude Desktop's Code tab
 * shares; every other copy of the same skill (another agent's folder or plugin) is left alone.
 */
export function updateReach(row: UnifiedSkillRow, u: RowUpdate): { reaches: string[]; untouched: string[] } {
  const reaches =
    u.marketplace.harness_id === 'claude-code'
      ? ['Claude Code', "Claude Desktop's Code tab"]
      : u.marketplace.harness_id === 'codex'
        ? ['Codex']
        : [RUNTIME_DISPLAY[u.marketplace.harness_id] ?? u.marketplace.harness_id];
  const untouched = new Set<string>();
  for (const c of row.copies) {
    if (c.pluginId === u.plugin.plugin_id) continue;
    if (c.kind === 'local' && c.targetId === 'claude') {
      untouched.add('the copy in ~/.claude/skills');
      continue;
    }
    // Another plugin for the same agent: name the plugin, not the agent the update does reach.
    if (c.runtime === u.marketplace.harness_id && c.pluginId) {
      untouched.add(`the ${c.pluginId} plugin`);
      continue;
    }
    untouched.add(RUNTIME_DISPLAY[c.runtime] ?? c.runtime);
  }
  return { reaches, untouched: [...untouched] };
}

/** The update check reports agents ('antigravity'); the CLI endpoints use harness ids ('antigravity-cli'). */
export function cliHarnessOf(agentOrHarness: string): string {
  return agentOrHarness === 'antigravity' ? 'antigravity-cli' : agentOrHarness;
}

/** The commands an update runs, for tooltips; mirrors the server's verified builders. */
export function updateCommandText(harnessId: string, marketplace: string, plugin: string | null, scope = 'user'): string {
  switch (harnessId) {
    case 'claude-code':
      return plugin
        ? `claude plugin marketplace update ${marketplace}, then claude plugin update ${plugin} --scope ${scope}`
        : `claude plugin marketplace update ${marketplace}`;
    case 'codex':
      return plugin
        ? `codex plugin marketplace upgrade ${marketplace}, then codex plugin add ${plugin}`
        : `codex plugin marketplace upgrade ${marketplace}`;
    case 'antigravity':
    case 'antigravity-cli':
      return plugin ? `agy plugin install ${plugin}` : 'Antigravity refreshes this catalog itself';
    default:
      return `${harnessId} update`;
  }
}

export interface UpdateStep {
  harness_id: string;
  marketplace: string;
  plugin: string | null;
  scope: string;
}

/**
 * What "Update" runs for one marketplace: each plugin with a known update (its agent's CLI also
 * refreshes the catalog first), or just the catalog when only the catalog is behind.
 * Antigravity refreshes its built-in catalogs itself, so it only gets plugin steps.
 */
export function planMarketplaceUpdate(m: MarketplaceUpdateStatus): UpdateStep[] {
  const harness_id = cliHarnessOf(m.harness_id);
  const pending = m.plugins.filter((p) => p.update_available === true);
  if (pending.length > 0) {
    return pending.map((p) => ({ harness_id, marketplace: m.name, plugin: p.plugin_id, scope: p.scope }));
  }
  // Only catalogs fetched from a remote can be refreshed; local folders and Codex's bundled
  // catalogs are always current, and Antigravity refreshes its built-in ones itself.
  if (m.harness_id === 'antigravity') return [];
  if (m.source_kind !== 'git' && m.source_kind !== 'github') return [];
  return [{ harness_id, marketplace: m.name, plugin: null, scope: 'user' }];
}

/** Agents whose plugins come from marketplaces (catalogs); the Vet page lists only these. */
export const MARKETPLACE_AGENTS = ['claude-code', 'codex', 'antigravity-cli', 'github-copilot'];

/** Which agents can register a new marketplace, mirroring the server's verified list. */
export function marketplaceAddSupport(harnessId: string): { ok: boolean; reason?: string } {
  switch (harnessId) {
    case 'claude-code':
    case 'codex':
      return { ok: true };
    case 'antigravity-cli':
      return { ok: false, reason: 'Antigravity has no command to add a marketplace; it uses its built-in official and partners catalogs.' };
    default:
      return { ok: false, reason: "Skilldeck hasn't verified this agent's marketplace command yet." };
  }
}

/** Which agents can register an MCP server by command, mirroring the server's verified list. */
export function mcpAddSupport(harnessId: string): { ok: boolean; reason?: string } {
  switch (harnessId) {
    case 'claude-code':
    case 'codex':
      return { ok: true };
    case 'antigravity-cli':
      return { ok: false, reason: 'Antigravity has no command to add an MCP server; add it in its MCP settings.' };
    default:
      return { ok: false, reason: "Skilldeck hasn't verified this agent's MCP command yet." };
  }
}

export interface ScannedKind {
  kind: 'marketplace' | 'plugin' | 'mcp_server' | 'skills';
  label: string;
  detail: string;
}

/** Plain lines for "what this source is", in the order the install choices appear. */
export function describeScannedSource(c: {
  kinds: ScannedKind['kind'][];
  marketplace_name: string | null;
  marketplace_plugins: string[];
  skills: string[];
  mcp: { name: string; command: string | null; args: string[]; remote_url: string | null; blocked: string | null } | null;
}): ScannedKind[] {
  const out: ScannedKind[] = [];
  const n = (k: number, w: string) => `${k} ${w}${k === 1 ? '' : 's'}`;
  for (const kind of c.kinds) {
    if (kind === 'marketplace') {
      out.push({
        kind,
        label: 'Marketplace',
        detail: `${c.marketplace_name ?? 'unnamed'} · ${n(c.marketplace_plugins.length, 'plugin')}`,
      });
    } else if (kind === 'plugin') {
      out.push({ kind, label: 'Plugin', detail: 'Installs through an agent that reads this plugin format.' });
    } else if (kind === 'mcp_server' && c.mcp) {
      const launch = c.mcp.command ? [c.mcp.command, ...c.mcp.args].join(' ') : c.mcp.remote_url ?? '';
      out.push({ kind, label: 'MCP server', detail: c.mcp.blocked ?? `${c.mcp.name} → ${launch}` });
    } else if (kind === 'skills') {
      out.push({ kind, label: 'Skills', detail: n(c.skills.length, 'skill') });
    }
  }
  return out;
}
