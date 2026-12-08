import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api } from './api/client';
import { loadCachedWorkbench, saveCachedWorkbench } from './api/cache';
import { normalizeWorkbenchRows, type UnifiedSkillRow } from './api/grouping';
import type { WorkbenchSnapshot } from './api/types';
import { AppShell } from './components/AppShell';
import { InspectorView, type InspectTarget } from './views/InspectorView';
import { MatrixView } from './views/MatrixView';
import { McpView } from './views/McpView';
import { QuarantineView } from './views/QuarantineView';
import { SecurityView } from './views/SecurityView';

function parseRoute(): { anchor: string | null } {
  const hash = window.location.hash.replace(/^#/, '');
  if (
    hash === 'section-inventory' ||
    hash === 'section-mcp' ||
    hash === 'section-security' ||
    hash === 'section-quarantine'
  ) {
    return { anchor: hash };
  }
  const path = window.location.pathname;
  if (path === '/security') return { anchor: 'section-security' };
  if (path === '/quarantine') return { anchor: 'section-quarantine' };
  return { anchor: null };
}

export const App: React.FC = () => {
  const initialRoute = parseRoute();
  const [inspectTarget, setInspectTarget] = useState<InspectTarget | null>(null);
  const [mcpCount, setMcpCount] = useState(0);
  const [scope, setScope] = useState<'global' | 'project'>('global');
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);

  const [workbench, setWorkbench] = useState<WorkbenchSnapshot | null>(() =>
    loadCachedWorkbench('global', null),
  );
  const [busyAction] = useState<string | null>(null);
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

  useEffect(() => {
    if (!initialRoute.anchor) return;
    const el = document.getElementById(initialRoute.anchor);
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
  }, [initialRoute.anchor]);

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
    try {
      const res = await api.refreshWorkbench(scope, selectedProjectId);
      setWorkbench((prev) => (prev ? { ...prev, refreshing: res.refreshing } : prev));
      scheduleCachePoll(scope, selectedProjectId);
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Background refresh failed to start');
    }
  }, [scope, selectedProjectId, scheduleCachePoll, notify]);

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

  const normalizedRows = useMemo(() => normalizeWorkbenchRows(workbench), [workbench]);
  const totalSkillsCount = normalizedRows.length;
  const securityIssueCount = useMemo(
    () => normalizedRows.filter((r) => r.riskGrade !== 'clean' && r.riskGrade !== 'low').length,
    [normalizedRows],
  );

  return (
    <AppShell
      health={workbench?.health ?? null}
      totalSkillsCount={totalSkillsCount}
      securityIssueCount={securityIssueCount}
      mcpCount={mcpCount}
      toolVersions={workbench?.tool_versions ?? []}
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
      fromCache={workbench?.from_cache ?? false}
      backgroundRefreshing={workbench?.refreshing ?? false}
      busyAction={busyAction}
      onRefresh={handleBackgroundRefresh}
      statusMessage={statusMessage}
    >
      <div className="flex flex-col gap-10 pb-12">
        <MatrixView
          workbench={workbench}
          onRefresh={() => loadWorkbench(true)}
          onInspectSkill={openSkillInspector}
          onGoQuarantine={() => {
            document.getElementById('section-quarantine')?.scrollIntoView({ behavior: 'smooth' });
            document.getElementById('ingest-source')?.focus();
          }}
          onNotify={notify}
        />

        <McpView onCount={setMcpCount} />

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
      </div>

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
              document.getElementById('section-security')?.scrollIntoView({ behavior: 'smooth' });
            }}
            onRefreshAll={() => loadWorkbench(true)}
            onNotify={notify}
          />
        )}
      </dialog>
    </AppShell>
  );
};
