import React, { useEffect, useRef, useState } from 'react';
import {
  Check,
  Copy,
  FolderGit2,
  Grid2x2,
  Monitor,
  Moon,
  Plug,
  RefreshCw,
  ShieldAlert,
  Sun,
} from 'lucide-react';
import { formatElapsedSince } from '../api/cache';
import type { HealthResponse, ProjectSummary } from '../api/types';

export type WorkbenchSectionId =
  | 'section-matrix'
  | 'section-plugins'
  | 'section-quarantine'
  | 'section-workspaces';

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
  health: HealthResponse | null;
  localAdoptCount: number;
  pluginsCount: number;
  projects: ProjectSummary[];
  scope: 'global' | 'project';
  selectedProjectId: string | null;
  onScopeChange: (scope: 'global' | 'project', projectId: string | null) => void;
  pendingCount: number;
  conflictCount: number;
  cachedAt: string | null;
  fromCache: boolean;
  backgroundRefreshing: boolean;
  busyAction: string | null;
  onRefresh: () => void;
  onCheckUpdates: () => void;
  onSyncPending: () => void;
  statusMessage: string | null;
  children: React.ReactNode;
}> = ({
  health,
  localAdoptCount,
  pluginsCount,
  projects,
  scope,
  selectedProjectId,
  onScopeChange,
  pendingCount,
  conflictCount,
  cachedAt,
  fromCache,
  backgroundRefreshing,
  busyAction,
  onRefresh,
  onCheckUpdates,
  onSyncPending,
  statusMessage,
  children,
}) => {
  const [scheme, setScheme] = useState<ColorSchemeMode>(getStoredScheme);
  const [copiedHome, setCopiedHome] = useState(false);
  const [activeSection, setActiveSection] = useState<WorkbenchSectionId>('section-matrix');
  const [nowTick, setNowTick] = useState(() => Date.now());
  const mainRef = useRef<HTMLElement | null>(null);
  const navRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    applyScheme(scheme);
  }, [scheme]);

  // Refresh relative "Cached X ago" label cleanly every 15s
  useEffect(() => {
    const id = window.setInterval(() => setNowTick(Date.now()), 15_000);
    return () => window.clearInterval(id);
  }, []);

  // Scrollspy with native scroll-target-group + IntersectionObserver fallback
  useEffect(() => {
    const mainEl = mainRef.current;
    const navEl = navRef.current;
    if (!mainEl || !navEl) return;

    const supportsNativeScrollTarget =
      typeof CSS !== 'undefined' &&
      typeof CSS.supports === 'function' &&
      CSS.supports('scroll-target-group', 'auto');

    if (supportsNativeScrollTarget) {
      const syncAria = () => {
        const current = navEl.querySelector<HTMLAnchorElement>('a:target-current');
        if (!current) return;
        const href = current.getAttribute('href')?.replace(/^#/, '') as
          | WorkbenchSectionId
          | undefined;
        if (href) setActiveSection(href);
      };
      syncAria();
      mainEl.addEventListener('scrollend', syncAria);
      return () => mainEl.removeEventListener('scrollend', syncAria);
    }

    const sectionIds: WorkbenchSectionId[] = [
      'section-matrix',
      'section-plugins',
      'section-quarantine',
      'section-workspaces',
    ];
    const sections = sectionIds
      .map((id) => document.getElementById(id))
      .filter((el): el is HTMLElement => el !== null);

    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            setActiveSection(entry.target.id as WorkbenchSectionId);
          }
        }
      },
      { root: mainEl, rootMargin: '-15% 0px -70% 0px', threshold: 0 },
    );
    sections.forEach((sec) => observer.observe(sec));
    return () => observer.disconnect();
  }, []);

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

  const jumpToSection = (e: React.MouseEvent<HTMLAnchorElement>, id: WorkbenchSectionId) => {
    e.preventDefault();
    setActiveSection(id);
    const el = document.getElementById(id);
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      el.focus({ preventScroll: true });
    }
  };

  const navLinkClass = (id: WorkbenchSectionId) => {
    const active = activeSection === id;
    return `w-full flex items-center justify-between gap-2 px-3 h-8 rounded-[6px] text-[13px] no-underline transition-colors duration-150 border ${
      active
        ? 'target-current bg-[var(--bg-raised)] text-[var(--text-primary)] font-medium border-[var(--border-hairline)]'
        : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] border-transparent'
    }`;
  };

  const cacheAgeLabel = formatElapsedSince(cachedAt, nowTick);

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      <a href="#main-content" className="visually-hidden">
        Skip to content
      </a>

      {/* Left Rail */}
      <aside className="w-[228px] shrink-0 flex flex-col justify-between bg-[var(--bg-rail)] border-r border-[var(--border-hairline)] p-3">
        <div className="flex flex-col gap-5">
          <div className="flex items-center justify-between px-2 pt-1">
            <div className="flex items-center gap-2">
              <span
                className="w-2.5 h-2.5 rounded-[2px] bg-[var(--accent-primary)] inline-block"
                aria-hidden="true"
              />
              <span className="text-[15px] font-semibold tracking-tight text-[var(--text-primary)]">
                Skilldeck
              </span>
            </div>
            <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
              v{health?.version ?? '0.3.0'}
            </span>
          </div>

          <nav
            ref={navRef}
            aria-label="Workbench sections"
            className="workbench-scroll-nav flex flex-col gap-1"
          >
            <a
              href="#section-matrix"
              aria-current={activeSection === 'section-matrix' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-matrix')}
              className={navLinkClass('section-matrix')}
            >
              <span className="flex items-center gap-2.5">
                <Grid2x2 size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Matrix</span>
              </span>
              <span className="flex items-center gap-1 font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                <span>{health?.skills_count ?? 0}</span>
                {localAdoptCount > 0 && (
                  <span
                    className="px-1 rounded-[4px] bg-[var(--bg-subtle)] text-[var(--status-warn)]"
                    title={`${localAdoptCount} unmanaged local skill(s) ready to adopt`}
                  >
                    +{localAdoptCount}
                  </span>
                )}
              </span>
            </a>

            <a
              href="#section-plugins"
              aria-current={activeSection === 'section-plugins' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-plugins')}
              className={navLinkClass('section-plugins')}
            >
              <span className="flex items-center gap-2.5">
                <Plug size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Plugins</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                {pluginsCount}
              </span>
            </a>

            <a
              href="#section-quarantine"
              aria-current={activeSection === 'section-quarantine' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-quarantine')}
              className={navLinkClass('section-quarantine')}
            >
              <span className="flex items-center gap-2.5">
                <ShieldAlert size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Quarantine</span>
              </span>
              {(health?.quarantine_count ?? 0) > 0 ? (
                <span className="font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] bg-[var(--bg-subtle)] text-[var(--status-warn)] tabular-nums">
                  {health?.quarantine_count}
                </span>
              ) : (
                <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">0</span>
              )}
            </a>

            <a
              href="#section-workspaces"
              aria-current={activeSection === 'section-workspaces' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-workspaces')}
              className={navLinkClass('section-workspaces')}
            >
              <span className="flex items-center gap-2.5">
                <FolderGit2 size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Workspaces</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                {projects.length}
              </span>
            </a>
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

          <button
            type="button"
            onClick={cycleScheme}
            className="flex items-center justify-center gap-1.5 h-8 px-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] transition-colors duration-150"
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
      </aside>

      {/* Main Column */}
      <div className="flex-1 flex flex-col min-w-0 overflow-hidden">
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

            <span
              className="hidden sm:inline-flex items-center gap-1.5 px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] font-mono text-[11px] text-[var(--text-muted)] tabular-nums shrink-0"
              title={
                cachedAt
                  ? `Snapshot timestamp: ${cachedAt}${fromCache ? ' (served from cache)' : ''}`
                  : 'Waiting for first background scan'
              }
            >
              {backgroundRefreshing && (
                <span
                  className="w-1.5 h-1.5 rounded-full bg-[var(--status-warn)] animate-pulse"
                  aria-hidden="true"
                />
              )}
              <span>
                {backgroundRefreshing
                  ? cachedAt
                    ? `Updating in background · cached ${cacheAgeLabel}`
                    : 'Retrieving initial data in background…'
                  : `Cached ${cacheAgeLabel}`}
              </span>
            </span>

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
              onClick={onRefresh}
              disabled={busyAction !== null}
              title="Keep displaying cached data while updating targets, drift, local skills, and plugins in the background"
              className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50 transition-colors duration-150"
            >
              <RefreshCw
                size={14}
                strokeWidth={1.5}
                className={backgroundRefreshing ? 'animate-spin' : ''}
                aria-hidden="true"
              />
              <span>Refresh</span>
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

        <main
          id="main-content"
          ref={mainRef}
          tabIndex={0}
          aria-label="Unified Skilldeck workbench"
          className="flex-1 overflow-auto p-5 scroll-smooth"
        >
          {children}
        </main>
      </div>
    </div>
  );
};
