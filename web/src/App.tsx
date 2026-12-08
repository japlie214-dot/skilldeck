import React, { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api/client';
import { loadCachedWorkbench, saveCachedWorkbench } from './api/cache';
import type { UnifiedSkillRow } from './api/grouping';
import type { MarketplaceUpdatesResult, McpDiscoveryResult, McpUpdatesResult, WorkbenchSnapshot } from './api/types';
import { AppShell, type PageId } from './components/AppShell';
import { InspectorView, type InspectTarget } from './views/InspectorView';
import { MarketplacesPanel } from './views/MarketplacesPanel';
import { MatrixView } from './views/MatrixView';
import { QuarantineView } from './views/QuarantineView';
import { SecurityView } from './views/SecurityView';

function pageFromLocation(): PageId {
  const hash = window.location.hash.replace(/^#/, '');
  if (hash === 'vet' || hash === 'section-security' || hash === 'section-quarantine') return 'vet';
  const path = window.location.pathname;
  if (path === '/security' || path === '/quarantine') return 'vet';
  return 'capabilities';
}

export const App: React.FC = () => {
  const [page, setPage] = useState<PageId>(pageFromLocation);
  const [inspectTarget, setInspectTarget] = useState<InspectTarget | null>(null);
  const [mcp, setMcp] = useState<McpDiscoveryResult | null>(null);
  const [scope, setScope] = useState<'global' | 'project'>('global');
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);

  const [workbench, setWorkbench] = useState<WorkbenchSnapshot | null>(() =>
    loadCachedWorkbench('global', null),
  );
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const inspectorDialogRef = useRef<HTMLDialogElement | null>(null);
  const pollTimerRef = useRef<number | null>(null);

  const notify = useCallback((msg: string) => {
    setStatusMessage(msg);
  }, []);

  const stopPolling = useCallback(() => {
    if (pollTimerRef.current !== null) {
      window.clearTimeout(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  const applySnapshot = useCallback((snap: WorkbenchSnapshot) => {
    setWorkbench((prev) => {
      const sameScope =
        prev !== null &&
        prev.scope === snap.scope &&
        prev.project_id === snap.project_id;
      const merged: WorkbenchSnapshot =
        !snap.cached_at && sameScope && prev.cached_at
          ? {
              ...snap,
              cached_at: prev.cached_at,
              from_cache: true,
              independent: prev.independent,
              plugins: prev.plugins,
            }
          : snap;
      saveCachedWorkbench(merged);
      return merged;
    });
  }, []);

  const scheduleCachePoll = useCallback(
    (sc: 'global' | 'project', pid: string | null) => {
      stopPolling();
      pollTimerRef.current = window.setTimeout(async () => {
        try {
          const snap = await api.workbench(sc, pid, true);
          applySnapshot(snap);
          if (snap.refreshing) {
            scheduleCachePoll(sc, pid);
          } else if (snap.refresh_error) {
            notify(`Background check warning: ${snap.refresh_error}`);
          }
        } catch {
          // Keep current cache visible across transient poll errors
        }
      }, 300);
    },
    [stopPolling, applySnapshot, notify],
  );

  const loadWorkbench = useCallback(
    async (triggerBackgroundRefresh = true) => {
      try {
        const snap = await api.workbench(scope, selectedProjectId, !triggerBackgroundRefresh);
        applySnapshot(snap);
        if (snap.refreshing) {
          scheduleCachePoll(scope, selectedProjectId);
        }
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to load Skilldeck cache');
      }
    },
    [scope, selectedProjectId, applySnapshot, scheduleCachePoll, notify],
  );

  useEffect(() => {
    stopPolling();
    const cached = loadCachedWorkbench(scope, selectedProjectId);
    if (cached) {
      setWorkbench(cached);
    }
    loadWorkbench(true);
    return () => stopPolling();
  }, [scope, selectedProjectId, loadWorkbench, stopPolling]);

  const loadMcp = useCallback(async () => {
    try {
      setMcp(await api.mcpServers());
    } catch (err) {
      notify(err instanceof Error ? err.message : "Couldn't read MCP servers.");
    }
  }, [notify]);

  useEffect(() => {
    void loadMcp();
  }, [loadMcp]);

  // Marketplace update check: the server compares with local catalogs every time and asks the
  // remotes at most once a day unless forced.
  const [updates, setUpdates] = useState<MarketplaceUpdatesResult | null>(null);
  // MCP servers: installed version, whether each starts, and PyPI / npm at most once a day.
  const [mcpUpdates, setMcpUpdates] = useState<McpUpdatesResult | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const loadUpdates = useCallback(
    async (force = false) => {
      setCheckingUpdates(true);
      try {
        const [mp, mcpRes] = await Promise.allSettled([api.marketplaceUpdates(force), api.mcpUpdates(force)]);
        if (mp.status === 'fulfilled') setUpdates(mp.value);
        else notify(mp.reason instanceof Error ? mp.reason.message : "Couldn't check marketplaces for updates.");
        if (mcpRes.status === 'fulfilled') setMcpUpdates(mcpRes.value);
        else notify(mcpRes.reason instanceof Error ? mcpRes.reason.message : "Couldn't check MCP servers for updates.");
      } finally {
        setCheckingUpdates(false);
      }
    },
    [notify],
  );

  useEffect(() => {
    void loadUpdates(false);
  }, [loadUpdates]);

  const changePage = useCallback((next: PageId) => {
    setPage(next);
    window.history.replaceState({}, '', next === 'vet' ? '#vet' : window.location.pathname);
    window.scrollTo({ top: 0 });
  }, []);

  useEffect(() => {
    const onHash = () => setPage(pageFromLocation());
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  const openSkillInspector = useCallback(
    (
      row: UnifiedSkillRow,
      copyOverride?: {
        path: string;
        originLabel?: string;
        initialTab?: 'preview' | 'copies' | 'manifest' | 'security';
      },
    ) => {
      const targetPath = copyOverride?.path ?? row.primaryPath;
      if (!targetPath) {
        notify(`No readable folder path for ${row.slug}`);
        return;
      }
      setInspectTarget({
        path: targetPath,
        slug: row.slug,
        originLabel: copyOverride?.originLabel ?? row.originLabel,
        creator: row.creator,
        initialTab: copyOverride?.initialTab ?? 'preview',
        copies: row.copies,
        bundles: row.pluginBundles,
      });
    },
    [notify],
  );

  const closeSkillInspector = useCallback(() => {
    setInspectTarget(null);
  }, []);

  useEffect(() => {
    const dialog = inspectorDialogRef.current;
    if (!dialog) return;
    if (inspectTarget) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [inspectTarget]);

  useEffect(() => {
    const dialog = inspectorDialogRef.current;
    if (!dialog) return;
    const onClose = () => closeSkillInspector();
    dialog.addEventListener('close', onClose);

    const onBackdropClick =
      'closedBy' in HTMLDialogElement.prototype
        ? null
        : (e: MouseEvent) => {
            if (e.target === dialog) dialog.close();
          };
    if (onBackdropClick) dialog.addEventListener('click', onBackdropClick);

    return () => {
      dialog.removeEventListener('close', onClose);
      if (onBackdropClick) dialog.removeEventListener('click', onBackdropClick);
    };
  }, [closeSkillInspector]);

  useEffect(() => {
    document.title = inspectTarget ? `${inspectTarget.slug} | Skilldeck` : 'Skilldeck';
  }, [inspectTarget]);

  const handleBackgroundRefresh = useCallback(async () => {
    void loadMcp();
    void loadUpdates(false);
    try {
      const res = await api.refreshWorkbench(scope, selectedProjectId);
      setWorkbench((prev) => (prev ? { ...prev, refreshing: res.refreshing } : prev));
      scheduleCachePoll(scope, selectedProjectId);
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Background refresh failed to start');
    }
  }, [scope, selectedProjectId, scheduleCachePoll, notify, loadMcp, loadUpdates]);

  const handleAddProject = useCallback(
    async (path: string) => {
      try {
        const proj = await api.createProject(path);
        await loadWorkbench(true);
        notify(`Registered project ${proj.name}`);
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to register project');
      }
    },
    [loadWorkbench, notify],
  );

  const handleDeleteProject = useCallback(
    async (id: string) => {
      try {
        await api.deleteProject(id);
        if (selectedProjectId === id) {
          setScope('global');
          setSelectedProjectId(null);
        }
        await loadWorkbench(true);
        notify('Removed project');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to remove project');
      }
    },
    [selectedProjectId, loadWorkbench, notify],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if ((e.target as HTMLElement | null)?.closest('.cm-editor')) return;
      if (document.querySelector('dialog:modal')) return;
      if (e.key === 'r' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        handleBackgroundRefresh();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [handleBackgroundRefresh]);

  return (
    <AppShell
      health={workbench?.health ?? null}
      page={page}
      onPageChange={changePage}
      projects={workbench?.projects ?? []}
      scope={scope}
      selectedProjectId={selectedProjectId}
      onScopeChange={(nextScope, projId) => {
        setScope(nextScope);
        setSelectedProjectId(projId);
      }}
      onAddProject={handleAddProject}
      onDeleteProject={handleDeleteProject}
      cachedAt={workbench?.cached_at ?? null}
      backgroundRefreshing={workbench?.refreshing ?? false}
      onRefresh={handleBackgroundRefresh}
      statusMessage={statusMessage}
    >
      {page === 'capabilities' ? (
        <MatrixView
          workbench={workbench}
          mcp={mcp}
          mcpUpdates={mcpUpdates}
          updates={updates}
          checkingUpdates={checkingUpdates}
          onCheckUpdates={loadUpdates}
          onRefresh={() => loadWorkbench(true)}
          onInspectSkill={openSkillInspector}
          onGoQuarantine={() => {
            changePage('vet');
            window.setTimeout(() => document.getElementById('ingest-source')?.focus(), 50);
          }}
          onNotify={notify}
        />
      ) : (
        <div className="flex flex-col gap-10 pb-12 max-w-[1400px]">
          <div className="flex flex-col gap-1">
            <h1 className="text-[20px] font-semibold tracking-tight m-0">Vet &amp; install</h1>
            <p className="text-[12px] text-[var(--text-muted)] m-0">
              Scan what your agents already have, inspect something new in Quarantine before you trust it, and install
              through each agent's own CLI.
            </p>
          </div>
          <SecurityView
            workbench={workbench}
            onInspectRow={(row) =>
              openSkillInspector(row, {
                path: row.primaryPath ?? '',
                initialTab: 'security',
              })
            }
            onRefreshAll={() => loadWorkbench(true)}
            onNotify={notify}
          />
          <QuarantineView
            items={workbench?.quarantine ?? []}
            llmConfig={workbench?.llm_config ?? null}
            onRefreshAll={() => loadWorkbench(true)}
            onNotify={notify}
          />
          <MarketplacesPanel
            updates={updates}
            checkingUpdates={checkingUpdates}
            onCheckUpdates={loadUpdates}
            onRefreshAll={() => loadWorkbench(true)}
            onNotify={notify}
          />
        </div>
      )}

      {/* Light-Dismiss Top-Layer Read-Only Inspector Drawer */}
      <dialog
        ref={inspectorDialogRef}
        className="inspector-dialog overflow-auto"
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-label={inspectTarget ? `Inspect skill ${inspectTarget.slug}` : 'Skill inspector'}
      >
        {inspectTarget && (
          <InspectorView
            target={inspectTarget}
            onBack={() => inspectorDialogRef.current?.close()}
            onJumpToSecurity={() => {
              inspectorDialogRef.current?.close();
              changePage('vet');
            }}
            onRefreshAll={() => loadWorkbench(true)}
            onNotify={notify}
          />
        )}
      </dialog>
    </AppShell>
  );
};
