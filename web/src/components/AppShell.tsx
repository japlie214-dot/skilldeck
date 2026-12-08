import React, { useEffect, useRef, useState } from 'react';
import { FolderGit2, Monitor, Moon, Plus, RefreshCw, Sun, Trash2, X } from 'lucide-react';
import { formatElapsedSince } from '../api/cache';
import type { HealthResponse, ProjectSummary } from '../api/types';

export type PageId = 'capabilities' | 'vet';

type ColorSchemeMode = 'dark' | 'light' | 'dark light';

function getStoredScheme(): ColorSchemeMode {
  try {
    const v = localStorage.getItem('skilldeck-color-scheme');
    if (v === 'light' || v === 'dark' || v === 'dark light') return v;
  } catch {
    // ignore storage restriction
  }
  return 'dark light';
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

/** One quiet header over one primary surface (identity: ui/UI.md). */
export const AppShell: React.FC<{
  health: HealthResponse | null;
  page: PageId;
  onPageChange: (page: PageId) => void;
  projects: ProjectSummary[];
  scope: 'global' | 'project';
  selectedProjectId: string | null;
  onScopeChange: (scope: 'global' | 'project', projectId: string | null) => void;
  onAddProject: (path: string) => Promise<void>;
  onDeleteProject: (id: string) => Promise<void>;
  cachedAt: string | null;
  backgroundRefreshing: boolean;
  onRefresh: () => void;
  statusMessage: string | null;
  children: React.ReactNode;
}> = ({
  health,
  page,
  onPageChange,
  projects,
  scope,
  selectedProjectId,
  onScopeChange,
  onAddProject,
  onDeleteProject,
  cachedAt,
  backgroundRefreshing,
  onRefresh,
  statusMessage,
  children,
}) => {
  const [scheme, setScheme] = useState<ColorSchemeMode>(getStoredScheme);
  const [nowTick, setNowTick] = useState(() => Date.now());
  const [showProjects, setShowProjects] = useState(false);
  const [projPath, setProjPath] = useState('');
  const [addingProj, setAddingProj] = useState(false);
  const [vaultNoticeDismissed, setVaultNoticeDismissed] = useState(() => {
    try {
      return localStorage.getItem('skilldeck-v06-vault-notice-dismissed') === '1';
    } catch {
      return false;
    }
  });
  const prevCachedAt = useRef(cachedAt);
  const [justUpdated, setJustUpdated] = useState(false);

  useEffect(() => applyScheme(scheme), [scheme]);

  useEffect(() => {
    const id = window.setInterval(() => setNowTick(Date.now()), 15_000);
    return () => window.clearInterval(id);
  }, []);

  useEffect(() => {
    if (cachedAt && prevCachedAt.current && cachedAt !== prevCachedAt.current) {
      setJustUpdated(true);
      const t = window.setTimeout(() => setJustUpdated(false), 3000);
      prevCachedAt.current = cachedAt;
      return () => window.clearTimeout(t);
    }
    prevCachedAt.current = cachedAt;
  }, [cachedAt]);

  const cycleScheme = () =>
    setScheme((prev) => (prev === 'dark light' ? 'dark' : prev === 'dark' ? 'light' : 'dark light'));

  const dismissVaultNotice = () => {
    setVaultNoticeDismissed(true);
    try {
      localStorage.setItem('skilldeck-v06-vault-notice-dismissed', '1');
    } catch {
      // ignore
    }
  };

  const submitProject = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!projPath.trim()) return;
    setAddingProj(true);
    try {
      await onAddProject(projPath.trim());
      setProjPath('');
    } finally {
      setAddingProj(false);
    }
  };

  const pageLink = (id: PageId, label: string) => (
    <a
      href={id === 'vet' ? '#vet' : '#'}
      aria-current={page === id ? 'page' : undefined}
      onClick={(e) => {
        e.preventDefault();
        onPageChange(id);
      }}
      className={`px-2.5 h-8 inline-flex items-center rounded-[6px] text-[13px] no-underline transition-colors duration-150 ${
        page === id
          ? 'text-[var(--text-primary)] font-medium bg-[var(--bg-subtle)]'
          : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
      }`}
    >
      {label}
    </a>
  );

  const quietBtn =
    'inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] text-[12px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] transition-colors duration-150';

  return (
    <div className="min-h-dvh bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      <a href="#main-content" className="visually-hidden">
        Skip to content
      </a>
      <header className="sticky top-0 z-20 flex flex-wrap items-center gap-3 px-6 min-h-12 py-1.5 border-b border-[var(--border-hairline)] bg-[var(--bg-canvas)]">
        <span className="flex items-baseline gap-1.5 mr-2">
          <span className="text-[15px] font-semibold tracking-tight">Skilldeck</span>
          <span className="font-mono text-[11px] text-[var(--text-muted)]">v{health?.version ?? '…'}</span>
        </span>
        <nav aria-label="Pages" className="flex items-center gap-1">
          {pageLink('capabilities', 'What your agents can do')}
          {pageLink('vet', 'Vet & install')}
        </nav>

        <span className="flex-1" />

        <label htmlFor="scope-select" className="visually-hidden">
          Scope
        </label>
        <select
          id="scope-select"
          value={scope === 'global' ? '__global__' : (selectedProjectId ?? '__global__')}
          onChange={(e) =>
            e.target.value === '__global__' ? onScopeChange('global', null) : onScopeChange('project', e.target.value)
          }
          className="h-8 px-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)]"
        >
          <option value="__global__">All my agents</option>
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              Project: {p.name}
            </option>
          ))}
        </select>
        <button
          type="button"
          onClick={() => setShowProjects((v) => !v)}
          aria-expanded={showProjects}
          title="Add or remove project folders to include their project-level skills"
          className={quietBtn}
        >
          <FolderGit2 size={13} strokeWidth={1.5} aria-hidden="true" />
          <span>Projects {projects.length}</span>
        </button>

        <span
          role="status"
          aria-live="polite"
          className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums whitespace-nowrap max-w-[360px] truncate"
          title={statusMessage ?? (cachedAt ? `Last read ${cachedAt}` : undefined)}
        >
          {statusMessage
            ? statusMessage
            : backgroundRefreshing
              ? 'Rereading agents…'
              : justUpdated
                ? 'Up to date'
                : cachedAt
                  ? `Read ${formatElapsedSince(cachedAt, nowTick)}`
                  : 'Reading agents…'}
        </span>
        <button
          type="button"
          onClick={onRefresh}
          title="Reread every agent's skills and MCP servers (r)"
          className={quietBtn}
        >
          <RefreshCw size={13} strokeWidth={1.5} className={backgroundRefreshing ? 'animate-spin' : ''} aria-hidden="true" />
          <span>Refresh</span>
          <kbd className="keycap">r</kbd>
        </button>
        <button
          type="button"
          onClick={cycleScheme}
          aria-label={`Theme: ${scheme === 'dark light' ? 'system' : scheme}`}
          title={`Theme: ${scheme === 'dark light' ? 'system' : scheme}`}
          className={quietBtn}
        >
          {scheme === 'dark' ? (
            <Moon size={14} strokeWidth={1.5} aria-hidden="true" />
          ) : scheme === 'light' ? (
            <Sun size={14} strokeWidth={1.5} aria-hidden="true" />
          ) : (
            <Monitor size={14} strokeWidth={1.5} aria-hidden="true" />
          )}
        </button>
      </header>

      {showProjects && (
        <div className="px-6 py-3 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2 text-[12px]">
          <form onSubmit={submitProject} className="flex flex-wrap items-center gap-2">
            <span className="text-[var(--text-secondary)]">Include a project's own skills:</span>
            <input
              type="text"
              value={projPath}
              onChange={(e) => setProjPath(e.target.value)}
              placeholder="C:\Projects\my-repo"
              aria-label="Project folder path"
              className="h-7 w-72 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] font-mono text-[12px]"
            />
            <button
              type="submit"
              disabled={addingProj || !projPath.trim()}
              className="inline-flex items-center gap-1 h-7 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] disabled:opacity-40"
            >
              <Plus size={13} strokeWidth={1.5} aria-hidden="true" />
              Add project
            </button>
          </form>
          {projects.length > 0 && (
            <div className="flex flex-wrap gap-2">
              {projects.map((p) => (
                <span
                  key={p.id}
                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] font-mono"
                >
                  <button type="button" onClick={() => onScopeChange('project', p.id)} className="hover:underline">
                    {p.name}
                  </button>
                  <span className="text-[10px] text-[var(--text-muted)] max-w-[220px] truncate">{p.display_path}</span>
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

      {health?.legacy_vault_present && !vaultNoticeDismissed && (
        <div className="mx-6 mt-4 px-3.5 py-2.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex items-center justify-between gap-3 text-[12px] text-[var(--text-secondary)]">
          <span>
            Skilldeck only reads now. Your old <code className="font-mono">~/.skilldeck/store/</code> folder is still on disk,
            untouched. You can delete it whenever you like.
          </span>
          <button
            type="button"
            onClick={dismissVaultNotice}
            aria-label="Dismiss notice about the old store folder"
            className="p-1 text-[var(--text-muted)] hover:text-[var(--text-primary)] shrink-0"
          >
            <X size={14} strokeWidth={1.5} aria-hidden="true" />
          </button>
        </div>
      )}

      <main id="main-content" tabIndex={-1} className="px-6 py-5">
        {children}
      </main>
    </div>
  );
};
