import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  Check,
  Download,
  Edit3,
  Eye,
  FolderPlus,
  GitBranch,
  Layers,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import {
  RUNTIME_DISPLAY,
  pickMostContrastingColor,
  type UnifiedSkillRow,
} from '../api/grouping';
import type { PluginSkillEntry, TargetInfo } from '../api/types';

function formatPluginCopyLabel(
  entry: PluginSkillEntry,
  allEntries: PluginSkillEntry[],
  showHash: boolean,
): string {
  const rt = RUNTIME_DISPLAY[entry.runtime] ?? entry.runtime;
  const sameRuntimeCount = allEntries.filter((e) => e.runtime === entry.runtime).length;
  const sourcePart = entry.plugin_id.includes('@')
    ? entry.plugin_id.split('@')[1]?.trim()
    : entry.plugin_name;
  const qualifier = sameRuntimeCount > 1 && sourcePart ? ` (${sourcePart})` : '';
  const shortHash = entry.content_hash.replace(/^sha256:/, '').slice(0, 8);
  return showHash && shortHash ? `${rt}${qualifier} · ${shortHash}` : `${rt}${qualifier}`;
}

export interface ActionMenuAnchor {
  row: UnifiedSkillRow;
  x: number;
  y: number;
  triggerEl: HTMLElement | null;
}

export const SkillActionMenu: React.FC<{
  anchor: ActionMenuAnchor | null;
  targets: TargetInfo[];
  existingGroups: Array<{ name: string; colorHex: string }>;
  busyKey: string | null;
  onClose: () => void;
  onReadSkill: (
    row: UnifiedSkillRow,
    editMode?: boolean,
    pathOverride?: { path: string; originLabel?: string },
  ) => void;
  onAdoptLocal: (row: UnifiedSkillRow) => void;
  onResolveLocalConflict: (row: UnifiedSkillRow) => void;
  onStagePlugin: (row: UnifiedSkillRow, sourcePath?: string) => void;
  onToggleTarget: (row: UnifiedSkillRow, targetId: string) => void;
  onOpenDrift: (row: UnifiedSkillRow, targetId: string) => void;
  onDeleteVaultSkill: (slug: string) => void;
  onAssignGroup: (row: UnifiedSkillRow, groupName: string, colorHex: string) => void;
  onClearGroup: (row: UnifiedSkillRow) => void;
}> = ({
  anchor,
  targets,
  existingGroups,
  busyKey,
  onClose,
  onReadSkill,
  onAdoptLocal,
  onResolveLocalConflict,
  onStagePlugin,
  onToggleTarget,
  onOpenDrift,
  onDeleteVaultSkill,
  onAssignGroup,
  onClearGroup,
}) => {
  const popoverRef = useRef<HTMLDivElement | null>(null);
  const focusGroupRef = useRef<HTMLDivElement | null>(null);
  const anchorElRef = useRef<HTMLSpanElement | null>(null);

  const recommendedColor = useMemo(() => {
    const otherGroupColors = existingGroups
      .filter((g) => g.name !== anchor?.row.customGroup)
      .map((g) => g.colorHex);
    return pickMostContrastingColor(otherGroupColors);
  }, [existingGroups, anchor?.row.customGroup]);

  const [groupInput, setGroupInput] = useState('');
  const [groupColor, setGroupColor] = useState<string>(recommendedColor);
  const [showGroupInput, setShowGroupInput] = useState(false);

  useEffect(() => {
    if (!anchor) return;
    setGroupInput(anchor.row.customGroup ?? '');
    setGroupColor(anchor.row.customColorHex ?? recommendedColor);
    setShowGroupInput(false);
  }, [anchor, recommendedColor]);

  useEffect(() => {
    const pop = popoverRef.current;
    if (!pop) return;

    if (!anchor) {
      if (pop.matches(':popover-open')) {
        pop.hidePopover();
      }
      return;
    }

    const supportsPopover = Object.hasOwn(HTMLElement.prototype, 'popover');
    if (supportsPopover) {
      try {
        if (!pop.matches(':popover-open')) {
          (pop as HTMLElement & { showPopover: (opts?: { source?: HTMLElement }) => void }).showPopover({
            source: anchorElRef.current ?? undefined,
          });
        }
      } catch {
        // Ignore if browser already opened top layer
      }
    }

    const onToggle = (ev: Event) => {
      const e = ev as ToggleEvent;
      if (e.newState === 'closed') {
        anchor.triggerEl?.focus({ preventScroll: true });
        onClose();
      }
    };
    pop.addEventListener('toggle', onToggle);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        if (pop.matches(':popover-open')) pop.hidePopover();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);

    return () => {
      pop.removeEventListener('toggle', onToggle);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [anchor, onClose]);

  // Arrow-key + Home/End fallback when browser lacks native focusgroup (Modern Web Guidance menu)
  useEffect(() => {
    const fg = focusGroupRef.current;
    if (!fg || !anchor) return;
    if ('focusGroup' in HTMLElement.prototype) return;

    fg.setAttribute('role', 'menu');
    fg.querySelectorAll('button:not([role])').forEach((btn) => {
      btn.setAttribute('role', 'menuitem');
    });

    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement | null)?.tagName === 'INPUT') return;
      if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return;
      const items = Array.from(fg.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
      if (items.length === 0) return;
      const current = items.indexOf(document.activeElement as HTMLButtonElement);
      const next =
        e.key === 'Home'
          ? 0
          : e.key === 'End'
            ? items.length - 1
            : (current + (e.key === 'ArrowUp' ? -1 : 1) + items.length) % items.length;
      e.preventDefault();
      e.stopImmediatePropagation();
      items[next]?.focus({ preventScroll: true });
    };
    fg.addEventListener('keydown', onKey, true);
    return () => fg.removeEventListener('keydown', onKey, true);
  }, [anchor, showGroupInput]);

  useLayoutEffect(() => {
    const pop = popoverRef.current;
    if (!pop || !anchor) return;

    if (anchorElRef.current) {
      anchorElRef.current.style.left = `${anchor.x}px`;
      anchorElRef.current.style.top = `${Math.max(8, anchor.y - 6)}px`;
    }

    const supportsAnchorPos =
      typeof CSS !== 'undefined' &&
      typeof CSS.supports === 'function' &&
      CSS.supports('position-area: block-start');

    if (supportsAnchorPos) return;

    const margin = 12;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const rect = pop.getBoundingClientRect();
    const w = Math.max(rect.width, 280);
    const h = Math.max(rect.height, 180);

    let left = anchor.x - Math.min(48, w / 4);
    left = Math.max(margin, Math.min(vw - w - margin, left));

    const fitsAbove = anchor.y - h - 10 >= margin;
    const top = fitsAbove
      ? anchor.y - h - 10
      : Math.min(vh - h - margin, anchor.y + 10);

    pop.style.left = `${Math.round(left)}px`;
    pop.style.top = `${Math.round(Math.max(margin, top))}px`;
  }, [anchor, showGroupInput]);

  if (!anchor) {
    return (
      <>
        <span ref={anchorElRef} className="skill-menu-anchor" aria-hidden="true" />
        <div
          ref={popoverRef}
          id="skill-row-action-menu"
          {...({ popover: 'auto' } as Record<string, string>)}
          className="hidden"
        />
      </>
    );
  }

  const { row } = anchor;
  const visibleTargets = targets.filter((t) => !t.def.secondary || t.detected);
  const driftedProj =
    row.kind === 'vault'
      ? Object.values(row.targetCells).find(
          (c) =>
            c.projection &&
            (c.projection.drift_state === 'target_modified' ||
              c.projection.drift_state === 'conflict'),
        )?.projection
      : undefined;

  const closeMenu = () => {
    const pop = popoverRef.current;
    if (pop && pop.matches(':popover-open')) {
      pop.hidePopover();
    }
    onClose();
  };

  const submitCustomGroup = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = groupInput.trim();
    if (!trimmed) return;
    onAssignGroup(row, trimmed, groupColor);
    closeMenu();
  };

  const pluginCopies = row.pluginEntries ?? [];
  const multiPluginCopies = pluginCopies.length > 1;
  const distinctPluginHashes = new Set(pluginCopies.map((p) => p.content_hash).filter(Boolean));
  const pluginCopiesDiffer = distinctPluginHashes.size > 1 || (row.kind === 'vault' && row.hasHashDivergence);

  const isRecommendedSelected =
    groupColor.toLowerCase() === recommendedColor.toLowerCase();

  return (
    <>
      <span ref={anchorElRef} className="skill-menu-anchor" aria-hidden="true" />
      <div
        ref={popoverRef}
        id="skill-row-action-menu"
        {...({ popover: 'auto' } as Record<string, string>)}
        className="skill-action-popover w-[min(330px,calc(100vw-24px))] rounded-[10px] border border-[var(--border-strong)] bg-[var(--bg-surface)] text-[var(--text-primary)] p-1.5"
      >
        {/* Header strip */}
        <div className="px-2.5 py-2 border-b border-[var(--border-hairline)] flex items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span className="font-mono text-[13px] font-semibold truncate">{row.slug}</span>
              <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
                {row.originLabel}
              </span>
            </div>
            <div className="text-[11px] text-[var(--text-muted)] truncate mt-0.5">
              {row.creator}
              {row.runtimeLabel ? ` · ${row.runtimeLabel}` : ''}
              {row.hasHashDivergence && row.copyCount > 1 ? ' · copies differ' : ''}
              {row.customGroup ? ` · ${row.customGroup}` : ''}
            </div>
          </div>
          <button
            type="button"
            onClick={closeMenu}
            aria-label="Close skill actions"
            className="p-1 rounded-[4px] text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)]"
          >
            <X size={13} strokeWidth={1.5} aria-hidden="true" />
          </button>
        </div>

        <div
          ref={focusGroupRef}
          {...({ focusgroup: 'menu nomemory' } as Record<string, string>)}
          aria-label={`Actions for ${row.slug}`}
          className="flex flex-col py-1 text-[13px]"
        >
          {(!multiPluginCopies || row.kind === 'vault') && (
            <button
              type="button"
              onClick={() => {
                closeMenu();
                onReadSkill(row, false);
              }}
              className="skill-menu-item"
            >
              <Eye size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span>
                {row.kind === 'vault' && pluginCopies.length > 0
                  ? `Read Vault copy (${row.bodyTokensEst} tok)`
                  : `Read skill & files (${row.bodyTokensEst} tok)`}
              </span>
            </button>
          )}

          {(multiPluginCopies || (row.kind === 'vault' && pluginCopies.length > 0)) &&
            pluginCopies.map((entry) => {
              const label = formatPluginCopyLabel(entry, pluginCopies, pluginCopiesDiffer);
              return (
                <button
                  key={`read:${entry.runtime}:${entry.plugin_id}:${entry.skill_dir}`}
                  type="button"
                  onClick={() => {
                    closeMenu();
                    onReadSkill(row, false, {
                      path: entry.skill_dir,
                      originLabel: `Plugin (${label})`,
                    });
                  }}
                  className="skill-menu-item"
                >
                  <Eye size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                  <span className="truncate">Read {label}</span>
                </button>
              );
            })}

          {row.kind === 'vault' && (
            <button
              type="button"
              onClick={() => {
                closeMenu();
                onReadSkill(row, true);
              }}
              className="skill-menu-item"
            >
              <Edit3 size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span>Edit SKILL.md & triggers</span>
            </button>
          )}

          {row.kind === 'local' && (
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={() => {
                closeMenu();
                onAdoptLocal(row);
              }}
              className="skill-menu-item text-[var(--status-synced)] font-medium"
            >
              <Download size={14} strokeWidth={1.5} aria-hidden="true" />
              <span>Adopt into Vault (manage & sync)</span>
            </button>
          )}

          {row.kind === 'local_conflict' && (
            <button
              type="button"
              onClick={() => {
                closeMenu();
                onResolveLocalConflict(row);
              }}
              className="skill-menu-item text-[var(--status-modified)] font-medium"
            >
              <GitBranch size={14} strokeWidth={1.5} aria-hidden="true" />
              <span>Compare & pick canonical local copy</span>
            </button>
          )}

          {pluginCopies.length === 1 && (
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={() => {
                closeMenu();
                onStagePlugin(row, pluginCopies[0].skill_dir);
              }}
              className="skill-menu-item"
            >
              <Upload size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span>Copy to Quarantine (fork to Vault)</span>
            </button>
          )}

          {multiPluginCopies &&
            pluginCopies.map((entry) => {
              const label = formatPluginCopyLabel(entry, pluginCopies, pluginCopiesDiffer);
              return (
                <button
                  key={`stage:${entry.runtime}:${entry.plugin_id}:${entry.skill_dir}`}
                  type="button"
                  disabled={busyKey !== null}
                  onClick={() => {
                    closeMenu();
                    onStagePlugin(row, entry.skill_dir);
                  }}
                  className="skill-menu-item"
                >
                  <Upload size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                  <span className="truncate">Fork to Quarantine ({label})</span>
                </button>
              );
            })}

          {driftedProj && (
            <button
              type="button"
              onClick={() => {
                closeMenu();
                onOpenDrift(row, driftedProj.target_id);
              }}
              className="skill-menu-item text-[var(--status-modified)]"
            >
              <GitBranch size={14} strokeWidth={1.5} aria-hidden="true" />
              <span>Inspect drift ({driftedProj.target_id})</span>
            </button>
          )}

          {row.kind === 'vault' && visibleTargets.length > 0 && (
            <>
              <hr className="my-1 border-0 border-t border-[var(--border-hairline)]" />
              <div className="px-2.5 py-1 text-[10px] font-mono uppercase tracking-wide text-[var(--text-muted)]">
                Sync targets
              </div>
              {visibleTargets.map((t) => {
                const enabled = row.targetCells[t.def.id]?.projection?.enabled ?? false;
                return (
                  <button
                    key={t.def.id}
                    type="button"
                    role="menuitemcheckbox"
                    aria-checked={enabled}
                    onClick={() => onToggleTarget(row, t.def.id)}
                    className="skill-menu-item justify-between"
                  >
                    <span className="truncate">{t.def.label}</span>
                    {enabled && (
                      <Check size={13} strokeWidth={2} className="text-[var(--status-synced)] shrink-0" aria-hidden="true" />
                    )}
                  </button>
                );
              })}
            </>
          )}

          {/* Custom Color-Coded Group Assignment (2 Dots Only: Recommended Contrast + RGB Wheel) */}
          <hr className="my-1 border-0 border-t border-[var(--border-hairline)]" />
          <div className="px-2.5 py-1 flex items-center justify-between text-[10px] font-mono uppercase tracking-wide text-[var(--text-muted)]">
            <span className="inline-flex items-center gap-1">
              <Layers size={11} strokeWidth={1.5} aria-hidden="true" />
              <span>My group</span>
            </span>
            {row.customGroup && (
              <button
                type="button"
                onClick={() => {
                  onClearGroup(row);
                  closeMenu();
                }}
                className="text-[10px] underline hover:text-[var(--text-primary)] normal-case"
              >
                Remove from group
              </button>
            )}
          </div>

          {existingGroups.length > 0 && (
            <div className="flex flex-wrap gap-1 px-2 py-1">
              {existingGroups.map((g) => {
                const active = row.customGroup === g.name;
                return (
                  <button
                    key={g.name}
                    type="button"
                    onClick={() => {
                      onAssignGroup(row, g.name, g.colorHex);
                      closeMenu();
                    }}
                    style={{ '--group-color': g.colorHex } as React.CSSProperties}
                    className={`grp-dynamic-badge inline-flex items-center gap-1 px-2 py-0.5 rounded-[4px] text-[11px] font-medium border ${
                      active ? 'ring-1 ring-[var(--text-primary)]' : ''
                    }`}
                  >
                    <span>{g.name}</span>
                  </button>
                );
              })}
            </div>
          )}

          {!showGroupInput ? (
            <button
              type="button"
              onClick={() => setShowGroupInput(true)}
              className="skill-menu-item"
            >
              <FolderPlus size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span>{row.customGroup ? 'Edit group or color…' : 'New group…'}</span>
            </button>
          ) : (
            <form onSubmit={submitCustomGroup} className="px-2 py-1.5 flex flex-col gap-2">
              <div className="flex items-center gap-1.5">
                <input
                  type="text"
                  autoFocus
                  value={groupInput}
                  onChange={(e) => setGroupInput(e.target.value)}
                  placeholder="Group name…"
                  className="flex-1 min-w-0 h-7 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[12px] text-[var(--text-primary)]"
                />
                <button
                  type="submit"
                  disabled={!groupInput.trim()}
                  className="h-7 px-2.5 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[11px] font-medium disabled:opacity-40"
                >
                  Save
                </button>
              </div>

              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2.5">
                  {/* Dot 1: Highest-contrast recommended color vs existing groups */}
                  <button
                    type="button"
                    onClick={() => setGroupColor(recommendedColor)}
                    title={`Recommended highest-contrast color (${recommendedColor})`}
                    aria-label={`Recommended contrasting color ${recommendedColor}`}
                    aria-pressed={isRecommendedSelected}
                    style={{ backgroundColor: recommendedColor }}
                    className={`w-5 h-5 rounded-full border border-[var(--border-strong)] ${
                      isRecommendedSelected
                        ? 'ring-2 ring-offset-2 ring-offset-[var(--bg-surface)] ring-[var(--text-primary)]'
                        : 'opacity-85 hover:opacity-100'
                    }`}
                  />

                  {/* Dot 2: Full RGB color picker wheel */}
                  <label
                    title={`Open full RGB color picker (selected: ${groupColor})`}
                    className={`rgb-wheel-dot ${
                      !isRecommendedSelected
                        ? 'ring-2 ring-offset-2 ring-offset-[var(--bg-surface)] ring-[var(--text-primary)]'
                        : 'opacity-90 hover:opacity-100'
                    }`}
                  >
                    <input
                      type="color"
                      aria-label="Choose custom RGB color"
                      value={groupColor}
                      onChange={(e) => setGroupColor(e.target.value)}
                    />
                  </label>
                </div>

                <span className="inline-flex items-center gap-1.5 font-mono text-[11px] text-[var(--text-muted)]">
                  <span
                    className="w-2.5 h-2.5 rounded-full border border-[var(--border-hairline)]"
                    style={{ backgroundColor: groupColor }}
                    aria-hidden="true"
                  />
                  <span>{groupColor}</span>
                </span>
              </div>
            </form>
          )}

          {row.kind === 'vault' && (
            <>
              <hr className="my-1 border-0 border-t border-[var(--border-hairline)]" />
              <button
                type="button"
                onClick={() => {
                  closeMenu();
                  onDeleteVaultSkill(row.slug);
                }}
                className="skill-menu-item text-[var(--status-danger)]"
              >
                <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
                <span>Delete from Vault</span>
              </button>
            </>
          )}
        </div>
      </div>
    </>
  );
};
