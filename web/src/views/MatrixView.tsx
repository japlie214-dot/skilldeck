import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Download,
  Layers,
  Plus,
  Search,
  Upload,
  X,
} from 'lucide-react';
import { api } from '../api/client';
import {
  groupUnifiedRows,
  normalizeWorkbenchRows,
  resolveHexColor,
  type GroupByMode,
  type UnifiedSkillRow,
} from '../api/grouping';
import type {
  DirectoryDiff,
  ProjectionRecord,
  TargetInfo,
  WorkbenchSnapshot,
} from '../api/types';
import { BudgetBar } from '../components/BudgetBar';
import { ColumnHeaderHelp, HoverTip } from '../components/ColumnHeaderHelp';
import { DiffViewer } from '../components/DiffViewer';
import { SkillActionMenu, type ActionMenuAnchor } from '../components/SkillActionMenu';
import { StatusDot, StatusPill, driftTone, riskTone } from '../components/StatusPill';

type OriginFilter = 'all' | 'vault' | 'local' | 'plugins' | 'risks' | 'drifted';

export const MatrixView: React.FC<{
  workbench: WorkbenchSnapshot | null;
  onRefresh: () => Promise<void>;
  onInspectSkill: (
    row: UnifiedSkillRow,
    editMode?: boolean,
    pathOverride?: { path: string; originLabel?: string },
  ) => void;
  onGoQuarantine: () => void;
  onNotify: (msg: string) => void;
}> = ({ workbench, onRefresh, onInspectSkill, onGoQuarantine, onNotify }) => {
  const matrix = workbench?.matrix ?? null;
  const adoptScan = workbench?.adopt_scan ?? null;
  const refreshing = workbench?.refreshing ?? false;

  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<OriginFilter>('all');
  const [groupBy, setGroupBy] = useState<GroupByMode>('custom');
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
  const [showAllTargets, setShowAllTargets] = useState(false);

  const [selectedItemKey, setSelectedItemKey] = useState<string | null>(null);
  const [menuAnchor, setMenuAnchor] = useState<ActionMenuAnchor | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);

  // Drift diff modal state
  const driftDialogRef = useRef<HTMLDialogElement | null>(null);
  const [driftProj, setDriftProj] = useState<ProjectionRecord | null>(null);
  const [driftDiff, setDriftDiff] = useState<DirectoryDiff | null>(null);
  const [resolving, setResolving] = useState(false);

  // Local conflict modal state
  const conflictDialogRef = useRef<HTMLDialogElement | null>(null);
  const [activeConflictRow, setActiveConflictRow] = useState<UnifiedSkillRow | null>(null);
  const [conflictPickPath, setConflictPickPath] = useState<string>('');

  // New skill modal state
  const newDialogRef = useRef<HTMLDialogElement | null>(null);
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [newScripts, setNewScripts] = useState(false);
  const [newRefs, setNewRefs] = useState(false);
  const [creating, setCreating] = useState(false);
  const [createErr, setCreateErr] = useState<string | null>(null);

  const searchRef = useRef<HTMLInputElement | null>(null);

  // Light-dismiss fallback for browsers lacking closedby="any"
  useEffect(() => {
    if ('closedBy' in HTMLDialogElement.prototype) return;
    const dialogs = [driftDialogRef.current, conflictDialogRef.current, newDialogRef.current].filter(
      (d): d is HTMLDialogElement => d !== null,
    );
    const cleanups = dialogs.map((dialog) => {
      const onClick = (e: MouseEvent) => {
        if (e.target === dialog) dialog.close();
      };
      dialog.addEventListener('click', onClick);
      return () => dialog.removeEventListener('click', onClick);
    });
    return () => cleanups.forEach((fn) => fn());
  }, []);

  const allRows = useMemo(() => normalizeWorkbenchRows(workbench), [workbench]);

  const counts = useMemo(() => {
    let vault = 0;
    let local = 0;
    let plugins = 0;
    let risks = 0;
    let drifted = 0;
    for (const r of allRows) {
      if (r.origins.includes('vault')) vault += 1;
      if (r.origins.some((o) => o === 'local' || o === 'local_conflict')) local += 1;
      if (r.origins.some((o) => o === 'plugin' || o === 'builtin')) plugins += 1;

      if (r.riskGrade !== 'clean' && r.riskGrade !== 'low') risks += 1;
      if (
        r.kind === 'vault' &&
        Object.values(r.targetCells).some(
          (c) => c.projection && c.projection.drift_state !== 'synced',
        )
      ) {
        drifted += 1;
      }
    }
    return { all: allRows.length, vault, local, plugins, risks, drifted };
  }, [allRows]);

  const existingGroups = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of workbench?.groups ?? []) {
      map.set(g.group_name, resolveHexColor(g.color_key, g.group_name));
    }
    return Array.from(map.entries()).map(([name, colorHex]) => ({ name, colorHex }));
  }, [workbench?.groups]);

  const visibleTargets: TargetInfo[] = useMemo(() => {
    if (!matrix) return [];
    if (showAllTargets) return matrix.targets;
    return matrix.targets.filter((t) => !t.def.secondary || t.detected);
  }, [matrix, showAllTargets]);

  const filteredRows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return allRows.filter((row) => {
      if (q) {
        const match =
          row.slug.toLowerCase().includes(q) ||
          row.description.toLowerCase().includes(q) ||
          row.creator.toLowerCase().includes(q) ||
          row.runtimeLabel.toLowerCase().includes(q) ||
          (row.customGroup?.toLowerCase().includes(q) ?? false);
        if (!match) return false;
      }
      if (filter === 'vault') return row.origins.includes('vault');
      if (filter === 'local') {
        return row.origins.some((o) => o === 'local' || o === 'local_conflict');
      }
      if (filter === 'plugins') {
        return row.origins.some((o) => o === 'plugin' || o === 'builtin');
      }
      if (filter === 'risks') return row.riskGrade !== 'clean' && row.riskGrade !== 'low';
      if (filter === 'drifted') {
        return (
          row.kind === 'vault' &&
          Object.values(row.targetCells).some(
            (c) => c.projection && c.projection.drift_state !== 'synced',
          )
        );
      }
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

  const openDriftDrawer = async (proj: ProjectionRecord) => {
    setDriftProj(proj);
    setDriftDiff(null);
    driftDialogRef.current?.showModal();
    try {
      const diff = await api.getProjectionDiff(proj.id);
      setDriftDiff(diff);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to load diff');
    }
  };

  const handleResolveDrift = async (action: 'promote' | 'revert') => {
    if (!driftProj) return;
    setResolving(true);
    try {
      await api.resolveProjection(driftProj.id, action);
      driftDialogRef.current?.close();
      await onRefresh();
      onNotify(`Resolved drift for ${driftProj.skill_slug} via ${action}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Resolve failed');
    } finally {
      setResolving(false);
    }
  };

  const handleToggleTarget = async (row: UnifiedSkillRow, targetId: string) => {
    if (!matrix || row.kind !== 'vault') return;
    const key = `${row.slug}:${targetId}`;
    setBusyKey(key);
    const existing = row.targetCells[targetId]?.projection;
    const nextEnabled = !(existing?.enabled ?? false);
    try {
      await api.putProjection({
        skill_slug: row.slug,
        target_id: targetId,
        scope: matrix.scope,
        project_id: matrix.project_id,
        enabled: nextEnabled,
      });
      await onRefresh();
      onNotify(`${nextEnabled ? 'Enabled' : 'Disabled'} ${row.slug} on ${targetId}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Toggle failed');
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleGitExclude = async (row: UnifiedSkillRow) => {
    if (!matrix || matrix.scope !== 'project' || row.kind !== 'vault') return;
    const projs = Object.values(row.targetCells)
      .map((c) => c.projection)
      .filter((p): p is ProjectionRecord => Boolean(p));
    if (projs.length === 0) return;
    const nextExclude = !projs.some((p) => p.git_exclude);
    try {
      for (const p of projs) {
        await api.putProjection({
          skill_slug: p.skill_slug,
          target_id: p.target_id,
          scope: 'project',
          project_id: matrix.project_id,
          enabled: p.enabled,
          git_exclude: nextExclude,
        });
      }
      await onRefresh();
      onNotify(
        nextExclude
          ? `Added ${row.slug} to .git/info/exclude`
          : `Marked ${row.slug} committed`,
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update git exclude');
    }
  };

  const handleAdoptOne = async (row: UnifiedSkillRow, chosenPath?: string) => {
    const path = chosenPath ?? row.primaryPath;
    if (!path) return;
    setBusyKey(row.itemKey);
    try {
      await api.adoptApply([{ slug: row.slug, chosen_path: path }], true);
      await onRefresh();
      onNotify(`Adopted '${row.slug}' into Vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : `Failed to adopt ${row.slug}`);
    } finally {
      setBusyKey(null);
    }
  };

  const handleAdoptAllReady = async () => {
    setBusyKey('__adopt_all__');
    try {
      const res = await api.adoptApply([], true);
      await onRefresh();
      onNotify(`Adopted ${res.adopted_slugs.length} local skill(s) into Vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Adopt all failed');
    } finally {
      setBusyKey(null);
    }
  };

  const handleStagePlugin = async (row: UnifiedSkillRow, sourcePath?: string) => {
    const src = sourcePath ?? row.primaryPath;
    if (!src) return;
    setBusyKey(row.itemKey);
    try {
      await api.ingestQuarantine({
        source: src,
        source_type: 'local',
      });
      await onRefresh();
      onNotify(`Copied '${row.slug}' to Quarantine for review`);
      onGoQuarantine();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to copy into Quarantine');
    } finally {
      setBusyKey(null);
    }
  };

  const handleDeleteVaultSkill = async (slug: string) => {
    if (!window.confirm(`Remove canonical skill '${slug}' from Vault (backup kept)?`)) return;
    setBusyKey(`vault:${slug}`);
    try {
      await api.deleteSkill(slug, true);
      await onRefresh();
      onNotify(`Removed ${slug} from Vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Delete failed');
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

  const handleCreateSkill = async (e: React.FormEvent) => {
    e.preventDefault();
    setCreating(true);
    setCreateErr(null);
    try {
      const created = await api.createSkill({
        name: newName.trim(),
        description: newDesc.trim(),
        create_scripts: newScripts,
        create_references: newRefs,
      });
      newDialogRef.current?.close();
      setNewName('');
      setNewDesc('');
      setNewScripts(false);
      setNewRefs(false);
      await onRefresh();
      const syntheticRow = normalizeWorkbenchRows(workbench).find((r) => r.slug === created.slug);
      if (syntheticRow) {
        onInspectSkill(syntheticRow, true);
      }
    } catch (err) {
      setCreateErr(err instanceof Error ? err.message : 'Failed to create skill');
    } finally {
      setCreating(false);
    }
  };

  const readyCount = adoptScan?.ready.length ?? 0;

  const filterChips: Array<{ id: OriginFilter; label: string; count?: number }> = [
    { id: 'all', label: 'All', count: counts.all },
    { id: 'vault', label: 'Vault', count: counts.vault },
    { id: 'local', label: 'Local unmanaged', count: counts.local },
    { id: 'plugins', label: 'Plugins & Built-in', count: counts.plugins },
    { id: 'risks', label: 'Risks', count: counts.risks },
    { id: 'drifted', label: 'Drifted', count: counts.drifted },
  ];

  const groupModes: Array<{ id: GroupByMode; label: string }> = [
    { id: 'custom', label: 'My groups' },
    { id: 'creator', label: 'Creator' },
    { id: 'origin', label: 'Origin' },
    { id: 'runtime', label: 'Runtime' },
    { id: 'risk', label: 'Risk' },
    { id: 'none', label: 'Flat' },
  ];

  const showCreatorCol = groupBy !== 'creator';
  const staticColCount = 3 + (showCreatorCol ? 1 : 0) + (matrix?.scope === 'project' ? 1 : 0);

  return (
    <section
      id="section-matrix"
      tabIndex={-1}
      aria-labelledby="matrix-heading"
      className="flex flex-col gap-3 max-w-[1720px] animate-panel-enter"
    >
      {/* Header & Top Action Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 id="matrix-heading" className="text-[20px] font-medium tracking-tight text-[var(--text-primary)] m-0">
            All skills
          </h1>
          <span className="font-mono text-[12px] text-[var(--text-muted)] tabular-nums">
            {filteredRows.length} shown · {counts.vault} vault · {counts.local} local · {counts.plugins} plugin/built-in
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
              Search all skills
            </label>
            <input
              ref={searchRef}
              id="matrix-search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search skills, creators, groups"
              className="h-8 w-64 pl-8 pr-8 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            />
            <kbd className="keycap absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
              /
            </kbd>
          </div>

          {readyCount > 0 && (
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={handleAdoptAllReady}
              className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50"
            >
              <Download size={14} strokeWidth={1.5} className="text-[var(--status-warn)]" aria-hidden="true" />
              <span>{busyKey === '__adopt_all__' ? 'Adopting…' : `Adopt all local (${readyCount})`}</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => setShowAllTargets((v) => !v)}
            className="h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]"
          >
            {showAllTargets ? 'Hide undetected' : 'All targets'}
          </button>

          <button
            type="button"
            onClick={() => {
              setCreateErr(null);
              newDialogRef.current?.showModal();
            }}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
          >
            <Plus size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>New skill</span>
          </button>

          <button
            type="button"
            onClick={onGoQuarantine}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
          >
            <Upload size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Ingest</span>
          </button>
        </div>
      </div>

      {/* Filter Chips + Grouping Bar (Grouping ON by default!) */}
      <div className="flex flex-wrap items-center justify-between gap-3 py-1">
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Skill filters">
          {filterChips.map((c) => {
            const active = filter === c.id;
            return (
              <button
                key={c.id}
                type="button"
                onClick={() => setFilter(c.id)}
                aria-pressed={active}
                className={`h-7 px-2.5 rounded-[6px] text-[12px] border transition-colors duration-150 tabular-nums ${
                  active
                    ? 'bg-[var(--bg-raised)] border-[var(--border-strong)] text-[var(--text-primary)] font-medium'
                    : 'bg-transparent border-[var(--border-hairline)] text-[var(--text-muted)] hover:text-[var(--text-primary)]'
                }`}
              >
                {c.label}
                {c.count !== undefined && (
                  <span className="ml-1 font-mono text-[11px] opacity-75">{c.count}</span>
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
          {groupModes.map((m) => {
            const active = groupBy === m.id;
            return (
              <button
                key={m.id}
                type="button"
                aria-pressed={active}
                onClick={() => setGroupBy(m.id)}
                className={`h-7 px-2.5 rounded-[6px] text-[12px] border transition-colors duration-150 ${
                  active
                    ? 'bg-[var(--accent-primary)] border-[var(--accent-primary)] text-[var(--accent-primary-text)] font-medium'
                    : 'bg-[var(--bg-surface)] border-[var(--border-hairline)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                }`}
              >
                {m.label}
              </button>
            );
          })}
        </div>
      </div>

      {/* Trigger Overlap Notice */}
      {matrix && matrix.trigger_overlaps.length > 0 && (
        <div className="flex items-start gap-2.5 px-3 py-2 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)]">
          <AlertTriangle size={15} strokeWidth={1.5} className="text-[var(--status-warn)] shrink-0 mt-0.5" aria-hidden="true" />
          <div>
            <span className="font-medium text-[var(--text-primary)]">
              {matrix.trigger_overlaps.length} trigger overlap(s) detected:
            </span>{' '}
            {matrix.trigger_overlaps
              .slice(0, 3)
              .map((o) => `${o.skill_a} ↔ ${o.skill_b} (${Math.round(o.similarity * 100)}%)`)
              .join(' · ')}
          </div>
        </div>
      )}

      {/* Single Unified Grouped Skills Table */}
      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-x-auto">
        <table className="w-full border-collapse text-left">
          <caption className="visually-hidden">
            All Vault, local unmanaged, plugin, and built-in skills across detected targets
          </caption>
          <thead>
            <tr className="border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] min-w-[270px]">
                <ColumnHeaderHelp
                  label="Skill & Summary"
                  description="Click any row to open its contextual action popup (read SKILL.md, assign color group, adopt into vault, copy to quarantine, or toggle targets)."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[110px]">
                <ColumnHeaderHelp
                  label="Budget"
                  description="Trigger description chars (always loaded; warn > 1,024 ch) and estimated SKILL.md body tokens (loaded on trigger; warn > 5,000 tok)."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[96px]">
                <ColumnHeaderHelp
                  label="Risk"
                  description="Static security preflight grade computed from scripts/, SKILL.md prose, adversarial Unicode/ANSI bytes, and allowed-tools scope (not antivirus)."
                  details={[
                    'clean / low: read-only tools or docs only',
                    'medium: scoped shell commands or raw IP/webhook URLs',
                    'high: unrestricted Bash/Write+WebFetch, eval/shell=True, or SSH/AWS keys',
                    'critical: remote script pipes (curl | sh / iex), env exfil, or Trojan Source bytes',
                  ]}
                />
              </th>
              {showCreatorCol && (
                <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[160px]">
                  <ColumnHeaderHelp
                    label="Creator"
                    description="Author, organization, marketplace publisher, or local owner from SKILL.md metadata / plugin manifest."
                  />
                </th>
              )}
              {matrix?.scope === 'project' && (
                <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[108px]">
                  <ColumnHeaderHelp
                    label="Git visibility"
                    description="Controls whether Vault skills in this project stay committed or excluded via .git/info/exclude."
                  />
                </th>
              )}
              {visibleTargets.map((t) => (
                <th
                  key={t.def.id}
                  scope="col"
                  className="py-2 px-3 text-[12px] font-medium text-[var(--text-secondary)] min-w-[138px] border-l border-[var(--border-hairline)]"
                >
                  <div className="flex flex-col gap-1">
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="truncate text-[var(--text-primary)]">{t.def.label}</span>
                      {t.detected ? (
                        <span className="font-mono text-[10px] text-[var(--status-synced)]">detected</span>
                      ) : (
                        <span className="font-mono text-[10px] text-[var(--text-muted)]">missing</span>
                      )}
                    </div>
                    <BudgetBar used={t.budget.used_chars} max={t.budget.budget_chars} />
                  </div>
                </th>
              ))}
            </tr>
          </thead>

          <tbody>
            {filteredRows.length === 0 ? (
              <tr>
                <td
                  colSpan={staticColCount + visibleTargets.length}
                  className="py-10 px-4 text-center text-[13px] text-[var(--text-muted)]"
                >
                  {refreshing && allRows.length === 0
                    ? 'Running background scan for local, vault, and plugin skills...'
                    : 'No skills match your search or filter.'}
                </td>
              </tr>
            ) : (
              groups.map((bucket) => {
                const isCollapsed = groupBy !== 'none' && Boolean(collapsedGroups[bucket.key]);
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
                          colSpan={staticColCount + visibleTargets.length}
                          className="py-1.5 px-3"
                        >
                          <button
                            type="button"
                            onClick={() =>
                              setCollapsedGroups((prev) => ({
                                ...prev,
                                [bucket.key]: !prev[bucket.key],
                              }))
                            }
                            aria-expanded={!isCollapsed}
                            className="w-full flex items-center justify-between gap-3 text-left"
                          >
                            <span className="inline-flex items-center gap-2">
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
                                  <span>{bucket.label}</span>
                                </span>
                              ) : (
                                <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] font-medium text-[var(--text-secondary)]">
                                  <span>{bucket.label}</span>
                                </span>
                              )}
                              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                                {bucket.rows.length} skill{bucket.rows.length === 1 ? '' : 's'}
                              </span>
                            </span>

                            <span className="font-mono text-[11px] text-[var(--text-muted)] hidden sm:inline">
                              Click any skill row for actions, reading & grouping
                            </span>
                          </button>
                        </td>
                      </tr>
                    )}

                    {!isCollapsed &&
                      bucket.rows.map((row) => {
                        const isSelected = row.itemKey === selectedItemKey;
                        const isMenuOpen = menuAnchor?.row.itemKey === row.itemKey;
                        const rowColorHex = bucket.colorHex ?? row.customColorHex ?? null;
                        const projs = Object.values(row.targetCells)
                          .map((c) => c.projection)
                          .filter((p): p is ProjectionRecord => Boolean(p));
                        const isGitExcluded = projs.some((p) => p.git_exclude);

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
                            {/* Skill & Concise 1-Line Summary */}
                            <td className="px-3 py-2 max-w-[360px]">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className="font-mono text-[13px] font-medium text-[var(--text-primary)] truncate">
                                  {row.slug}
                                </span>
                                <span
                                  className={`font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border shrink-0 ${
                                    row.kind === 'vault'
                                      ? 'border-[var(--status-synced)] text-[var(--status-synced)]'
                                      : row.kind === 'local'
                                        ? 'border-[var(--status-warn)] text-[var(--status-warn)]'
                                        : row.kind === 'local_conflict'
                                          ? 'border-[var(--status-danger)] text-[var(--status-danger)]'
                                          : 'border-[var(--border-hairline)] text-[var(--text-muted)]'
                                  }`}
                                >
                                  {row.originLabel}
                                </span>
                                {row.copyCount > 1 && (
                                  <span
                                    title={
                                      row.hasHashDivergence
                                        ? `${row.copyCount} copies across ${row.runtimeLabel} have differing content`
                                        : `${row.copyCount} identical copies across ${row.runtimeLabel}`
                                    }
                                    className={`font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border shrink-0 ${
                                      row.hasHashDivergence
                                        ? 'border-[var(--status-warn)] text-[var(--status-warn)]'
                                        : 'border-[var(--border-hairline)] text-[var(--text-muted)]'
                                    }`}
                                  >
                                    {row.copyCount} copies{row.hasHashDivergence ? ' · differs' : ''}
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
                            <td className="px-3 py-2 font-mono text-[12px] tabular-nums text-[var(--text-secondary)]">
                              <div>~{row.bodyTokensEst} tok</div>
                              <div className="text-[11px] text-[var(--text-muted)]">
                                {row.descriptionChars} ch
                              </div>
                            </td>

                            {/* Risk + Finding Tooltip */}
                            <td
                              className="px-3 py-2"
                              onClick={(e) => {
                                if (row.findings.length > 0) e.stopPropagation();
                              }}
                            >
                              <div className="flex items-center gap-1.5">
                                {row.findings.length > 0 ? (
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
                              <td className="px-3 py-2 text-[12px] text-[var(--text-secondary)] truncate max-w-[160px]">
                                {row.creator}
                              </td>
                            )}

                            {matrix?.scope === 'project' && (
                              <td
                                className="px-3 py-2"
                                onClick={(e) => e.stopPropagation()}
                              >
                                {row.kind === 'vault' ? (
                                  <button
                                    type="button"
                                    disabled={projs.length === 0}
                                    onClick={() => handleToggleGitExclude(row)}
                                    className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-secondary)] hover:bg-[var(--bg-raised)] disabled:opacity-40"
                                  >
                                    {isGitExcluded ? 'local-only' : 'committed'}
                                  </button>
                                ) : (
                                  <span className="font-mono text-[11px] text-[var(--text-muted)]">—</span>
                                )}
                              </td>
                            )}

                            {/* Target Columns */}
                            {visibleTargets.map((t) => {
                              const cell = row.targetCells[t.def.id];
                              if (row.kind === 'vault') {
                                const proj = cell?.projection;
                                const enabled = proj?.enabled ?? false;
                                const isDrifted =
                                  proj &&
                                  (proj.drift_state === 'target_modified' ||
                                    proj.drift_state === 'conflict');
                                return (
                                  <td
                                    key={t.def.id}
                                    onClick={(e) => e.stopPropagation()}
                                    className="px-3 py-2 border-l border-[var(--border-hairline)]"
                                  >
                                    <div className="flex items-center justify-between gap-2">
                                      <button
                                        type="button"
                                        role="switch"
                                        aria-checked={enabled}
                                        aria-label={`Toggle ${row.slug} on ${t.def.label}`}
                                        disabled={busyKey === `${row.slug}:${t.def.id}`}
                                        onClick={() => handleToggleTarget(row, t.def.id)}
                                        className={`w-8 h-4 rounded-full p-0.5 transition-colors duration-150 ${
                                          enabled
                                            ? 'bg-[var(--accent-primary)]'
                                            : 'bg-[var(--bg-raised)] border border-[var(--border-strong)]'
                                        }`}
                                      >
                                        <span
                                          className={`block w-3 h-3 rounded-full transition-transform duration-150 ${
                                            enabled
                                              ? 'translate-x-4 bg-[var(--accent-primary-text)]'
                                              : 'translate-x-0 bg-[var(--text-muted)]'
                                          }`}
                                        />
                                      </button>
                                      {proj && (
                                        <button
                                          type="button"
                                          onClick={() => isDrifted && openDriftDrawer(proj)}
                                          title={
                                            isDrifted
                                              ? `Resolve drift (${proj.drift_state})`
                                              : proj.drift_state
                                          }
                                          className={`inline-flex items-center gap-1 font-mono text-[11px] ${
                                            isDrifted ? 'cursor-pointer underline' : 'cursor-default'
                                          }`}
                                        >
                                          <StatusDot tone={driftTone(proj.drift_state)} />
                                          {isDrifted && (
                                            <span className="text-[var(--status-modified)]">diff</span>
                                          )}
                                        </button>
                                      )}
                                      {cell?.coLocatedLabel && (
                                        <span className="font-mono text-[10px] px-1 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                                          {cell.coLocatedLabel}
                                        </span>
                                      )}
                                    </div>
                                  </td>
                                );
                              }

                              return (
                                <td
                                  key={t.def.id}
                                  className="px-3 py-2 border-l border-[var(--border-hairline)]"
                                >
                                  {cell?.staticLabel ? (
                                    <span
                                      className={`font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] border ${
                                        cell.staticTone === 'local'
                                          ? 'border-[var(--status-warn)] text-[var(--status-warn)]'
                                          : cell.staticTone === 'plugin'
                                            ? 'border-[var(--status-synced)] text-[var(--status-synced)]'
                                            : 'border-[var(--border-hairline)] text-[var(--text-muted)]'
                                      }`}
                                    >
                                      {cell.staticLabel}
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

      {/* Contextual Action Menu Anchored Above Clicked Skill Row */}
      <SkillActionMenu
        anchor={menuAnchor}
        targets={matrix?.targets ?? []}
        existingGroups={existingGroups}
        busyKey={busyKey}
        onClose={() => setMenuAnchor(null)}
        onReadSkill={onInspectSkill}
        onAdoptLocal={(row) => handleAdoptOne(row)}
        onResolveLocalConflict={(row) => {
          setActiveConflictRow(row);
          setConflictPickPath(row.localConflict?.instances[0]?.path ?? '');
          conflictDialogRef.current?.showModal();
        }}
        onStagePlugin={handleStagePlugin}
        onToggleTarget={handleToggleTarget}
        onOpenDrift={(row, targetId) => {
          const proj = row.targetCells[targetId]?.projection;
          if (proj) openDriftDrawer(proj);
        }}
        onDeleteVaultSkill={handleDeleteVaultSkill}
        onAssignGroup={handleAssignGroup}
        onClearGroup={handleClearGroup}
      />

      {/* Divergent Local Copy Resolver Modal */}
      <dialog
        ref={conflictDialogRef}
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-labelledby="conflict-dialog-title"
      >
        <div className="w-[min(740px,92vw)] flex flex-col max-h-[85vh]">
          <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border-hairline)]">
            <h2 id="conflict-dialog-title" className="text-[16px] font-medium m-0">
              Resolve divergent local copies: {activeConflictRow?.slug}
            </h2>
            <button
              type="button"
              onClick={() => conflictDialogRef.current?.close()}
              aria-label="Close conflict dialog"
              className="p-1 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <X size={16} strokeWidth={1.5} aria-hidden="true" />
            </button>
          </div>
          <div className="p-5 overflow-y-auto flex-1 flex flex-col gap-3">
            {activeConflictRow?.localConflict?.instances.map((inst) => (
              <label key={inst.path} className="flex items-center gap-2 font-mono text-[12px]">
                <input
                  type="radio"
                  name="conflict-pick"
                  checked={conflictPickPath === inst.path}
                  onChange={() => setConflictPickPath(inst.path)}
                />
                <span>
                  {inst.target_label}: {inst.path} (~{inst.body_tokens_est} tok)
                </span>
              </label>
            ))}
            {activeConflictRow?.localConflict?.diffs[0] && (
              <DiffViewer diff={activeConflictRow.localConflict.diffs[0]} />
            )}
          </div>
          <div className="flex items-center justify-end gap-2 px-5 py-3 border-t border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
            <button
              type="button"
              onClick={() => conflictDialogRef.current?.close()}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px]"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={!conflictPickPath}
              onClick={() => {
                if (activeConflictRow && conflictPickPath) {
                  conflictDialogRef.current?.close();
                  handleAdoptOne(activeConflictRow, conflictPickPath);
                }
              }}
              className="h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium"
            >
              Adopt selected copy
            </button>
          </div>
        </div>
      </dialog>

      {/* Drift Diff Native Modal Dialog */}
      <dialog
        ref={driftDialogRef}
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-labelledby="drift-dialog-title"
      >
        <div className="w-[min(740px,92vw)] flex flex-col max-h-[85vh]">
          <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border-hairline)]">
            <h2 id="drift-dialog-title" className="text-[16px] font-medium text-[var(--text-primary)] m-0">
              Resolve target drift: {driftProj?.skill_slug} ({driftProj?.target_id})
            </h2>
            <button
              type="button"
              onClick={() => driftDialogRef.current?.close()}
              aria-label="Close drift dialog"
              className="p-1 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <X size={16} strokeWidth={1.5} aria-hidden="true" />
            </button>
          </div>

          <div className="p-5 overflow-y-auto flex-1">
            <p className="text-[13px] text-[var(--text-secondary)] mt-0 mb-3">
              State: <span className="font-mono text-[var(--text-primary)]">{driftProj?.drift_state}</span>.
              Skilldeck never overwrites target edits automatically. Choose whether to promote target changes into your vault or revert the target back to the vault copy.
            </p>
            <DiffViewer diff={driftDiff} emptyText="Loading diff..." />
          </div>

          <div className="flex items-center justify-end gap-2 px-5 py-3 border-t border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
            <button
              type="button"
              autoFocus
              onClick={() => driftDialogRef.current?.close()}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={resolving}
              onClick={() => handleResolveDrift('revert')}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--status-warn)] hover:bg-[var(--bg-raised)]"
            >
              Revert target (V → T)
            </button>
            <button
              type="button"
              disabled={resolving}
              onClick={() => handleResolveDrift('promote')}
              className="h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium"
            >
              Promote to vault (T → V)
            </button>
          </div>
        </div>
      </dialog>

      {/* New Skill Native Modal Dialog */}
      <dialog
        ref={newDialogRef}
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-labelledby="new-skill-title"
      >
        <form onSubmit={handleCreateSkill} className="w-[min(520px,92vw)] flex flex-col">
          <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border-hairline)]">
            <h2 id="new-skill-title" className="text-[16px] font-medium text-[var(--text-primary)] m-0">
              Create canonical skill
            </h2>
            <button
              type="button"
              onClick={() => newDialogRef.current?.close()}
              aria-label="Close new skill dialog"
              className="p-1 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <X size={16} strokeWidth={1.5} aria-hidden="true" />
            </button>
          </div>

          <div className="p-5 flex flex-col gap-4">
            {createErr && (
              <div role="alert" className="px-3 py-2 rounded-[6px] border border-[var(--status-danger)] text-[12px] text-[var(--status-danger)]">
                {createErr}
              </div>
            )}

            <div className="flex flex-col gap-1.5">
              <label htmlFor="new-skill-slug" className="text-[13px] font-medium text-[var(--text-primary)]">
                Slug
              </label>
              <input
                id="new-skill-slug"
                type="text"
                required
                autoFocus
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                placeholder="my-skill"
                className="h-9 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[13px] text-[var(--text-primary)]"
              />
            </div>

            <div className="flex flex-col gap-1.5">
              <label htmlFor="new-skill-desc" className="text-[13px] font-medium text-[var(--text-primary)]">
                Description
              </label>
              <textarea
                id="new-skill-desc"
                required
                rows={3}
                value={newDesc}
                onChange={(e) => setNewDesc(e.target.value)}
                placeholder="When the agent should invoke this skill"
                className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[13px] text-[var(--text-primary)]"
              />
            </div>

            <div className="flex items-center gap-5 text-[13px] text-[var(--text-secondary)]">
              <label className="inline-flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={newScripts}
                  onChange={(e) => setNewScripts(e.target.checked)}
                />
                <span>Include scripts/</span>
              </label>
              <label className="inline-flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={newRefs}
                  onChange={(e) => setNewRefs(e.target.checked)}
                />
                <span>Include references/</span>
              </label>
            </div>
          </div>

          <div className="flex items-center justify-end gap-2 px-5 py-3 border-t border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
            <button
              type="button"
              onClick={() => newDialogRef.current?.close()}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={creating}
              className="h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium"
            >
              {creating ? 'Creating...' : 'Create skill'}
            </button>
          </div>
        </form>
      </dialog>
    </section>
  );
};
