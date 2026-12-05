import React, { useCallback, useEffect, useState } from 'react';
import { api } from './api/client';
import type { HealthResponse, MatrixResponse, ProjectSummary } from './api/types';
import { AppShell, type NavView } from './components/AppShell';
import { InspectorView } from './views/InspectorView';
import { MatrixView } from './views/MatrixView';
import { PluginsView } from './views/PluginsView';
import { QuarantineView } from './views/QuarantineView';
import { WorkspacesView } from './views/WorkspacesView';

function parseRoute(): { view: NavView; slug: string | null } {
  const path = window.location.pathname;
  if (path.startsWith('/skills/')) {
    const slug = decodeURIComponent(path.slice('/skills/'.length));
    if (slug) return { view: 'inspector', slug };
  }
  if (path === '/quarantine') return { view: 'quarantine', slug: null };
  if (path === '/workspaces') return { view: 'workspaces', slug: null };
  if (path === '/plugins') return { view: 'plugins', slug: null };
  return { view: 'matrix', slug: null };
}

export const App: React.FC = () => {
  const initial = parseRoute();
  const [view, setView] = useState<NavView>(initial.view);
  const [selectedSlug, setSelectedSlug] = useState<string | null>(initial.slug);
  const [scope, setScope] = useState<'global' | 'project'>('global');
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);

  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [matrix, setMatrix] = useState<MatrixResponse | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [autoScanAdopt, setAutoScanAdopt] = useState(false);
  const [pluginsCount, setPluginsCount] = useState<number | null>(null);

  const notify = useCallback((msg: string) => {
    setStatusMessage(msg);
  }, []);

  const navigate = useCallback((nextView: NavView, slug?: string | null) => {
    setView(nextView);
    if (nextView !== 'workspaces') {
      setAutoScanAdopt(false);
    }
    if (nextView === 'inspector' && slug) {
      setSelectedSlug(slug);
      window.history.pushState({}, '', `/skills/${encodeURIComponent(slug)}`);
    } else if (nextView === 'quarantine') {
      setSelectedSlug(null);
      window.history.pushState({}, '', '/quarantine');
    } else if (nextView === 'workspaces') {
      setSelectedSlug(null);
      window.history.pushState({}, '', '/workspaces');
    } else if (nextView === 'plugins') {
      setSelectedSlug(null);
      window.history.pushState({}, '', '/plugins');
    } else {
      setSelectedSlug(null);
      window.history.pushState({}, '', '/');
    }
  }, []);

  useEffect(() => {
    const onPop = () => {
      const r = parseRoute();
      setView(r.view);
      setSelectedSlug(r.slug);
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  useEffect(() => {
    const titleMap: Record<NavView, string> = {
      matrix: 'Matrix | Skilldeck',
      quarantine: 'Quarantine | Skilldeck',
      workspaces: 'Workspaces | Skilldeck',
      plugins: 'Plugins | Skilldeck',
      inspector: selectedSlug ? `${selectedSlug} | Skilldeck` : 'Inspector | Skilldeck',
    };
    document.title = titleMap[view];
  }, [view, selectedSlug]);

  const refreshAll = useCallback(async () => {
    try {
      const [h, projs, mat] = await Promise.all([
        api.health(),
        api.listProjects(),
        api.matrix(scope, selectedProjectId),
      ]);
      setHealth(h);
      setProjects(projs);
      setMatrix(mat);
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Failed to load Skilldeck state');
    }
  }, [scope, selectedProjectId, notify]);

  useEffect(() => {
    refreshAll();
    api
      .plugins()
      .then((res) => setPluginsCount(res.skills.length))
      .catch(() => {});
  }, [refreshAll]);

  const handleReconcile = useCallback(async () => {
    setBusyAction('reconcile');
    try {
      const sum = await api.reconcile(scope, selectedProjectId);
      await refreshAll();
      notify(
        `Reconciled ${sum.checked} projection(s): ${sum.synced} synced, ${sum.pending + sum.vault_ahead + sum.missing} pending, ${sum.target_modified + sum.conflict} drifted`,
      );
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Reconcile failed');
    } finally {
      setBusyAction(null);
    }
  }, [scope, selectedProjectId, refreshAll, notify]);

  const handleCheckUpdates = useCallback(async () => {
    setBusyAction('updates');
    try {
      const updates = await api.checkUpdates();
      await refreshAll();
      if (updates.length > 0) {
        notify(`Staged ${updates.length} upstream update(s) in quarantine`);
        navigate('quarantine');
      } else {
        notify('All tracked Git skills are up to date');
      }
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Update check failed');
    } finally {
      setBusyAction(null);
    }
  }, [refreshAll, navigate, notify]);

  const handleSyncPending = useCallback(async () => {
    setBusyAction('sync');
    try {
      const sum = await api.sync({ scope, project_id: selectedProjectId });
      await refreshAll();
      notify(
        `Sync complete: ${sum.pushed} pushed, ${sum.removed} removed, ${sum.blocked_conflicts.length} blocked`,
      );
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Sync failed');
    } finally {
      setBusyAction(null);
    }
  }, [scope, selectedProjectId, refreshAll, notify]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if ((e.target as HTMLElement | null)?.closest('.cm-editor')) return;
      if (e.key === 'r' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        handleReconcile();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [handleReconcile]);

  return (
    <AppShell
      view={view}
      onNavigate={(v) => navigate(v)}
      health={health}
      pluginsCount={pluginsCount}
      projects={projects}
      scope={scope}
      selectedProjectId={selectedProjectId}
      onScopeChange={(nextScope, projId) => {
        setScope(nextScope);
        setSelectedProjectId(projId);
      }}
      pendingCount={matrix?.pending_count ?? 0}
      conflictCount={matrix?.conflict_count ?? 0}
      busyAction={busyAction}
      onReconcile={handleReconcile}
      onCheckUpdates={handleCheckUpdates}
      onSyncPending={handleSyncPending}
      onOpenAdopt={() => {
        setAutoScanAdopt(true);
        navigate('workspaces');
      }}
      statusMessage={statusMessage}
    >
      {view === 'matrix' && (
        <MatrixView
          matrix={matrix}
          onRefresh={refreshAll}
          onOpenSkill={(slug) => navigate('inspector', slug)}
          onGoQuarantine={() => navigate('quarantine')}
          onNotify={notify}
        />
      )}
      {view === 'inspector' && selectedSlug && (
        <InspectorView
          slug={selectedSlug}
          onBack={() => navigate('matrix')}
          onRefreshMatrix={refreshAll}
          onNotify={notify}
        />
      )}
      {view === 'quarantine' && (
        <QuarantineView
          targets={matrix?.targets ?? []}
          onRefreshAll={refreshAll}
          onNotify={notify}
        />
      )}
      {view === 'plugins' && (
        <PluginsView
          onLoadedCount={setPluginsCount}
          onStagedToQuarantine={async () => {
            await refreshAll();
            navigate('quarantine');
          }}
          onNotify={notify}
        />
      )}
      {view === 'workspaces' && (
        <WorkspacesView
          projects={projects}
          targets={matrix?.targets ?? []}
          skills={matrix?.rows.map((r) => r.skill) ?? []}
          autoScanAdopt={autoScanAdopt}
          onRefreshAll={refreshAll}
          onSelectProjectScope={(pid) => {
            setScope('project');
            setSelectedProjectId(pid);
            navigate('matrix');
          }}
          onNotify={notify}
        />
      )}
    </AppShell>
  );
};
