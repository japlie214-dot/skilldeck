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
    if (!e.marketplace || seen.has(e.plugin_id)) continue;
    const m = updates.marketplaces.find((x) => x.name === e.marketplace && x.harness_id === e.runtime);
    const p = m?.plugins.find((x) => x.plugin_id === e.plugin_id);
    if (m && p) {
      seen.add(e.plugin_id);
      out.push({ marketplace: m, plugin: p });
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
