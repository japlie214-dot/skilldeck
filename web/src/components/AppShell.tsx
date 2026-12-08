import React, { useEffect, useRef, useState } from 'react';
import {
  Check,
  Copy,
  FolderGit2,
  Grid2x2,
  Monitor,
  Moon,
  Plus,
  RefreshCw,
  Server,
  ShieldAlert,
  ShieldCheck,
  Sun,
  Trash2,
  X,
} from 'lucide-react';
import { formatElapsedSince } from '../api/cache';
import type { HealthResponse, ProjectSummary, ToolVersionRecord } from '../api/types';

export type WorkbenchSectionId =
  | 'section-inventory'
  | 'section-mcp'
  | 'section-security'
  | 'section-quarantine';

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
  totalSkillsCount: number;
  securityIssueCount: number;
  mcpCount?: number;
  toolVersions: ToolVersionRecord[];
  projects: ProjectSummary[];
  scope: 'global' | 'project';
  selectedProjectId: string | null;
  onScopeChange: (scope: 'global' | 'project', projectId: string | null) => void;
  onAddProject: (path: string) => Promise<void>;
  onDeleteProject: (id: string) => Promise<void>;
  cachedAt: string | null;
  fromCache: boolean;
  backgroundRefreshing: boolean;
  busyAction: string | null;
  onRefresh: () => void;
  statusMessage: string | null;
  children: React.ReactNode;
}> = ({
  health,
  totalSkillsCount,
  securityIssueCount,
  mcpCount = 0,
  toolVersions,
  projects,
  scope,
  selectedProjectId,
  onScopeChange,
  onAddProject,
  onDeleteProject,
  cachedAt,
  fromCache,
  backgroundRefreshing,
  busyAction,
  onRefresh,
  statusMessage,
  children,
}) => {
  const [scheme, setScheme] = useState<ColorSchemeMode>(getStoredScheme);
  const [copiedHome, setCopiedHome] = useState(false);
  const [activeSection, setActiveSection] = useState<WorkbenchSectionId>('section-inventory');
  const [nowTick, setNowTick] = useState(() => Date.now());
  const [justUpdated, setJustUpdated] = useState(false);
  const [showProjMgr, setShowProjMgr] = useState(false);
  const [projPathInput, setProjPathInput] = useState('');
  const [addingProj, setAddingProj] = useState(false);
  const [vaultNoticeDismissed, setVaultNoticeDismissed] = useState(() => {
    try {
      return localStorage.getItem('skilldeck-v06-vault-notice-dismissed') === '1';
    } catch {
      return false;
    }
  });

  const prevCachedAtRef = useRef<string | null>(cachedAt);

  useEffect(() => {
    applyScheme(scheme);
  }, [scheme]);

  useEffect(() => {
    if (cachedAt && prevCachedAtRef.current && cachedAt !== prevCachedAtRef.current) {
      setJustUpdated(true);
      const t = window.setTimeout(() => setJustUpdated(false), 3000);
      prevCachedAtRef.current = cachedAt;
      return () => window.clearTimeout(t);
    }
    prevCachedAtRef.current = cachedAt;
  }, [cachedAt]);

  useEffect(() => {
    const id = window.setInterval(() => setNowTick(Date.now()), 15_000);
    return () => window.clearInterval(id);
  }, []);

  // Scrollspy over document scroll (never an overflow-hidden root trap)
  useEffect(() => {
    const sectionIds: WorkbenchSectionId[] = [
      'section-inventory',
      'section-mcp',
      'section-security',
      'section-quarantine',
    ];
    const sections = sectionIds
      .map((id) => document.getElementById(id))
      .filter((el): el is HTMLElement => el !== null);

    if (sections.length === 0) return;

    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            setActiveSection(entry.target.id as WorkbenchSectionId);
          }
        }
      },
      { rootMargin: '-20% 0px -68% 0px', threshold: 0 },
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
      window.history.replaceState({}, '', `#${id}`);
    }
  };

  const dismissVaultNotice = () => {
    setVaultNoticeDismissed(true);
    try {
      localStorage.setItem('skilldeck-v06-vault-notice-dismissed', '1');
    } catch {
      // ignore
    }
  };

  const handleProjSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = projPathInput.trim();
    if (!trimmed) return;
    setAddingProj(true);
    try {
      await onAddProject(trimmed);
      setProjPathInput('');
    } finally {
      setAddingProj(false);
    }
  };

  const navLinkClass = (id: WorkbenchSectionId) => {
    const active = activeSection === id;
    return `w-full flex items-center justify-between gap-2 px-3 h-8 rounded-[6px] text-[13px] no-underline transition-colors duration-150 border ${
      active
        ? 'bg-[var(--bg-raised)] text-[var(--text-primary)] font-medium border-[var(--border-hairline)]'
        : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] hover:text-[var(--text-primary)] border-transparent'
    }`;
  };

  const cacheAgeLabel = formatElapsedSince(cachedAt, nowTick);
  const installedToolsCount = toolVersions.filter((t) => Boolean(t.installed_version)).length;
  const hasUpdatesAvailable = toolVersions.some((t) => t.status === 'update_available');

  return (
    <div className="flex min-h-dvh w-full bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      <a href="#main-content" className="visually-hidden">
        Skip to content
      </a>

      {/* Sticky Left Rail */}
      <aside className="w-[210px] shrink-0 sticky top-0 h-dvh flex flex-col justify-between bg-[var(--bg-rail)] border-r border-[var(--border-hairline)] p-3">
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
              v{health?.version ?? '0.6.0'}
            </span>
          </div>

          <nav aria-label="Workbench sections" className="flex flex-col gap-1">
            <a
              href="#section-inventory"
              aria-current={activeSection === 'section-inventory' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-inventory')}
              className={navLinkClass('section-inventory')}
            >
              <span className="flex items-center gap-2.5">
                <Grid2x2 size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Inventory</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
                {totalSkillsCount}
              </span>
            </a>

            <a
              href="#section-mcp"
              aria-current={activeSection === 'section-mcp' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-mcp')}
              className={navLinkClass('section-mcp')}
            >
              <span className="flex items-center gap-2.5">
                <Server size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>MCP servers</span>
              </span>
              <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">{mcpCount}</span>
            </a>

            <a
              href="#section-security"
              aria-current={activeSection === 'section-security' ? 'true' : 'false'}
              onClick={(e) => jumpToSection(e, 'section-security')}
              className={navLinkClass('section-security')}
            >
              <span className="flex items-center gap-2.5">
                <ShieldCheck size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                <span>Security</span>
              </span>
              {securityIssueCount > 0 ? (
                <span className="font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] bg-[var(--bg-subtle)] text-[var(--status-warn)] tabular-nums">
                  {securityIssueCount}
                </span>
              ) : (
                <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">0</span>
              )}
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
      <div className="flex-1 flex flex-col min-w-0">
        <header className="sticky top-0 z-20 relative h-12 shrink-0 flex items-center justify-between gap-4 px-5 border-b border-[var(--border-hairline)] bg-[var(--bg-surface)]">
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
              <option value="__global__">Global harnesses</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  Project: {p.name}
                </option>
              ))}
            </select>

            <button
              type="button"
              onClick={() => setShowProjMgr((v) => !v)}
              aria-expanded={showProjMgr}
              title="Register or remove local project directories for discovery"
              className="inline-flex items-center gap-1 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            >
              <FolderGit2 size={13} strokeWidth={1.5} aria-hidden="true" />
              <span>Projects ({projects.length})</span>
            </button>

            <span
              role="status"
              aria-live="polite"
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] font-mono text-[11px] text-[var(--text-secondary)] tabular-nums shrink-0"
              title={
                cachedAt
                  ? `Snapshot timestamp: ${cachedAt}${fromCache ? ' (served from cache)' : ''}`
                  : 'Running initial background check'
              }
            >
              {backgroundRefreshing ? (
                <>
                  <RefreshCw size={11} strokeWidth={2} className="text-[var(--status-warn)] animate-spin" aria-hidden="true" />
                  <span>
                    {cachedAt ? `Checking updates… (cached ${cacheAgeLabel})` : 'Checking in background…'}
                  </span>
                </>
              ) : justUpdated ? (
                <>
                  <span className="w-2 h-2 rounded-full bg-[var(--status-synced)] animate-ping" aria-hidden="true" />
                  <span className="text-[var(--status-synced)]">Synced to latest cache</span>
                </>
              ) : (
                <>
                  <span className="w-1.5 h-1.5 rounded-full bg-[var(--status-synced)]" aria-hidden="true" />
                  <span>Cached {cacheAgeLabel}</span>
                </>
              )}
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
            <a
              href="#section-security"
              onClick={(e) => jumpToSection(e, 'section-security')}
              className={`inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border text-[12px] no-underline ${
                hasUpdatesAvailable
                  ? 'border-[var(--status-warn)] text-[var(--status-warn)] bg-[var(--bg-subtle)]'
                  : 'border-[var(--border-hairline)] text-[var(--text-secondary)] bg-[var(--bg-subtle)] hover:text-[var(--text-primary)]'
              }`}
            >
              <span className="font-mono text-[11px]">
                {hasUpdatesAvailable
                  ? 'Scanners: Updates available'
                  : `Scanners: ${installedToolsCount}/3`}
              </span>
            </a>

            <button
              type="button"
              onClick={onRefresh}
              disabled={busyAction !== null}
              title="Keep displaying cached data while checking for changes in the background"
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
          </div>

          {backgroundRefreshing && (
            <div className="bg-sync-track" aria-hidden="true">
              <div className="bg-sync-bar" />
            </div>
          )}
        </header>

        {/* Compact inline Project Scope Registry Bar */}
        {showProjMgr && (
          <div className="px-5 py-3 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-[12px] font-medium text-[var(--text-primary)]">
                Registered Project Directories (read-only discovery)
              </span>
              <form onSubmit={handleProjSubmit} className="flex items-center gap-2">
                <input
                  type="text"
                  value={projPathInput}
                  onChange={(e) => setProjPathInput(e.target.value)}
                  placeholder="C:\Projects\my-repo"
                  className="h-7 w-72 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] font-mono text-[12px]"
                />
                <button
                  type="submit"
                  disabled={addingProj || !projPathInput.trim()}
                  className="inline-flex items-center gap-1 h-7 px-2.5 rounded-[5px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-40"
                >
                  <Plus size={13} strokeWidth={1.5} aria-hidden="true" />
                  <span>Add project</span>
                </button>
              </form>
            </div>
            {projects.length > 0 && (
              <div className="flex flex-wrap gap-2">
                {projects.map((p) => (
                  <span
                    key={p.id}
                    className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] font-mono"
                  >
                    <button
                      type="button"
                      onClick={() => onScopeChange('project', p.id)}
                      className="hover:underline text-left"
                    >
                      {p.name}
                    </button>
                    <span className="text-[10px] text-[var(--text-muted)] max-w-[200px] truncate">
                      {p.display_path}
                    </span>
                    <button
                      type="button"
                      onClick={() => onDeleteProject(p.id)}
                      aria-label={`Remove ${p.name}`}
                      className="text-[var(--text-muted)] hover:text-[var(--status-danger)]"
                    >
                      <Trash2 size={12} strokeWidth={1.5} aria-hidden="true" />
                    </button>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}

        {/* One-time non-destructive legacy Vault store notice (§1.1) */}
        {health?.legacy_vault_present && !vaultNoticeDismissed && (
          <div className="mx-5 mt-4 px-3.5 py-2.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex items-center justify-between gap-3 text-[12px] text-[var(--text-secondary)]">
            <span>
              <strong className="text-[var(--text-primary)]">Skilldeck v0.6.0 read-only mode:</strong>{' '}
              Your existing <code className="font-mono">~/.skilldeck/store/</code> folder was left untouched on disk and is no longer mutated or synced.
            </span>
            <button
              type="button"
              onClick={dismissVaultNotice}
              aria-label="Dismiss legacy vault notice"
              className="p-1 text-[var(--text-muted)] hover:text-[var(--text-primary)] shrink-0"
            >
              <X size={14} strokeWidth={1.5} aria-hidden="true" />
            </button>
          </div>
        )}

        <main id="main-content" tabIndex={-1} className="flex-1 p-5">
          {children}
        </main>
      </div>
    </div>
  );
};
