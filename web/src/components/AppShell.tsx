import React, { useEffect, useState } from 'react';
import {
  FolderGit2,
  Grid2x2,
  Moon,
  RefreshCw,
  ShieldAlert,
  Sun,
  Monitor,
  Copy,
  Check,
  Download,
  Plug,
} from 'lucide-react';
import type { HealthResponse, ProjectSummary } from '../api/types';

export type NavView = 'matrix' | 'quarantine' | 'workspaces' | 'plugins' | 'inspector';

type ColorSchemeMode = 'dark' | 'light' | 'dark light';

function getStoredScheme(): ColorSchemeMode {
  try {
    const v = localStorage.getItem('skilldeck-color-scheme');
    if (v === 'light' || v === 'dark' || v === 'dark light') return v;
  } catch {
    // ignore storage restriction
  }
  return 'dark';
}

function applyScheme(mode: ColorSchemeMode) {
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (meta) meta.setAttribute('content', mode);
  try {
    localStorage.setItem('skilldeck-color-scheme', mode);
  } catch {
    // ignore
  }
}

export const AppShell: React.FC<{
  view: NavView;
  onNavigate: (view: NavView) => void;
  health: HealthResponse | null;
  pluginsCount: number | null;
  projects: ProjectSummary[];
  scope: 'global' | 'project';
  selectedProjectId: string | null;
  onScopeChange: (scope: 'global' | 'project', projectId: string | null) => void;
  pendingCount: number;
  conflictCount: number;
  busyAction: string | null;
  onReconcile: () => void;
  onCheckUpdates: () => void;
  onSyncPending: () => void;
  onOpenAdopt: () => void;
  statusMessage: string | null;
  children: React.ReactNode;
}> = ({
  view,
  onNavigate,
  health,
  pluginsCount,
  projects,
  scope,
  selectedProjectId,
  onScopeChange,
  pendingCount,
  conflictCount,
  busyAction,
  onReconcile,
  onCheckUpdates,
  onSyncPending,
  onOpenAdopt,
  statusMessage,
  children,
}) => {
  const [scheme, setScheme] = useState<ColorSchemeMode>(getStoredScheme);
  const [copiedHome, setCopiedHome] = useState(false);

  useEffect(() => {
    applyScheme(scheme);
  }, [scheme]);

  const cycleScheme = () => {
    setScheme((prev) => (prev === 'dark' ? 'light' : prev === 'light' ? 'dark light' : 'dark'));
  };

  const copyHome = () => {
    if (!health?.home) return;
    navigator.clipboard?.writeText(health.home).then(() => {
      setCopiedHome(true);
      setTimeout(() => setCopiedHome(false), 1500);
    });
  };

  const navItemClass = (active: boolean) =>
    `w-full flex items-center justify-between gap-2 px-3 h-8 rounded-[6px] text-[13px] transition-colors duration-150 ${
      active
        ? 'bg-[var(--bg-raised)] text-[var(--text-primary)] font-medium border border-[var(--border-hairline)]'
        : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] border border-transparent'
    }`;

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      <a href="#main-content" className="visually-hidden">
        Skip to content
      </a>

      {/* Left Rail */}
      <aside className="w-[220px] shrink-0 flex flex-col justify-between bg-[var(--bg-rail)] border-r border-[var(--border-hairline)] p-3">
        <div className="flex flex-col gap-5">
          <div className="flex items-center justify-between px-2 pt-1">
            <div className="flex items-center gap-2">
              <span className="w-2.5 h-2.5 rounded-[2px] bg-[var(--accent-primary)] inline-block" aria-hidden="true" />
              <span className="text-[15px] font-semibold tracking-tight text-[var(--text-primary)]">
                Skilldeck
              </span>
            </div>
            <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
              v{health?.version ?? '0.1.0'}
            </span>
          </div>

          <nav aria-label="Primary" className="flex flex-col gap-1">
            <button type="button" onClick={() => onNavigate('matrix')} className={navItemClass(view === 'matrix' || view === 'inspector')}>
              <span className="flex items-center gap-2.5">
                <Grid2x2 size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Matrix</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                {health?.skills_count ?? 0}
              </span>
            </button>

            <button type="button" onClick={() => onNavigate('quarantine')} className={navItemClass(view === 'quarantine')}>
              <span className="flex items-center gap-2.5">
                <ShieldAlert size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Quarantine</span>
              </span>
              {(health?.quarantine_count ?? 0) > 0 && (
                <span className="font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] bg-[var(--bg-subtle)] text-[var(--status-warn)] tabular-nums">
                  {health?.quarantine_count}
                </span>
              )}
            </button>

            <button type="button" onClick={() => onNavigate('workspaces')} className={navItemClass(view === 'workspaces')}>
              <span className="flex items-center gap-2.5">
                <FolderGit2 size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Workspaces</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                {projects.length}
              </span>
            </button>

            <button type="button" onClick={() => onNavigate('plugins')} className={navItemClass(view === 'plugins')}>
              <span className="flex items-center gap-2.5">
                <Plug size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Plugins</span>
              </span>
              {pluginsCount !== null && (
                <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                  {pluginsCount}
                </span>
              )}
            </button>

            <button type="button" onClick={onOpenAdopt} className={navItemClass(false)}>
              <span className="flex items-center gap-2.5">
                <Download size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Adopt local</span>
              </span>
            </button>
          </nav>
        </div>

        {/* Bottom Utility Strip */}
        <div className="flex flex-col gap-2 pt-3 border-t border-[var(--border-hairline)]">
          <button
            type="button"
            onClick={copyHome}
            title="Copy SKILLDECK_HOME path"
            className="flex items-center justify-between gap-2 px-2 py-1.5 rounded-[6px] bg-[var(--bg-surface)] border border-[var(--border-hairline)] text-left hover:bg-[var(--bg-subtle)] transition-colors duration-150"
          >
            <span className="font-mono text-[11px] text-[var(--text-muted)] truncate">
              {health?.home ?? '~/.skilldeck'}
            </span>
            {copiedHome ? (
              <Check size={14} strokeWidth={1.5} className="text-[var(--status-synced)] shrink-0" aria-hidden="true" />
            ) : (
              <Copy size={14} strokeWidth={1.5} className="text-[var(--text-muted)] shrink-0" aria-hidden="true" />
            )}
          </button>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={cycleScheme}
              className="flex-1 flex items-center justify-center gap-1.5 h-8 px-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] transition-colors duration-150"
              aria-label={`Color theme: ${scheme}`}
            >
              {scheme === 'dark' ? (
                <Moon size={14} strokeWidth={1.5} aria-hidden="true" />
              ) : scheme === 'light' ? (
                <Sun size={14} strokeWidth={1.5} aria-hidden="true" />
              ) : (
                <Monitor size={14} strokeWidth={1.5} aria-hidden="true" />
              )}
              <span>{scheme === 'dark light' ? 'System' : scheme === 'dark' ? 'Dark' : 'Light'}</span>
            </button>
          </div>
        </div>
      </aside>

      {/* Main Column */}
      <div className="flex-1 flex flex-col min-w-0 overflow-hidden">
        {/* Top Context Bar */}
        <header className="h-12 shrink-0 flex items-center justify-between gap-4 px-5 border-b border-[var(--border-hairline)] bg-[var(--bg-surface)]">
          <div className="flex items-center gap-3 min-w-0">
            <label htmlFor="scope-select" className="text-[12px] text-[var(--text-muted)]">
              Scope
            </label>
            <select
              id="scope-select"
              value={scope === 'global' ? '__global__' : selectedProjectId ?? '__global__'}
              onChange={(e) => {
                const val = e.target.value;
                if (val === '__global__') {
                  onScopeChange('global', null);
                } else {
                  onScopeChange('project', val);
                }
              }}
              className="h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[13px] text-[var(--text-primary)]"
            >
              <option value="__global__">Global vault targets</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  Project: {p.name}
                </option>
              ))}
            </select>

            {statusMessage && (
              <span
                role="status"
                aria-live="polite"
                className="text-[12px] text-[var(--text-secondary)] truncate font-mono"
              >
                {statusMessage}
              </span>
            )}
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={onReconcile}
              disabled={busyAction !== null}
              className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50 transition-colors duration-150"
            >
              <RefreshCw
                size={14}
                strokeWidth={1.5}
                className={busyAction === 'reconcile' ? 'animate-spin' : ''}
                aria-hidden="true"
              />
              <span>Reconcile</span>
              <kbd className="keycap">r</kbd>
            </button>

            <button
              type="button"
              onClick={onCheckUpdates}
              disabled={busyAction !== null}
              className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50 transition-colors duration-150"
            >
              <span>Check updates</span>
            </button>

            <button
              type="button"
              onClick={onSyncPending}
              disabled={busyAction !== null || (pendingCount === 0 && conflictCount === 0)}
              className="inline-flex items-center gap-2 h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium disabled:opacity-40 transition-opacity duration-150"
            >
              <span>
                {conflictCount > 0 && pendingCount === 0
                  ? `${conflictCount} conflict`
                  : `Sync pending (${pendingCount})`}
              </span>
              {conflictCount > 0 && pendingCount > 0 && (
                <span className="font-mono text-[11px] opacity-80">· {conflictCount} blocked</span>
              )}
            </button>
          </div>
        </header>

        <main id="main-content" tabIndex={-1} className="flex-1 overflow-auto p-5">
          {children}
        </main>
      </div>
    </div>
  );
};
