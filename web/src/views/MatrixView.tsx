import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Columns3,
  Layers,
  Package,
  Search,
  Upload,
} from 'lucide-react';
import { api } from '../api/client';
import {
  groupUnifiedRows,
  mcpToUnifiedRows,
  normalizeWorkbenchRows,
  resolveHexColor,
  type GroupByMode,
  type UnifiedSkillRow,
} from '../api/grouping';
import {
  agentCellsForRow,
  agentFolders,
  agentHomeTarget,
  detectAgents,
  type AgentCell,
} from '../api/capabilities';
import type { McpDiscoveryResult, WorkbenchSnapshot } from '../api/types';
import { BudgetBar } from '../components/BudgetBar';
import { ColumnHeaderHelp, HoverTip } from '../components/ColumnHeaderHelp';
import { SkillActionMenu, type ActionMenuAnchor } from '../components/SkillActionMenu';
import { StatusPill, riskTone } from '../components/StatusPill';

type OriginFilter = 'all' | 'local' | 'plugins' | 'mcp' | 'diffs' | 'risks';

export const MatrixView: React.FC<{
  workbench: WorkbenchSnapshot | null;
  mcp: McpDiscoveryResult | null;
  onRefresh: () => Promise<void>;
  onInspectSkill: (
    row: UnifiedSkillRow,
    copyOverride?: {
      path: string;
      originLabel?: string;
      initialTab?: 'preview' | 'copies' | 'manifest' | 'security';
    },
  ) => void;
  onGoQuarantine: () => void;
  onNotify: (msg: string) => void;
}> = ({ workbench, mcp, onRefresh, onInspectSkill, onGoQuarantine, onNotify }) => {
  const refreshing = workbench?.refreshing ?? false;
  const targets = workbench?.targets ?? [];
  const triggerOverlaps = workbench?.trigger_overlaps ?? [];

  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<OriginFilter>('all');
  const [groupBy, setGroupBy] = useState<GroupByMode>('custom');
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
  const [showAllTargets, setShowAllTargets] = useState(false);

  const [selectedItemKey, setSelectedItemKey] = useState<string | null>(null);
  const [menuAnchor, setMenuAnchor] = useState<ActionMenuAnchor | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  const searchRef = useRef<HTMLInputElement | null>(null);

  const allRows = useMemo(
    () => [...normalizeWorkbenchRows(workbench), ...mcpToUnifiedRows(mcp, workbench?.groups ?? [])],
    [workbench, mcp],
  );

  const counts = useMemo(() => {
    let local = 0;
    let plugins = 0;
    let mcpServers = 0;
    let diffs = 0;
    let risks = 0;
    for (const r of allRows) {
      if (r.origins.includes('local')) local += 1;
      if (r.origins.some((o) => o === 'plugin' || o === 'builtin')) plugins += 1;
      if (r.kind === 'mcp') mcpServers += 1;
      if (r.hasVersionDrift || r.hasHashDivergence) diffs += 1;
      if (r.riskGrade !== 'clean' && r.riskGrade !== 'low') risks += 1;
    }
    return { all: allRows.length, local, plugins, mcp: mcpServers, diffs, risks };
  }, [allRows]);

  const existingGroups = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of workbench?.groups ?? []) {
      map.set(g.group_name, resolveHexColor(g.color_key, g.group_name));
    }
    return Array.from(map.entries()).map(([name, colorHex]) => ({ name, colorHex }));
  }, [workbench?.groups]);

  // Cells per agent for every row, then the agent columns those rows actually reach.
  const rowCells = useMemo(() => {
    const m = new Map<string, Record<string, AgentCell>>();
    for (const r of allRows) m.set(r.itemKey, agentCellsForRow(r, targets));
    return m;
  }, [allRows, targets]);
  const agents = useMemo(
    () => detectAgents(targets, [...rowCells.values()], showAllTargets),
    [targets, rowCells, showAllTargets],
  );
  const detectedAgentIds = useMemo(
    () => new Set(detectAgents(targets, [...rowCells.values()], false).map((a) => a.id)),
    [targets, rowCells],
  );

  const filteredRows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return allRows.filter((row) => {
      if (q) {
        const match =
          row.slug.toLowerCase().includes(q) ||
          row.description.toLowerCase().includes(q) ||
          row.creator.toLowerCase().includes(q) ||
          row.runtimeLabel.toLowerCase().includes(q) ||
          (row.pluginGroupName?.toLowerCase().includes(q) ?? false) ||
          (row.customGroup?.toLowerCase().includes(q) ?? false);
        if (!match) return false;
      }
      if (filter === 'local') return row.origins.includes('local');
      if (filter === 'plugins') {
        return row.origins.some((o) => o === 'plugin' || o === 'builtin');
      }
      if (filter === 'mcp') return row.kind === 'mcp';
      if (filter === 'diffs') return row.hasVersionDrift || row.hasHashDivergence;
      if (filter === 'risks') return row.riskGrade !== 'clean' && row.riskGrade !== 'low';
      return true;
    });
  }, [allRows, query, filter]);

  const groups = useMemo(() => groupUnifiedRows(filteredRows, groupBy), [filteredRows, groupBy]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') {
        if (e.key === 'Escape') target?.blur();
        return;
      }
      if (
        target?.isContentEditable ||
        target?.closest('.cm-editor, button, a, summary, [role="button"], [role="tab"]')
      ) {
        return;
      }
      if (document.querySelector('dialog:modal') || menuAnchor) return;

      if (e.key === '/') {
        e.preventDefault();
        searchRef.current?.focus();
      } else if (e.key === 'j' || e.key === 'k') {
        if (filteredRows.length === 0) return;
        e.preventDefault();
        const cur = filteredRows.findIndex((r) => r.itemKey === selectedItemKey);
        const nextIdx =
          cur < 0
            ? 0
            : e.key === 'j'
              ? Math.min(filteredRows.length - 1, cur + 1)
              : Math.max(0, cur - 1);
        setSelectedItemKey(filteredRows[nextIdx].itemKey);
      } else if (e.key === 'Enter' && selectedItemKey) {
        const row = filteredRows.find((r) => r.itemKey === selectedItemKey);
        if (!row) return;
        const rowEl = document.querySelector<HTMLElement>(
          `[data-skill-key="${CSS.escape(row.itemKey)}"]`,
        );
        if (!rowEl) return;
        e.preventDefault();
        const rect = rowEl.getBoundingClientRect();
        setMenuAnchor({
          row,
          x: rect.left + Math.min(180, rect.width / 3),
          y: rect.top,
          triggerEl: rowEl,
        });
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [filteredRows, selectedItemKey, menuAnchor]);

  const handleInspectQuarantine = async (row: UnifiedSkillRow, sourcePath?: string) => {
    const src = sourcePath ?? row.primaryPath;
    if (!src) return;
    setBusyKey(row.itemKey);
    try {
      await api.ingestQuarantine({
        source: src,
        source_type: 'local',
      });
      await onRefresh();
      onNotify(`Staged read-only copy of '${row.slug}' in Quarantine sandbox`);
      onGoQuarantine();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to stage copy in Quarantine');
    } finally {
      setBusyKey(null);
    }
  };

  const handleAssignGroup = async (
    row: UnifiedSkillRow,
    groupName: string,
    colorHex: string,
  ) => {
    try {
      await api.setSkillGroup(row.itemKey, groupName, colorHex);
      const savedKeys = new Set((workbench?.groups ?? []).map((g) => g.item_key));
      for (const staleKey of row.sourceKeys) {
        if (staleKey !== row.itemKey && savedKeys.has(staleKey)) {
          await api.deleteSkillGroup(staleKey);
        }
      }
      await onRefresh();
      onNotify(`Grouped under '${groupName}'`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to assign group');
    }
  };

  const handleClearGroup = async (row: UnifiedSkillRow) => {
    try {
      const savedKeys = new Set((workbench?.groups ?? []).map((g) => g.item_key));
      const keysToDelete = Array.from(new Set([row.itemKey, ...row.sourceKeys])).filter((k) =>
        savedKeys.has(k),
      );
      if (keysToDelete.length === 0) keysToDelete.push(row.itemKey);
      for (const key of keysToDelete) {
        await api.deleteSkillGroup(key);
      }
      await onRefresh();
      onNotify('Cleared custom group');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to clear group');
    }
  };

  // `tone` matches the row badges; `alert` chips tint their count when non-zero so issues stand out.
  const filterChips: Array<{
    id: OriginFilter;
    label: string;
    count?: number;
    tone?: string;
    alert?: boolean;
  }> = [
    { id: 'all', label: 'All', count: counts.all },
    { id: 'local', label: 'Independent', count: counts.local, tone: 'var(--status-warn)' },
    { id: 'plugins', label: 'Plugins & Built-in', count: counts.plugins, tone: 'var(--text-secondary)' },
    { id: 'mcp', label: 'MCP servers', count: counts.mcp, tone: 'var(--text-secondary)' },
    { id: 'diffs', label: 'Drifts / Diffs', count: counts.diffs, tone: 'var(--status-modified)', alert: true },
    { id: 'risks', label: 'Risks', count: counts.risks, tone: 'var(--status-danger)', alert: true },
  ];

  const groupModes: Array<{ id: GroupByMode; label: string }> = [
    { id: 'custom', label: 'My groups' },
    { id: 'plugin', label: 'Plugin' },
    { id: 'creator', label: 'Creator' },
    { id: 'origin', label: 'Origin' },
    { id: 'runtime', label: 'Runtime' },
    { id: 'risk', label: 'Risk' },
    { id: 'none', label: 'Flat' },
  ];

  const showCreatorCol = groupBy !== 'creator';
  const staticColCount = 3 + (showCreatorCol ? 1 : 0);

  return (
    <section
      id="section-inventory"
      tabIndex={-1}
      aria-labelledby="inventory-heading"
      className="flex flex-col gap-3 max-w-[1720px] scroll-mt-16 animate-panel-enter"
    >
      {/* Header & Top Action Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 id="inventory-heading" className="text-[20px] font-medium tracking-tight text-[var(--text-primary)] m-0">
            What your agents can do
          </h1>
          <span className="font-mono text-[12px] text-[var(--text-muted)] tabular-nums">
            {filteredRows.length} shown · {counts.all - counts.mcp} skills · {counts.mcp} MCP servers ·{' '}
            {agents.length} agents
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search
              size={14}
              strokeWidth={1.5}
              className="absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] pointer-events-none"
              aria-hidden="true"
            />
            <label htmlFor="matrix-search" className="visually-hidden">
              Search skills, MCP servers, creators and groups
            </label>
            <input
              ref={searchRef}
              id="matrix-search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search skills, MCP servers, creators, groups"
              className="h-8 w-72 pl-8 pr-8 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            />
            <kbd className="keycap absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
              /
            </kbd>
          </div>

          {/* View setting: a switch, not a button, so it doesn't read as an action */}
          <button
            type="button"
            role="switch"
            aria-checked={showAllTargets}
            onClick={() => setShowAllTargets((v) => !v)}
            title="Also show columns for agents that are not installed on this machine"
            className="inline-flex items-center gap-2 h-8 px-1.5 text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            <Columns3 size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Show all agents</span>
            <span
              aria-hidden="true"
              className={`relative inline-block w-7 h-4 rounded-full transition-colors duration-150 ${
                showAllTargets ? 'bg-[var(--accent-primary)]' : 'bg-[var(--border-strong)]'
              }`}
            >
              <span
                className={`absolute top-0.5 w-3 h-3 rounded-full bg-[var(--bg-canvas)] transition-[left] duration-150 ${
                  showAllTargets ? 'left-[14px]' : 'left-0.5'
                }`}
              />
            </span>
          </button>

          <span className="w-px h-5 bg-[var(--border-hairline)] mx-1" aria-hidden="true" />

          <button
            type="button"
            onClick={onGoQuarantine}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium hover:opacity-90"
          >
            <Upload size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Import to Quarantine</span>
          </button>
        </div>
      </div>

      {/* Filter Chips + Grouping Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 py-1">
        <div
          className="inline-flex flex-wrap items-center gap-0.5 p-0.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)]"
          role="group"
          aria-label="Skill filters"
        >
          {filterChips.map((c) => {
            const active = filter === c.id;
            const hot = c.alert && (c.count ?? 0) > 0;
            return (
              <button
                key={c.id}
                type="button"
                onClick={() => setFilter(c.id)}
                aria-pressed={active}
                className={`inline-flex items-center gap-1.5 h-7 px-2.5 rounded-[6px] text-[12px] transition-colors duration-150 tabular-nums ${
                  active
                    ? 'bg-[var(--bg-surface)] text-[var(--text-primary)] font-medium shadow-[0_0_0_1px_var(--border-strong)]'
                    : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-raised)]'
                }`}
              >
                {c.tone && (
                  <span
                    aria-hidden="true"
                    className="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: c.tone }}
                  />
                )}
                <span>{c.label}</span>
                {c.count !== undefined && (
                  <span
                    className="font-mono text-[11px] px-1 rounded-[4px]"
                    style={
                      hot
                        ? {
                            color: c.tone,
                            background: `color-mix(in srgb, ${c.tone} 16%, transparent)`,
                          }
                        : { opacity: 0.7 }
                    }
                  >
                    {c.count}
                  </span>
                )}
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Group skills by">
          <span className="inline-flex items-center gap-1 text-[11px] font-mono text-[var(--text-muted)] mr-1">
            <Layers size={12} strokeWidth={1.5} aria-hidden="true" />
            <span>Group:</span>
          </span>
          <span className="inline-flex flex-wrap items-center gap-0.5 p-0.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
            {groupModes.map((m) => {
              const active = groupBy === m.id;
              return (
                <button
                  key={m.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setGroupBy(m.id)}
                  className={`h-7 px-2.5 rounded-[6px] text-[12px] transition-colors duration-150 ${
                    active
                      ? 'bg-[var(--bg-surface)] text-[var(--text-primary)] font-medium shadow-[0_0_0_1px_var(--border-strong)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-raised)]'
                  }`}
                >
                  {m.label}
                </button>
              );
            })}
          </span>
        </div>
      </div>

      {/* Trigger Overlap Notice */}
      {triggerOverlaps.length > 0 && (
        <div className="flex items-start gap-2.5 px-3 py-2 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)]">
          <AlertTriangle size={15} strokeWidth={1.5} className="text-[var(--status-warn)] shrink-0 mt-0.5" aria-hidden="true" />
          <div>
            <span className="font-medium text-[var(--text-primary)]">
              {triggerOverlaps.length} trigger overlap(s) detected:
            </span>{' '}
            {triggerOverlaps
              .slice(0, 3)
              .map((o) => `${o.skill_a} ↔ ${o.skill_b} (${Math.round(o.similarity * 100)}%)`)
              .join(' · ')}
          </div>
        </div>
      )}

      {/* Read-only Grouped Inventory Table */}
      {/* The table scrolls inside its own box (both axes) so the header row stays visible and wide
          agent lists never push the whole page sideways. */}
      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-auto overscroll-contain max-h-[calc(100dvh-var(--app-header-h,48px)-1.5rem)]">
        <table className="w-full border-collapse text-left">
          <caption className="visually-hidden">
            Skills and MCP servers, one column per agent
          </caption>
          <thead>
            <tr>
              <th scope="col" className="sticky top-0 z-10 bg-[var(--bg-subtle)] shadow-[inset_0_-1px_0_var(--border-hairline)] py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] min-w-[280px]">
                <ColumnHeaderHelp
                  label="Skill or MCP server"
                  description="Click a row for its actions: read the files, compare copies, inspect a copy in Quarantine, or put it in one of your groups."
                />
              </th>
              <th scope="col" className="sticky top-0 z-10 bg-[var(--bg-subtle)] shadow-[inset_0_-1px_0_var(--border-hairline)] py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] border-l border-[var(--border-hairline)] w-[112px] whitespace-nowrap">
                <ColumnHeaderHelp
                  label="Budget"
                  description="Trigger description chars (always loaded; warn > 1,024 ch) and estimated SKILL.md body tokens (loaded on trigger; warn > 5,000 tok)."
                />
              </th>
              <th scope="col" className="sticky top-0 z-10 bg-[var(--bg-subtle)] shadow-[inset_0_-1px_0_var(--border-hairline)] py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] border-l border-[var(--border-hairline)] w-[104px]">
                <ColumnHeaderHelp
                  label="Risk"
                  description="Static security preflight grade computed from scripts/, SKILL.md prose, adversarial Unicode/ANSI bytes, and allowed-tools scope (flag-only, never mutates live files)."
                  details={[
                    'clean / low: read-only tools or docs only',
                    'medium: scoped shell commands or raw IP/webhook URLs',
                    'high: unrestricted Bash/Write+WebFetch, eval/shell=True, or SSH/AWS keys',
                    'critical: remote script pipes (curl | sh / iex), env exfil, or Trojan Source bytes',
                  ]}
                />
              </th>
              {showCreatorCol && (
                <th scope="col" className="sticky top-0 z-10 bg-[var(--bg-subtle)] shadow-[inset_0_-1px_0_var(--border-hairline)] py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] border-l border-[var(--border-hairline)] w-[160px]">
                  <ColumnHeaderHelp
                    label="Creator"
                    description="Author, organization, marketplace publisher, or local owner from SKILL.md / plugin manifest."
                  />
                </th>
              )}
              {agents.map((a) => {
                const home = agentHomeTarget(targets, a.id);
                const folders = agentFolders(targets, a.id);
                return (
                  <th
                    key={a.id}
                    scope="col"
                    className="sticky top-0 z-10 bg-[var(--bg-subtle)] shadow-[inset_0_-1px_0_var(--border-hairline)] py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] border-l border-[var(--border-hairline)] min-w-[132px] whitespace-nowrap"
                    title={
                      folders.length
                        ? `${a.label} reads skills from ${folders.join(', ')}`
                        : `${a.label} has no skills folder; its column shows plugins and MCP servers`
                    }
                  >
                    <div className="flex flex-col gap-1">
                      <div className="flex items-center justify-between gap-1.5">
                        <span className="truncate text-[var(--text-primary)]">{a.label}</span>
                        {!detectedAgentIds.has(a.id) && (
                          <span className="font-mono text-[10px] text-[var(--text-muted)]">not found</span>
                        )}
                      </div>
                      {home && <BudgetBar used={home.budget.used_chars} max={home.budget.budget_chars} />}
                    </div>
                  </th>
                );
              })}
            </tr>
          </thead>

          <tbody>
            {filteredRows.length === 0 ? (
              <tr>
                <td
                  colSpan={staticColCount + agents.length}
                  className="py-10 px-4 text-center text-[13px] text-[var(--text-muted)]"
                >
                  {refreshing && allRows.length === 0
                    ? 'Running background discovery across harnesses and plugins...'
                    : 'Nothing matches. Clear the search or filter to see everything.'}
                </td>
              </tr>
            ) : (
              groups.map((bucket) => {
                const isCollapsed = groupBy !== 'none' && Boolean(collapsedGroups[bucket.key]);
                const bundle = bucket.pluginBundle;
                return (
                  <React.Fragment key={bucket.key}>
                    {groupBy !== 'none' && (
                      <tr
                        style={
                          bucket.colorHex
                            ? ({ '--group-color': bucket.colorHex } as React.CSSProperties)
                            : undefined
                        }
                        className={`${
                          bucket.colorHex ? 'grp-colored-band' : 'bg-[var(--bg-subtle)]'
                        } border-b border-[var(--border-hairline)]`}
                      >
                        <td
                          colSpan={staticColCount + agents.length}
                          className="py-1.5 px-3"
                        >
                          <div className="flex items-center justify-between gap-3">
                            <button
                              type="button"
                              onClick={() =>
                                setCollapsedGroups((prev) => ({
                                  ...prev,
                                  [bucket.key]: !prev[bucket.key],
                                }))
                              }
                              aria-expanded={!isCollapsed}
                              className="flex items-center gap-2 text-left min-w-0"
                            >
                              {isCollapsed ? (
                                <ChevronRight size={14} strokeWidth={2} aria-hidden="true" />
                              ) : (
                                <ChevronDown size={14} strokeWidth={2} aria-hidden="true" />
                              )}
                              {bucket.colorHex ? (
                                <span
                                  style={{ '--group-color': bucket.colorHex } as React.CSSProperties}
                                  className="grp-dynamic-badge inline-flex items-center gap-1.5 px-2 py-0.5 rounded-[4px] border text-[12px] font-medium"
                                >
                                  {bundle && <Package size={12} strokeWidth={1.8} aria-hidden="true" />}
                                  <span>{bucket.label}</span>
                                </span>
                              ) : (
                                <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] font-medium text-[var(--text-secondary)]">
                                  <span>{bucket.label}</span>
                                </span>
                              )}
                              {bundle && (
                                <span className="font-mono text-[11px] text-[var(--text-secondary)] truncate">
                                  {bundle.version ? `v${bundle.version} · ` : ''}
                                  {bundle.creator}
                                  {bundle.marketplace ? ` / ${bundle.marketplace}` : ''}
                                  {' · '}
                                  {bundle.component_counts.skills} skills
                                  {bundle.component_counts.mcp_servers > 0
                                    ? ` · ${bundle.component_counts.mcp_servers} MCP`
                                    : ''}
                                  {bundle.component_counts.hooks > 0
                                    ? ` · ${bundle.component_counts.hooks} hooks`
                                    : ''}
                                  {bundle.component_counts.agents > 0
                                    ? ` · ${bundle.component_counts.agents} agents`
                                    : ''}
                                  {bundle.component_counts.scripts > 0
                                    ? ` · ${bundle.component_counts.scripts} scripts`
                                    : ''}
                                </span>
                              )}
                              {!bundle && (
                                <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                                  {bucket.rows.length} item{bucket.rows.length === 1 ? '' : 's'}
                                </span>
                              )}
                            </button>

                            {bundle ? (
                              <button
                                type="button"
                                onClick={() => {
                                  const firstRow = bucket.rows[0];
                                  if (firstRow) {
                                    onInspectSkill(firstRow, {
                                      path: bundle.root_path,
                                      originLabel: `Plugin bundle (${bundle.plugin_name})`,
                                      initialTab: 'manifest',
                                    });
                                  }
                                }}
                                className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] shrink-0"
                              >
                                Inspect plugin manifest
                              </button>
                            ) : (
                              <span className="font-mono text-[11px] text-[var(--text-muted)] hidden sm:inline">
                                Click a row for actions
                              </span>
                            )}
                          </div>
                        </td>
                      </tr>
                    )}

                    {!isCollapsed &&
                      bucket.rows.map((row) => {
                        const isSelected = row.itemKey === selectedItemKey;
                        const isMenuOpen = menuAnchor?.row.itemKey === row.itemKey;
                        const rowColorHex = bucket.colorHex ?? row.customColorHex ?? null;

                        return (
                          <tr
                            key={row.itemKey}
                            data-skill-key={row.itemKey}
                            data-selected={isSelected || isMenuOpen ? 'true' : 'false'}
                            tabIndex={0}
                            style={
                              rowColorHex
                                ? ({ '--group-color': rowColorHex } as React.CSSProperties)
                                : undefined
                            }
                            onClick={(e) => {
                              setSelectedItemKey(row.itemKey);
                              setMenuAnchor({
                                row,
                                x: e.clientX,
                                y: e.clientY,
                                triggerEl: e.currentTarget,
                              });
                            }}
                            className={`border-b border-[var(--border-hairline)] last:border-b-0 cursor-pointer transition-colors duration-100 ${
                              rowColorHex
                                ? 'grp-colored-row'
                                : isSelected || isMenuOpen
                                  ? 'bg-[var(--bg-raised)]'
                                  : 'hover:bg-[var(--bg-subtle)]'
                            }`}
                          >
                            {/* Skill & Summary + Drift/Diff Signals */}
                            <td className="px-3 py-2 max-w-[380px]">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className="font-mono text-[13px] font-medium text-[var(--text-primary)] truncate">
                                  {row.slug}
                                </span>
                                <span
                                  className={`font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border shrink-0 ${
                                    row.kind === 'local'
                                      ? 'border-[var(--status-warn)] text-[var(--status-warn)]'
                                      : 'border-[var(--border-hairline)] text-[var(--text-muted)]'
                                  }`}
                                >
                                  {row.originLabel}
                                </span>
                                {row.declaredVersion && !row.hasVersionDrift && (
                                  <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)] shrink-0">
                                    v{row.declaredVersion}
                                  </span>
                                )}
                                {row.hasVersionDrift && (
                                  <span
                                    title={`Agents have different versions: ${row.declaredVersion} (${row.runtimeLabel})`}
                                    className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--status-warn)] text-[var(--status-warn)] shrink-0"
                                  >
                                    Version Drift ({row.declaredVersion})
                                  </span>
                                )}
                                {row.hasHashDivergence && (
                                  <span
                                    title={
                                      row.kind === 'mcp'
                                        ? `Agents start this server with different commands or binaries (${row.runtimeLabel})`
                                        : `${row.copyCount} copies across ${row.runtimeLabel} have the same name and version but different files (SHA-256 differs)`
                                    }
                                    className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--status-warn)] text-[var(--status-warn)] shrink-0"
                                  >
                                    {row.kind === 'mcp' ? 'Launch differs' : 'Content Diff'} ({row.copyCount})
                                  </span>
                                )}
                                {!row.hasVersionDrift && !row.hasHashDivergence && row.copyCount > 1 && (
                                  <span
                                    title={`${row.copyCount} identical ${row.kind === 'mcp' ? 'registrations' : 'copies'} across ${row.runtimeLabel}`}
                                    className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)] shrink-0"
                                  >
                                    {row.copyCount} copies
                                  </span>
                                )}
                                {row.customGroup && groupBy !== 'custom' && (
                                  <span
                                    style={{
                                      '--group-color':
                                        row.customColorHex ?? resolveHexColor(null, row.customGroup),
                                    } as React.CSSProperties}
                                    className="grp-dynamic-badge font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border shrink-0"
                                  >
                                    {row.customGroup}
                                  </span>
                                )}
                              </div>
                              <p className="text-[12px] text-[var(--text-muted)] truncate m-0 mt-0.5">
                                {row.description}
                              </p>
                            </td>

                            {/* Budget */}
                            <td className="px-3 py-2 border-l border-[var(--border-hairline)] font-mono text-[12px] tabular-nums text-[var(--text-secondary)] whitespace-nowrap">
                              {row.kind === 'mcp' ? (
                                <span className="text-[var(--text-muted)] opacity-35">—</span>
                              ) : (
                                <>
                                  <div>~{row.bodyTokensEst} tok</div>
                                  <div className="text-[11px] text-[var(--text-muted)]">
                                    {row.descriptionChars} ch
                                  </div>
                                </>
                              )}
                            </td>

                            {/* Risk + Findings Tooltip */}
                            <td
                              className="px-3 py-2 border-l border-[var(--border-hairline)]"
                              onClick={(e) => {
                                if (row.findings.length > 0) e.stopPropagation();
                              }}
                            >
                              <div className="flex items-center gap-1.5">
                                {row.kind === 'mcp' ? (
                                  <span
                                    className="font-mono text-[11px] text-[var(--text-muted)]"
                                    title="Skilldeck doesn't scan MCP servers yet. To check one, import its repository on the Vet & install page."
                                  >
                                    not scanned
                                  </span>
                                ) : row.findings.length > 0 ? (
                                  <HoverTip
                                    triggerAsWrapper
                                    ariaLabel={`Inspect ${row.findings.length} finding(s) for ${row.slug}`}
                                    title={`${row.riskGrade} risk · ${row.findings.length} finding(s)`}
                                    trigger={
                                      <StatusPill
                                        label={row.riskGrade}
                                        tone={riskTone(row.riskGrade)}
                                      />
                                    }
                                  >
                                    <div className="flex flex-col gap-2">
                                      {row.findings.slice(0, 4).map((f, idx) => (
                                        <div
                                          key={idx}
                                          className="border-t border-[var(--border-hairline)] pt-1.5 first:border-t-0 first:pt-0"
                                        >
                                          <div className="font-mono text-[11px] text-[var(--text-primary)]">
                                            [{f.severity}] {f.rule_id}
                                          </div>
                                          <div className="font-mono text-[10px] text-[var(--text-muted)]">
                                            {f.rel_path}:{f.line}
                                          </div>
                                          <div className="text-[11px] text-[var(--text-secondary)]">
                                            {f.message}
                                          </div>
                                        </div>
                                      ))}
                                    </div>
                                  </HoverTip>
                                ) : (
                                  <StatusPill
                                    label={row.riskGrade}
                                    tone={riskTone(row.riskGrade)}
                                  />
                                )}
                                {row.overlapWarnings.length > 0 && (
                                  <span
                                    title={row.overlapWarnings.join('; ')}
                                    className="text-[var(--status-warn)]"
                                  >
                                    <AlertTriangle size={13} strokeWidth={1.5} aria-label="Overlap warning" />
                                  </span>
                                )}
                              </div>
                            </td>

                            {showCreatorCol && (
                              <td className="px-3 py-2 border-l border-[var(--border-hairline)] text-[12px] text-[var(--text-secondary)] truncate max-w-[160px]">
                                {row.creator}
                              </td>
                            )}

                            {/* One cell per agent: the version or kind of the copy that agent uses */}
                            {agents.map((a) => {
                              const cell = rowCells.get(row.itemKey)?.[a.id];
                              return (
                                <td key={a.id} className="px-3 py-2 border-l border-[var(--border-hairline)]">
                                  {cell ? (
                                    <span
                                      title={cell.count > 1 ? `${cell.count} copies for ${a.label}. First: ${cell.localPath ?? ''}` : cell.localPath}
                                      className={`font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] border whitespace-nowrap ${
                                        cell.staticTone === 'local'
                                          ? 'border-[var(--status-warn)] text-[var(--status-warn)]'
                                          : cell.staticTone === 'plugin'
                                            ? 'border-[var(--status-synced)] text-[var(--status-synced)]'
                                            : 'border-[var(--border-hairline)] text-[var(--text-muted)]'
                                      }`}
                                    >
                                      {cell.staticLabel}
                                      {cell.count > 1 && <span className="opacity-70"> ×{cell.count}</span>}
                                    </span>
                                  ) : (
                                    <span className="text-[11px] text-[var(--text-muted)] opacity-35">—</span>
                                  )}
                                </td>
                              );
                            })}
                          </tr>
                        );
                      })}
                  </React.Fragment>
                );
              })
            )}
          </tbody>
        </table>
      </div>

      {/* Contextual Action Menu Anchored Directly to Clicked Row */}
      <SkillActionMenu
        anchor={menuAnchor}
        existingGroups={existingGroups}
        busyKey={busyKey}
        onClose={() => setMenuAnchor(null)}
        onReadSkill={onInspectSkill}
        onInspectQuarantine={handleInspectQuarantine}
        onAssignGroup={handleAssignGroup}
        onClearGroup={handleClearGroup}
      />
    </section>
  );
};
