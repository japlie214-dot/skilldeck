import React, { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api/client';
import { loadCachedWorkbench, saveCachedWorkbench } from './api/cache';
import type { WorkbenchSnapshot } from './api/types';
import { AppShell } from './components/AppShell';
import { InspectorView } from './views/InspectorView';
import { MatrixView } from './views/MatrixView';
import { PluginsView } from './views/PluginsView';
import { QuarantineView } from './views/QuarantineView';
import { WorkspacesView } from './views/WorkspacesView';

function parseRoute(): { slug: string | null; anchor: string | null } {
  const path = window.location.pathname;
  if (path.startsWith('/skills/')) {
    const slug = decodeURIComponent(path.slice('/skills/'.length));
    if (slug) return { slug, anchor: null };
  }
  if (path === '/quarantine') return { slug: null, anchor: 'section-quarantine' };
  if (path === '/workspaces') return { slug: null, anchor: 'section-workspaces' };
  if (path === '/plugins') return { slug: null, anchor: 'section-plugins' };
  return { slug: null, anchor: null };
}

export const App: React.FC = () => {
  const initialRoute = parseRoute();
  const [selectedSlug, setSelectedSlug] = useState<string | null>(initialRoute.slug);
  const [scope, setScope] = useState<'global' | 'project'>('global');
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);

  // Instant 0ms hydrate from localStorage cache before network responds
  const [workbench, setWorkbench] = useState<WorkbenchSnapshot | null>(() =>
    loadCachedWorkbench('global', null),
  );
  const [busyAction, setBusyAction] = useState<string | null>(null);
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
              adopt_scan: prev.adopt_scan,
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
            notify(`Background refresh warning: ${snap.refresh_error}`);
          }
        } catch {
          // Keep showing current cache cleanly on transient poll errors
        }
      }, 450);
    },
    [stopPolling, applySnapshot, notify],
  );

  /**
   * Loads cached snapshot immediately from backend (which kicks off background refresh)
   * without ever clearing existing on-screen cached state.
   */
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

  // When switching scope, immediately swap to that scope's localStorage cache, then fetch/refresh
  useEffect(() => {
    stopPolling();
    const cached = loadCachedWorkbench(scope, selectedProjectId);
    if (cached) {
      setWorkbench(cached);
    }
    loadWorkbench(true);
    return () => stopPolling();
  }, [scope, selectedProjectId, loadWorkbench, stopPolling]);

  // Smooth-scroll to initial anchor route if visited directly (e.g. /plugins)
  useEffect(() => {
    if (!initialRoute.anchor) return;
    const el = document.getElementById(initialRoute.anchor);
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
  }, [initialRoute.anchor]);

  const openSkillInspector = useCallback((slug: string) => {
    setSelectedSlug(slug);
    window.history.pushState({}, '', `/skills/${encodeURIComponent(slug)}`);
  }, []);

  const closeSkillInspector = useCallback(() => {
    setSelectedSlug(null);
    if (window.location.pathname.startsWith('/skills/')) {
      window.history.pushState({}, '', '/');
    }
  }, []);

  useEffect(() => {
    const onPop = () => {
      const r = parseRoute();
      setSelectedSlug(r.slug);
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  // Control top-layer <dialog> cleanly alongside light-dismiss fallback
  useEffect(() => {
    const dialog = inspectorDialogRef.current;
    if (!dialog) return;
    if (selectedSlug) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [selectedSlug]);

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
    document.title = selectedSlug ? `${selectedSlug} | Skilldeck` : 'Skilldeck';
  }, [selectedSlug]);

  /**
   * User-triggered Refresh: keeps displaying cached data while spawning background retrieval.
   */
  const handleBackgroundRefresh = useCallback(async () => {
    try {
      const res = await api.refreshWorkbench(scope, selectedProjectId);
      setWorkbench((prev) => (prev ? { ...prev, refreshing: res.refreshing } : prev));
      scheduleCachePoll(scope, selectedProjectId);
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Background refresh failed to start');
    }
  }, [scope, selectedProjectId, scheduleCachePoll, notify]);

  const handleCheckUpdates = useCallback(async () => {
    setBusyAction('updates');
    try {
      const updates = await api.checkUpdates();
      await loadWorkbench(true);
      if (updates.length > 0) {
        notify(`Staged ${updates.length} upstream update(s) in quarantine`);
        document.getElementById('section-quarantine')?.scrollIntoView({ behavior: 'smooth' });
      } else {
        notify('All tracked Git skills are up to date');
      }
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Update check failed');
    } finally {
      setBusyAction(null);
    }
  }, [loadWorkbench, notify]);

  const handleSyncPending = useCallback(async () => {
    setBusyAction('sync');
    try {
      const sum = await api.sync({ scope, project_id: selectedProjectId });
      await loadWorkbench(true);
      notify(
        `Sync complete: ${sum.pushed} pushed, ${sum.removed} removed, ${sum.blocked_conflicts.length} blocked`,
      );
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Sync failed');
    } finally {
      setBusyAction(null);
    }
  }, [scope, selectedProjectId, loadWorkbench, notify]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if ((e.target as HTMLElement | null)?.closest('.cm-editor')) return;
      if (inspectorDialogRef.current?.open) return;
      if (e.key === 'r' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        handleBackgroundRefresh();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [handleBackgroundRefresh]);

  const localAdoptCount =
    (workbench?.adopt_scan.ready.length ?? 0) + (workbench?.adopt_scan.conflicts.length ?? 0);

  return (
    <AppShell
      health={workbench?.health ?? null}
      localAdoptCount={localAdoptCount}
      pluginsCount={workbench?.plugins.skills.length ?? 0}
      projects={workbench?.projects ?? []}
      scope={scope}
      selectedProjectId={selectedProjectId}
      onScopeChange={(nextScope, projId) => {
        setScope(nextScope);
        setSelectedProjectId(projId);
      }}
      pendingCount={workbench?.matrix.pending_count ?? 0}
      conflictCount={workbench?.matrix.conflict_count ?? 0}
      cachedAt={workbench?.cached_at ?? null}
      fromCache={workbench?.from_cache ?? false}
      backgroundRefreshing={workbench?.refreshing ?? false}
      busyAction={busyAction}
      onRefresh={handleBackgroundRefresh}
      onCheckUpdates={handleCheckUpdates}
      onSyncPending={handleSyncPending}
      statusMessage={statusMessage}
    >
      <div className="flex flex-col gap-8 pb-12">
        <MatrixView
          matrix={workbench?.matrix ?? null}
          adoptScan={workbench?.adopt_scan ?? null}
          refreshing={workbench?.refreshing ?? false}
          onRefresh={() => loadWorkbench(true)}
          onOpenSkill={openSkillInspector}
          onGoQuarantine={() => {
            document.getElementById('section-quarantine')?.scrollIntoView({ behavior: 'smooth' });
            document.getElementById('ingest-source')?.focus();
          }}
          onNotify={notify}
        />

        <PluginsView
          plugins={workbench?.plugins ?? null}
          refreshing={workbench?.refreshing ?? false}
          onRefresh={handleBackgroundRefresh}
          onStagedToQuarantine={async () => {
            await loadWorkbench(true);
            document.getElementById('section-quarantine')?.scrollIntoView({ behavior: 'smooth' });
          }}
          onNotify={notify}
        />

        <QuarantineView
          items={workbench?.quarantine ?? []}
          targets={workbench?.matrix.targets ?? []}
          onRefreshAll={() => loadWorkbench(true)}
          onNotify={notify}
        />

        <WorkspacesView
          projects={workbench?.projects ?? []}
          profiles={workbench?.profiles ?? []}
          targets={workbench?.matrix.targets ?? []}
          skills={workbench?.matrix.rows.map((r) => r.skill) ?? []}
          onRefreshAll={() => loadWorkbench(true)}
          onSelectProjectScope={(pid) => {
            setScope('project');
            setSelectedProjectId(pid);
            document.getElementById('section-matrix')?.scrollIntoView({ behavior: 'smooth' });
          }}
          onNotify={notify}
        />
      </div>

      {/* Light-Dismiss Top-Layer Skill Inspector Modal */}
      <dialog
        ref={inspectorDialogRef}
        className="inspector-dialog p-5 overflow-auto"
        {...({ closedby: 'any' } as Record<string, string>)}
        aria-label={selectedSlug ? `Inspect skill ${selectedSlug}` : 'Skill inspector'}
      >
        {selectedSlug && (
          <InspectorView
            slug={selectedSlug}
            onBack={() => inspectorDialogRef.current?.close()}
            onRefreshMatrix={() => loadWorkbench(true)}
            onNotify={notify}
          />
        )}
      </dialog>
    </AppShell>
  );
};
