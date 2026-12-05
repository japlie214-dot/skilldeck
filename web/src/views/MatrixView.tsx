import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUpRight,
  Download,
  Plus,
  Search,
  Upload,
  X,
} from 'lucide-react';
import { api } from '../api/client';
import type {
  AdoptScanResult,
  DirectoryDiff,
  MatrixResponse,
  MatrixSkillRow,
  ProjectionRecord,
  TargetInfo,
} from '../api/types';
import { BudgetBar } from '../components/BudgetBar';
import { ColumnHeaderHelp } from '../components/ColumnHeaderHelp';
import { DiffViewer } from '../components/DiffViewer';
import { StatusDot, StatusPill, driftTone, riskTone } from '../components/StatusPill';

type FilterChip = 'all' | 'drifted' | 'risks' | 'overlaps' | 'enabled';

export const MatrixView: React.FC<{
  matrix: MatrixResponse | null;
  adoptScan: AdoptScanResult | null;
  refreshing: boolean;
  onRefresh: () => Promise<void>;
  onOpenSkill: (slug: string) => void;
  onGoQuarantine: () => void;
  onNotify: (msg: string) => void;
}> = ({ matrix, adoptScan, refreshing, onRefresh, onOpenSkill, onGoQuarantine, onNotify }) => {
  const [query, setQuery] = useState('');
  const [chip, setChip] = useState<FilterChip>('all');
  const [showAllTargets, setShowAllTargets] = useState(false);
  const [selectedRowIdx, setSelectedRowIdx] = useState<number>(0);
  const [togglingKey, setTogglingKey] = useState<string | null>(null);
  const [adoptingSlug, setAdoptingSlug] = useState<string | null>(null);
  const [conflictPicks, setConflictPicks] = useState<Record<string, string>>({});

  // Drift diff dialog state
  const driftDialogRef = useRef<HTMLDialogElement | null>(null);
  const [driftProj, setDriftProj] = useState<ProjectionRecord | null>(null);
  const [driftDiff, setDriftDiff] = useState<DirectoryDiff | null>(null);
  const [resolving, setResolving] = useState(false);

  // New skill dialog state
  const newDialogRef = useRef<HTMLDialogElement | null>(null);
  const [newName, setNewName] = useState('');
  const [newDesc, setNewDesc] = useState('');
  const [newScripts, setNewScripts] = useState(false);
  const [newRefs, setNewRefs] = useState(false);
  const [creating, setCreating] = useState(false);
  const [createErr, setCreateErr] = useState<string | null>(null);

  const searchRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!adoptScan?.conflicts.length) return;
    setConflictPicks((prev) => {
      const next = { ...prev };
      for (const c of adoptScan.conflicts) {
        if (!next[c.slug] && c.instances[0]) {
          next[c.slug] = c.instances[0].path;
        }
      }
      return next;
    });
  }, [adoptScan]);

  // Light-dismiss fallback for browsers lacking closedby="any"
  useEffect(() => {
    if ('closedBy' in HTMLDialogElement.prototype) return;
    const dialogs = [driftDialogRef.current, newDialogRef.current].filter(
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

  const visibleTargets: TargetInfo[] = useMemo(() => {
    if (!matrix) return [];
    if (showAllTargets) return matrix.targets;
    return matrix.targets.filter((t) => !t.def.secondary || t.detected);
  }, [matrix, showAllTargets]);

  const filteredRows: MatrixSkillRow[] = useMemo(() => {
    if (!matrix) return [];
    const q = query.trim().toLowerCase();
    return matrix.rows.filter((row) => {
      if (q) {
        const match =
          row.skill.slug.toLowerCase().includes(q) ||
          row.skill.description.toLowerCase().includes(q);
        if (!match) return false;
      }
      const projs = Object.values(row.projections);
      if (chip === 'drifted') {
        return projs.some((p) => p.drift_state !== 'synced');
      }
      if (chip === 'risks') {
        return row.skill.risk_grade !== 'clean' && row.skill.risk_grade !== 'low';
      }
      if (chip === 'overlaps') {
        return (
          row.overlap_warnings.length > 0 ||
          matrix.trigger_overlaps.some(
            (o) => o.skill_a === row.skill.slug || o.skill_b === row.skill.slug,
          )
        );
      }
      if (chip === 'enabled') {
        return projs.some((p) => p.enabled);
      }
      return true;
    });
  }, [matrix, query, chip]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') {
        if (e.key === 'Escape') {
          target?.blur();
        }
        return;
      }
      if (
        target?.isContentEditable ||
        target?.closest('.cm-editor, button, a, summary, [role="button"], [role="tab"]')
      ) {
        return;
      }
      if (
        driftDialogRef.current?.open ||
        newDialogRef.current?.open ||
        document.querySelector('dialog:modal')
      ) {
        return;
      }

      if (e.key === '/') {
        e.preventDefault();
        searchRef.current?.focus();
      } else if (e.key === 'j') {
        e.preventDefault();
        setSelectedRowIdx((i) => Math.min(Math.max(0, filteredRows.length - 1), i + 1));
      } else if (e.key === 'k') {
        e.preventDefault();
        setSelectedRowIdx((i) => Math.max(0, i - 1));
      } else if (e.key === 'Enter' && filteredRows[selectedRowIdx]) {
        e.preventDefault();
        onOpenSkill(filteredRows[selectedRowIdx].skill.slug);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [filteredRows, selectedRowIdx, onOpenSkill]);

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

  const handleResolve = async (action: 'promote' | 'revert') => {
    if (!driftProj) return;
    setResolving(true);
    try {
      await api.resolveProjection(driftProj.id, action);
      driftDialogRef.current?.close();
      await onRefresh();
      onNotify(
        action === 'promote'
          ? `Promoted target edits for ${driftProj.skill_slug}`
          : `Reverted ${driftProj.target_id} to vault copy`,
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to resolve drift');
    } finally {
      setResolving(false);
    }
  };

  const handleToggle = async (
    row: MatrixSkillRow,
    target: TargetInfo,
    existing: ProjectionRecord | undefined,
  ) => {
    if (
      existing &&
      (existing.drift_state === 'target_modified' || existing.drift_state === 'conflict')
    ) {
      await openDriftDrawer(existing);
      return;
    }
    const key = `${row.skill.slug}:${target.def.id}`;
    setTogglingKey(key);
    try {
      const nextEnabled = !(existing?.enabled ?? false);
      await api.putProjection({
        skill_slug: row.skill.slug,
        target_id: target.def.id,
        scope: matrix?.scope ?? 'global',
        project_id: matrix?.project_id ?? null,
        enabled: nextEnabled,
        git_exclude: existing?.git_exclude ?? false,
      });
      await onRefresh();
      onNotify(`${nextEnabled ? 'Enabled' : 'Disabled'} ${row.skill.slug} on ${target.def.id}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Toggle failed');
    } finally {
      setTogglingKey(null);
    }
  };

  const handleToggleGitExclude = async (row: MatrixSkillRow) => {
    if (!matrix || matrix.scope !== 'project') return;
    const projs = Object.values(row.projections);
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
          ? `Added ${row.skill.slug} to .git/info/exclude`
          : `Marked ${row.skill.slug} committed`,
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update git exclude');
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
      onOpenSkill(created.slug);
    } catch (err) {
      setCreateErr(err instanceof Error ? err.message : 'Failed to create skill');
    } finally {
      setCreating(false);
    }
  };

  const handleAdoptOne = async (slug: string, chosenPath: string) => {
    setAdoptingSlug(slug);
    try {
      await api.adoptApply([{ slug, chosen_path: chosenPath }], true);
      await onRefresh();
      onNotify(`Adopted '${slug}' into vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : `Failed to adopt ${slug}`);
    } finally {
      setAdoptingSlug(null);
    }
  };

  const handleAdoptAllReady = async () => {
    setAdoptingSlug('__all__');
    try {
      const res = await api.adoptApply([], true);
      await onRefresh();
      onNotify(`Adopted ${res.adopted_slugs.length} local skill(s) into vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Adopt all failed');
    } finally {
      setAdoptingSlug(null);
    }
  };

  const chips: Array<{ id: FilterChip; label: string }> = [
    { id: 'all', label: 'All' },
    { id: 'drifted', label: 'Drifted' },
    { id: 'risks', label: 'Risks' },
    { id: 'overlaps', label: 'Overlaps' },
    { id: 'enabled', label: 'Enabled only' },
  ];

  const readyLocal = adoptScan?.ready ?? [];
  const conflictLocal = adoptScan?.conflicts ?? [];

  return (
    <section
      id="section-matrix"
      tabIndex={-1}
      aria-labelledby="matrix-heading"
      className="flex flex-col gap-4 max-w-[1600px] animate-panel-enter"
    >
      {/* Page Title & Filter Strip */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <h1 id="matrix-heading" className="text-[20px] font-medium tracking-tight text-[var(--text-primary)] m-0">
            Target × Skill matrix
          </h1>
          <span className="font-mono text-[12px] text-[var(--text-muted)] tabular-nums">
            {filteredRows.length} in vault · {readyLocal.length + conflictLocal.length} unmanaged local ·{' '}
            {visibleTargets.length} targets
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
              Search skills
            </label>
            <input
              ref={searchRef}
              id="matrix-search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search skills"
              className="h-8 w-56 pl-8 pr-8 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            />
            <kbd className="keycap absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
              /
            </kbd>
          </div>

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

      {/* Quick Filter Chips */}
      <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Skill filters">
        {chips.map((c) => {
          const active = chip === c.id;
          return (
            <button
              key={c.id}
              type="button"
              onClick={() => setChip(c.id)}
              aria-pressed={active}
              className={`h-7 px-2.5 rounded-[6px] text-[12px] border transition-colors duration-150 ${
                active
                  ? 'bg-[var(--bg-raised)] border-[var(--border-strong)] text-[var(--text-primary)] font-medium'
                  : 'bg-transparent border-[var(--border-hairline)] text-[var(--text-muted)] hover:text-[var(--text-primary)]'
              }`}
            >
              {c.label}
            </button>
          );
        })}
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

      {/* Unmanaged Local Skills Found on Disk (Zero-Friction Adopt) */}
      {(readyLocal.length > 0 || conflictLocal.length > 0) && (
        <div className="rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] overflow-hidden">
          <div className="px-3.5 py-2.5 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Download size={15} strokeWidth={1.5} className="text-[var(--status-warn)]" aria-hidden="true" />
              <span className="text-[13px] font-medium text-[var(--text-primary)]">
                Detected local skills not yet in vault ({readyLocal.length + conflictLocal.length})
              </span>
              <span className="text-[12px] text-[var(--text-muted)]">
                Found directly in your agent directories — adopt to manage and sync across harnesses.
              </span>
            </div>
            {readyLocal.length > 0 && (
              <button
                type="button"
                disabled={adoptingSlug !== null}
                onClick={handleAdoptAllReady}
                className="inline-flex items-center gap-1.5 h-7 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-50"
              >
                <Download size={13} strokeWidth={1.5} aria-hidden="true" />
                <span>
                  {adoptingSlug === '__all__' ? 'Adopting...' : `Adopt all (${readyLocal.length})`}
                </span>
              </button>
            )}
          </div>

          {readyLocal.length > 0 && (
            <div className="divide-y divide-[var(--border-hairline)]">
              {readyLocal.map((group) => {
                const primary = group.instances[0];
                return (
                  <div
                    key={group.slug}
                    className="px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-3 hover:bg-[var(--bg-subtle)]"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                          {group.slug}
                        </span>
                        {group.instances.map((inst) => (
                          <span
                            key={inst.path}
                            className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-secondary)]"
                          >
                            {inst.target_label}
                          </span>
                        ))}
                        {primary && (
                          <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                            ~{primary.body_tokens_est} tok
                          </span>
                        )}
                      </div>
                      {primary?.description && (
                        <p className="text-[12px] text-[var(--text-muted)] m-0 mt-0.5 truncate max-w-[900px]">
                          {primary.description}
                        </p>
                      )}
                      {primary?.path && (
                        <div className="font-mono text-[10px] text-[var(--text-muted)] truncate mt-0.5">
                          {primary.path}
                        </div>
                      )}
                    </div>

                    <button
                      type="button"
                      disabled={adoptingSlug !== null || !primary}
                      onClick={() => primary && handleAdoptOne(group.slug, primary.path)}
                      className="inline-flex items-center gap-1.5 h-7 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50 shrink-0"
                    >
                      <Download size={12} strokeWidth={1.5} aria-hidden="true" />
                      <span>{adoptingSlug === group.slug ? 'Adopting...' : 'Adopt into vault'}</span>
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          {conflictLocal.length > 0 && (
            <div className="p-3.5 border-t border-[var(--border-hairline)] flex flex-col gap-3 bg-[var(--bg-canvas)]">
              <div className="text-[12px] font-medium text-[var(--status-modified)]">
                Divergent copies across runtimes ({conflictLocal.length}) — pick canonical source:
              </div>
              {conflictLocal.map((c) => (
                <div
                  key={c.slug}
                  className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-2"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                      {c.slug}
                    </span>
                    <button
                      type="button"
                      disabled={adoptingSlug !== null || !conflictPicks[c.slug]}
                      onClick={() =>
                        conflictPicks[c.slug] && handleAdoptOne(c.slug, conflictPicks[c.slug])
                      }
                      className="h-7 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] disabled:opacity-50"
                    >
                      {adoptingSlug === c.slug ? 'Adopting...' : 'Adopt selected copy'}
                    </button>
                  </div>
                  <div className="flex flex-col gap-1">
                    {c.instances.map((inst) => (
                      <label key={inst.path} className="flex items-center gap-2 font-mono text-[11px]">
                        <input
                          type="radio"
                          name={`matrix-conflict-${c.slug}`}
                          checked={conflictPicks[c.slug] === inst.path}
                          onChange={() =>
                            setConflictPicks((prev) => ({ ...prev, [c.slug]: inst.path }))
                          }
                        />
                        <span>
                          {inst.target_label}: {inst.path} (~{inst.body_tokens_est} tok)
                        </span>
                      </label>
                    ))}
                  </div>
                  {c.diffs[0] && <DiffViewer diff={c.diffs[0]} />}
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Matrix Table */}
      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-x-auto">
        <table className="w-full border-collapse text-left">
          <caption className="visually-hidden">
            Skill synchronization matrix across local coding agent targets
          </caption>
          <thead>
            <tr className="border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] min-w-[260px]">
                <ColumnHeaderHelp
                  label="Skill"
                  description="Canonical folder slug in ~/.skilldeck/store/, source provenance (local, github, adopted), and trigger description."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[128px]">
                <ColumnHeaderHelp
                  label="Budget"
                  description="Description character count (loaded at session startup; warn > 1,024 ch) and estimated SKILL.md body tokens (loaded on invocation; warn > 5,000 tok)."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[112px]">
                <ColumnHeaderHelp
                  label="Health"
                  description="Highest unsuppressed static security risk grade (clean to critical) plus duplicate-target overlap indicators."
                  details={[
                    'clean / low: read-only or documentation',
                    'medium: scoped shell or raw webhook URLs',
                    'high: unrestricted Bash/Write+WebFetch or eval/credentials',
                    'critical: remote script pipe (curl | sh / iex) or adversarial Unicode',
                  ]}
                />
              </th>
              {matrix?.scope === 'project' && (
                <th scope="col" className="py-2.5 px-3 text-[12px] font-medium text-[var(--text-secondary)] w-[108px]">
                  <ColumnHeaderHelp
                    label="Git visibility"
                    description="Controls whether a project-scoped skill is committed with the repo or hidden locally in <git-common-dir>/info/exclude without editing .gitignore."
                  />
                </th>
              )}
              {visibleTargets.map((t) => (
                <th
                  key={t.def.id}
                  scope="col"
                  className="py-2 px-3 text-[12px] font-medium text-[var(--text-primary)] min-w-[152px] border-l border-[var(--border-hairline)] align-top"
                >
                  <div className="flex flex-col gap-1.5">
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="truncate">{t.def.label}</span>
                      <span
                        className={`font-mono text-[10px] ${
                          t.detected ? 'text-[var(--status-synced)]' : 'text-[var(--text-muted)]'
                        }`}
                      >
                        {t.detected ? 'detected' : 'idle'}
                      </span>
                    </div>
                    <BudgetBar used={t.budget.used_chars} max={t.budget.budget_chars} />
                    <div className="flex items-center justify-between gap-2 text-[10px] text-[var(--text-muted)]">
                      <span>{t.def.supports_hot_reload ? 'Hot reload' : 'Next session'}</span>
                      {t.def.also_reads_targets.length > 0 && (
                        <span title={`Also reads: ${t.def.also_reads_targets.join(', ')}`}>
                          reads +{t.def.also_reads_targets.length}
                        </span>
                      )}
                    </div>
                  </div>
                </th>
              ))}
            </tr>
          </thead>

          <tbody>
            {filteredRows.length === 0 ? (
              <tr>
                <td
                  colSpan={(matrix?.scope === 'project' ? 4 : 3) + visibleTargets.length}
                  className="py-10 px-4 text-center text-[13px] text-[var(--text-muted)]"
                >
                  {refreshing && !matrix ? (
                    'Loading cached workbench snapshot...'
                  ) : readyLocal.length + conflictLocal.length > 0 ? (
                    'Vault matrix is empty. Click Adopt into vault above to start managing and syncing your discovered local skills.'
                  ) : (
                    'No skills match the current filter. Use + New skill, Quarantine Ingest, or stage a Plugin skill below to populate your vault.'
                  )}
                </td>
              </tr>
            ) : (
              filteredRows.map((row, idx) => {
                const isSelected = idx === selectedRowIdx;
                const projs = Object.values(row.projections);
                const isGitExcluded = projs.some((p) => p.git_exclude);
                return (
                  <tr
                    key={row.skill.slug}
                    onClick={() => setSelectedRowIdx(idx)}
                    className={`h-11 border-b border-[var(--border-hairline)] last:border-b-0 transition-colors duration-100 ${
                      isSelected ? 'bg-[var(--bg-subtle)]' : 'hover:bg-[var(--bg-subtle)]'
                    }`}
                  >
                    <td className="px-3 py-1.5 max-w-[340px]">
                      <div className="flex items-center justify-between gap-2">
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onOpenSkill(row.skill.slug);
                          }}
                          className="group inline-flex items-center gap-1.5 font-mono text-[13px] font-medium text-[var(--text-primary)] hover:underline text-left truncate"
                        >
                          <span className="truncate">{row.skill.slug}</span>
                          <ArrowUpRight
                            size={13}
                            strokeWidth={1.5}
                            className="text-[var(--text-muted)] opacity-0 group-hover:opacity-100 shrink-0"
                            aria-hidden="true"
                          />
                        </button>
                        <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)] shrink-0">
                          {row.skill.source_type}
                        </span>
                      </div>
                      <p className="text-[12px] text-[var(--text-muted)] truncate m-0">
                        {row.skill.description}
                      </p>
                    </td>

                    <td className="px-3 py-1.5 font-mono text-[12px] tabular-nums text-[var(--text-secondary)]">
                      <div>{row.skill.description_chars} ch</div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        ~{row.skill.body_tokens_est} tok
                      </div>
                    </td>

                    <td className="px-3 py-1.5">
                      <div className="flex items-center gap-1.5">
                        <StatusPill
                          label={row.skill.risk_grade}
                          tone={riskTone(row.skill.risk_grade)}
                        />
                        {row.overlap_warnings.length > 0 && (
                          <span
                            title={row.overlap_warnings.join('; ')}
                            className="text-[var(--status-warn)]"
                          >
                            <AlertTriangle size={14} strokeWidth={1.5} aria-label="Overlap warning" />
                          </span>
                        )}
                      </div>
                    </td>

                    {matrix?.scope === 'project' && (
                      <td className="px-3 py-1.5">
                        {projs.length > 0 ? (
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              handleToggleGitExclude(row);
                            }}
                            className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-secondary)] hover:bg-[var(--bg-raised)]"
                          >
                            {isGitExcluded ? 'local-only' : 'committed'}
                          </button>
                        ) : (
                          <span className="font-mono text-[11px] text-[var(--text-muted)]">—</span>
                        )}
                      </td>
                    )}

                    {visibleTargets.map((t) => {
                      const proj = row.projections[t.def.id];
                      const enabled = proj?.enabled ?? false;
                      const key = `${row.skill.slug}:${t.def.id}`;
                      const isBusy = togglingKey === key;
                      const isDrifted =
                        proj &&
                        (proj.drift_state === 'target_modified' || proj.drift_state === 'conflict');

                      return (
                        <td
                          key={t.def.id}
                          className="px-3 py-1.5 border-l border-[var(--border-hairline)]"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <button
                              type="button"
                              role="switch"
                              aria-checked={enabled}
                              aria-label={`Toggle ${row.skill.slug} for ${t.def.label}`}
                              disabled={isBusy}
                              onClick={(e) => {
                                e.stopPropagation();
                                handleToggle(row, t, proj);
                              }}
                              className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border transition-colors duration-150 ${
                                enabled
                                  ? 'bg-[var(--accent-primary)] border-[var(--accent-primary)]'
                                  : 'bg-[var(--bg-subtle)] border-[var(--border-strong)]'
                              } ${isBusy ? 'opacity-50' : ''}`}
                            >
                              <span
                                className={`inline-block h-3.5 w-3.5 rounded-full transition-transform duration-150 ${
                                  enabled
                                    ? 'translate-x-4 bg-[var(--accent-primary-text)]'
                                    : 'translate-x-0.5 bg-[var(--text-muted)]'
                                }`}
                              />
                            </button>

                            {proj && (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  if (isDrifted || proj.drift_state !== 'synced') {
                                    openDriftDrawer(proj);
                                  }
                                }}
                                title={`State: ${proj.drift_state} (${proj.sync_mode})`}
                                className="inline-flex items-center gap-1.5 text-[11px] font-mono text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                              >
                                <StatusDot
                                  tone={driftTone(proj.drift_state)}
                                  title={proj.drift_state}
                                />
                                {isDrifted && (
                                  <span className="text-[var(--status-modified)]">diff</span>
                                )}
                              </button>
                            )}
                          </div>
                        </td>
                      );
                    })}
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>

      {/* Drift Diff Native Modal Dialog */}
      <dialog
        ref={driftDialogRef}
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-labelledby="drift-dialog-title"
      >
        <div className="w-[min(740px,92vw)] flex flex-col max-h-[85vh]">
          <div className="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-[var(--border-hairline)]">
            <h1 id="drift-dialog-title" className="text-[16px] font-medium text-[var(--text-primary)] m-0">
              Resolve target drift: {driftProj?.skill_slug} ({driftProj?.target_id})
            </h1>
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
              onClick={() => handleResolve('revert')}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--status-warn)] hover:bg-[var(--bg-raised)]"
            >
              Revert target (V → T)
            </button>
            <button
              type="button"
              disabled={resolving}
              onClick={() => handleResolve('promote')}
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
            <h1 id="new-skill-title" className="text-[16px] font-medium text-[var(--text-primary)] m-0">
              Create canonical skill
            </h1>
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
              <span id="new-skill-slug-hint" className="text-[12px] text-[var(--text-muted)]">
                Lowercase alphanumeric and hyphens, 1–64 chars (e.g. rust-migrations)
              </span>
              <input
                id="new-skill-slug"
                type="text"
                required
                autoFocus
                aria-describedby="new-skill-slug-hint"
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
