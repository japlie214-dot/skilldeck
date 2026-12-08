import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowUpCircle,
  Eye,
  FolderPlus,
  GitBranch,
  Layers,
  ShieldAlert,
  X,
} from 'lucide-react';
import {
  RUNTIME_DISPLAY,
  pickMostContrastingColor,
  type SkillSourceCopy,
  type UnifiedSkillRow,
} from '../api/grouping';
import { updateCommandText, updateReach, type RowUpdate } from '../api/marketplaceUpdates';
import type { McpServerEntry } from '../api/types';

const INSTALLER_LABEL: Record<string, string> = {
  pip: 'pip',
  uv_tool: 'uv tool',
  npm_global: 'npm -g',
  uvx: 'uvx',
  npx: 'npx',
  script: 'script',
  remote: 'hosted',
  orphan: 'no installer owns it',
  unknown: 'installer unknown',
};

/** One registration's version, whether it starts, and Update when its installer can run one. */
const McpStatusLine: React.FC<{
  e: McpServerEntry;
  updating: boolean;
  onUpdate?: (e: McpServerEntry) => void;
}> = ({ e, updating, onUpdate }) => {
  const s = e.status;
  if (!s) return null;
  const facts = [
    s.installed_version ? `v${s.installed_version}` : null,
    s.package && s.package !== e.name ? s.package : null,
    INSTALLER_LABEL[s.installer] ?? s.installer,
    s.latest_version && s.update_available ? `${s.latest_version} is out` : null,
    s.latest_version && s.update_available === false && s.installed_version ? 'up to date' : null,
  ].filter(Boolean);
  return (
    <div className="flex flex-col gap-0.5">
      <span className="font-mono text-[11px] text-[var(--text-secondary)]">{facts.join(' · ')}</span>
      {s.health === 'fails' && (
        <span className="text-[11px] text-[var(--status-warn)] break-all">
          Won't start: {s.health_detail ?? 'it exited with an error'}
        </span>
      )}
      {s.health === 'starts' && s.health_detail && (
        <span className="font-mono text-[10px] text-[var(--text-muted)] break-all">--version: {s.health_detail}</span>
      )}
      {s.note && <span className="text-[11px] text-[var(--text-muted)]">{s.note}</span>}
      {s.update_available && s.upgrade_command && onUpdate && (
        <button
          type="button"
          disabled={updating}
          onClick={() => onUpdate(e)}
          title={s.upgrade_command}
          className="self-start mt-0.5 inline-flex items-center gap-1 h-6 px-2 rounded-[5px] border border-[var(--status-synced)] text-[var(--status-synced)] text-[11px] font-medium disabled:opacity-50"
        >
          <ArrowUpCircle size={12} aria-hidden="true" />
          {updating ? 'Updating…' : `Update to ${s.latest_version}`}
        </button>
      )}
      {s.update_available && s.upgrade_command && (
        <code className="font-mono text-[10px] text-[var(--text-muted)] break-all">{s.upgrade_command}</code>
      )}
    </div>
  );
};

export interface ActionMenuAnchor {
  row: UnifiedSkillRow;
  x: number;
  y: number;
  triggerEl: HTMLElement | null;
}

function formatCopyLabel(
  copy: SkillSourceCopy,
  allCopies: SkillSourceCopy[],
  showHash: boolean,
): string {
  const rt = RUNTIME_DISPLAY[copy.runtime] ?? copy.runtime;
  const sameRt = allCopies.filter((c) => c.runtime === copy.runtime).length > 1;
  const qualifier = sameRt && copy.qualifier ? ` (${copy.qualifier})` : '';
  const ver = copy.version ? ` v${copy.version}` : '';
  const shortHash = copy.hash.replace(/^sha256:/, '').slice(0, 8);
  return showHash && shortHash ? `${rt}${qualifier}${ver} · ${shortHash}` : `${rt}${qualifier}${ver}`;
}

export const SkillActionMenu: React.FC<{
  anchor: ActionMenuAnchor | null;
  existingGroups: Array<{ name: string; colorHex: string }>;
  busyKey: string | null;
  onClose: () => void;
  onReadSkill: (
    row: UnifiedSkillRow,
    copyOverride?: { path: string; originLabel?: string; initialTab?: 'preview' | 'copies' | 'manifest' | 'security' },
  ) => void;
  onInspectQuarantine: (row: UnifiedSkillRow, sourcePath?: string) => void;
  onAssignGroup: (row: UnifiedSkillRow, groupName: string, colorHex: string) => void;
  onClearGroup: (row: UnifiedSkillRow) => void;
  /** Installed plugin copies behind this row that a marketplace check knows about. */
  updates?: RowUpdate[];
  updatingKey?: string | null;
  onUpdatePlugin?: (u: RowUpdate) => void;
  /** Runs the installer's own upgrade for one MCP registration. */
  onUpdateMcp?: (e: McpServerEntry) => void;
}> = ({
  anchor,
  existingGroups,
  busyKey,
  onClose,
  onReadSkill,
  onInspectQuarantine,
  onAssignGroup,
  onClearGroup,
  updates = [],
  updatingKey = null,
  onUpdatePlugin,
  onUpdateMcp,
}) => {
  const popoverRef = useRef<HTMLDivElement | null>(null);
  const focusGroupRef = useRef<HTMLDivElement | null>(null);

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
      if (Object.hasOwn(HTMLElement.prototype, 'popover') && pop.matches(':popover-open')) {
        pop.hidePopover();
      }
      return;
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

  // Deterministic viewport-clamped positioning anchored to triggerEl's live bounding rect
  useLayoutEffect(() => {
    const pop = popoverRef.current;
    if (!pop || !anchor) return;

    if (Object.hasOwn(HTMLElement.prototype, 'popover')) {
      try {
        if (!pop.matches(':popover-open')) {
          pop.showPopover();
        }
      } catch {
        // Ignore if already open in top layer
      }
    }

    const place = () => {
      const margin = 12;
      const headerSafeTop = 58;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const popRect = pop.getBoundingClientRect();
      const w = Math.max(popRect.width, 300);
      const h = Math.max(popRect.height, 200);

      const trigRect = anchor.triggerEl?.isConnected
        ? anchor.triggerEl.getBoundingClientRect()
        : null;

      const anchorX = anchor.x || (trigRect ? trigRect.left + 48 : margin);
      const left = Math.max(margin, Math.min(vw - w - margin, anchorX - Math.min(48, w / 4)));

      const rowTop = trigRect ? trigRect.top : anchor.y;
      const rowBottom = trigRect ? trigRect.bottom : anchor.y + 36;

      // Prefer opening above the clicked row; flip cleanly below if too close to sticky header
      let top = rowTop - h - 8;
      if (top < headerSafeTop) {
        top = Math.min(vh - h - margin, rowBottom + 8);
      }
      top = Math.max(headerSafeTop, Math.min(vh - h - margin, top));

      pop.style.left = `${Math.round(left)}px`;
      pop.style.top = `${Math.round(top)}px`;
    };

    place();
    const raf = window.requestAnimationFrame(place);
    const onScrollOrResize = () => place();
    window.addEventListener('scroll', onScrollOrResize, true);
    window.addEventListener('resize', onScrollOrResize);
    return () => {
      window.cancelAnimationFrame(raf);
      window.removeEventListener('scroll', onScrollOrResize, true);
      window.removeEventListener('resize', onScrollOrResize);
    };
  }, [anchor, showGroupInput]);

  if (!anchor) {
    return (
      <div
        ref={popoverRef}
        id="skill-row-action-menu"
        {...({ popover: 'auto' } as Record<string, string>)}
        className="hidden"
      />
    );
  }

  const { row } = anchor;
  const copies = row.copies;
  const multiCopies = copies.length > 1;
  const distinctHashes = new Set(copies.map((c) => c.hash).filter(Boolean));
  const copiesDiffer = distinctHashes.size > 1 || row.hasVersionDrift;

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

  const isRecommendedSelected =
    groupColor.toLowerCase() === recommendedColor.toLowerCase();

  return (
    <div
      ref={popoverRef}
      id="skill-row-action-menu"
      {...({ popover: 'auto' } as Record<string, string>)}
      className="skill-action-popover w-[min(350px,calc(100vw-24px))] rounded-[10px] border border-[var(--border-strong)] bg-[var(--bg-surface)] text-[var(--text-primary)] p-1.5"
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
            {row.hasVersionDrift ? ' · version drift' : row.hasHashDivergence ? (row.kind === 'mcp' ? ' · launch differs' : ' · content diff') : ''}
            {row.customGroup ? ` · ${row.customGroup}` : ''}
          </div>
        </div>
        <button
          type="button"
          onClick={closeMenu}
          aria-label="Close actions"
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
        {row.mcpEntries ? (
          <div className="flex flex-col gap-1.5 px-2.5 py-1.5">
            {row.mcpEntries.map((e, idx) => (
              <div key={idx} className="flex flex-col gap-0.5 text-[12px]">
                <span className="text-[var(--text-primary)]">
                  {e.runtime_label}
                  <span className="text-[var(--text-muted)]">
                    {' '}· {e.scope} · {e.transport}
                    {e.enabled ? '' : ' · disabled'}
                    {e.command_found === false ? ' · command not found' : ''}
                  </span>
                </span>
                <code className="font-mono text-[11px] text-[var(--text-secondary)] break-all">
                  {e.command ? [e.command, ...e.args].join(' ') : e.url}
                </code>
                <McpStatusLine
                  e={e}
                  updating={updatingKey === `mcp:${e.runtime}:${e.name}`}
                  onUpdate={onUpdateMcp}
                />
                {(e.env_keys.length > 0 || e.header_keys.length > 0) && (
                  <span className="font-mono text-[10px] text-[var(--text-muted)] break-all">
                    {[...e.env_keys, ...e.header_keys].join(', ')} (values hidden)
                  </span>
                )}
                <span className="font-mono text-[10px] text-[var(--text-muted)] break-all">{e.source_file}</span>
              </div>
            ))}
          </div>
        ) : (
          <>
        {!multiCopies ? (
          <button
            type="button"
            onClick={() => {
              closeMenu();
              onReadSkill(row);
            }}
            className="skill-menu-item"
          >
            <Eye size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <span>Open Inspector Drawer ({row.bodyTokensEst} tok)</span>
          </button>
        ) : (
          <>
            <button
              type="button"
              onClick={() => {
                closeMenu();
                onReadSkill(row, {
                  path: copies[0].path,
                  originLabel: row.originLabel,
                  initialTab: 'copies',
                });
              }}
              className="skill-menu-item"
            >
              <GitBranch size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span>Compare all {copies.length} copies & diffs</span>
            </button>
            {copies.map((copy) => {
              const label = formatCopyLabel(copy, copies, copiesDiffer);
              return (
                <button
                  key={`read:${copy.kind}:${copy.runtime}:${copy.path}`}
                  type="button"
                  onClick={() => {
                    closeMenu();
                    onReadSkill(row, {
                      path: copy.path,
                      originLabel: `${copy.kind} (${label})`,
                      initialTab: 'preview',
                    });
                  }}
                  className="skill-menu-item"
                >
                  <Eye size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                  <span className="truncate">Read {label}</span>
                </button>
              );
            })}
          </>
        )}

        {/* 1-click Read-Only Quarantine Sandbox Copy Inspection */}
        {!multiCopies ? (
          <button
            type="button"
            disabled={busyKey !== null || !row.primaryPath}
            onClick={() => {
              closeMenu();
              onInspectQuarantine(row, row.primaryPath ?? undefined);
            }}
            className="skill-menu-item"
          >
            <ShieldAlert size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <span>Inspect copy in Quarantine (scan)</span>
          </button>
        ) : (
          copies.map((copy) => {
            const label = formatCopyLabel(copy, copies, copiesDiffer);
            return (
              <button
                key={`q:${copy.kind}:${copy.runtime}:${copy.path}`}
                type="button"
                disabled={busyKey !== null}
                onClick={() => {
                  closeMenu();
                  onInspectQuarantine(row, copy.path);
                }}
                className="skill-menu-item"
              >
                <ShieldAlert size={14} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span className="truncate">Quarantine scan ({label})</span>
              </button>
            );
          })
        )}
          </>
        )}

        {updates.length > 0 && (
          <>
            <hr className="my-1 border-0 border-t border-[var(--border-hairline)]" />
            {updates.map((u) => {
              const short = (v: string | null) => (v && /^[0-9a-f]{12,}$/i.test(v) ? v.slice(0, 7) : v);
              const from = short(u.plugin.installed_version) ?? 'installed';
              const to = short(u.plugin.latest_version);
              return u.plugin.update_available ? (
                <button
                  key={u.plugin.plugin_id}
                  type="button"
                  disabled={updatingKey !== null}
                  onClick={() => {
                    closeMenu();
                    onUpdatePlugin?.(u);
                  }}
                  title={`Runs: ${updateCommandText(u.marketplace.harness_id, u.marketplace.name, u.plugin.plugin_id, u.plugin.scope)}`}
                  className="skill-menu-item"
                >
                  <ArrowUpCircle size={14} strokeWidth={1.5} className="text-[var(--status-synced)]" aria-hidden="true" />
                  <span className="min-w-0 flex flex-col">
                    <span className="truncate">
                      {updatingKey === u.plugin.plugin_id ? 'Updating…' : `Update from ${u.marketplace.name}`}
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {' '}
                        {from}
                        {to ? ` → ${to}` : ''}
                      </span>
                    </span>
                    {(() => {
                      const { reaches, untouched } = updateReach(row, u);
                      return (
                        <span className="text-[11px] text-[var(--text-muted)] whitespace-normal">
                          For {reaches.join(' and ')}.
                          {untouched.length > 0 ? ` Not ${untouched.join(', ')}: that copy is separate.` : ''}
                        </span>
                      );
                    })()}
                  </span>
                </button>
              ) : (
                <div
                  key={u.plugin.plugin_id}
                  className="px-2.5 py-1.5 text-[12px] text-[var(--text-muted)]"
                  title={u.plugin.note ?? undefined}
                >
                  {u.plugin.update_available === false
                    ? u.marketplace.catalog_behind
                      ? `Matches your copy of ${u.marketplace.name} (${from}); the catalog itself has new commits`
                      : `Up to date with ${u.marketplace.name} (${from})`
                    : `From ${u.marketplace.name}. ${u.plugin.note ?? "Can't tell if there's an update."}`}
                </div>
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
      </div>
    </div>
  );
};
