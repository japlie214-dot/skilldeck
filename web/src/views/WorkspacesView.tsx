import React, { useEffect, useRef, useState } from 'react';
import { Download, FolderGit2, Layers, Plus, Trash2, X } from 'lucide-react';
import { api } from '../api/client';
import type {
  AdoptScanResult,
  ApplyProfilePreview,
  ProfileRecord,
  ProjectSummary,
  SkillRecord,
  TargetInfo,
} from '../api/types';
import { DiffViewer } from '../components/DiffViewer';

export const WorkspacesView: React.FC<{
  projects: ProjectSummary[];
  targets: TargetInfo[];
  skills: SkillRecord[];
  autoScanAdopt: boolean;
  onRefreshAll: () => Promise<void>;
  onSelectProjectScope: (projectId: string) => void;
  onNotify: (msg: string) => void;
}> = ({
  projects,
  targets,
  skills,
  autoScanAdopt,
  onRefreshAll,
  onSelectProjectScope,
  onNotify,
}) => {
  const [projectPath, setProjectPath] = useState('');
  const [addingProj, setAddingProj] = useState(false);

  const [profiles, setProfiles] = useState<ProfileRecord[]>([]);
  const [profName, setProfName] = useState('');
  const [profDesc, setProfDesc] = useState('');
  const [profSlugs, setProfSlugs] = useState<string[]>([]);

  const applyDialogRef = useRef<HTMLDialogElement | null>(null);
  const [applyTargetProfile, setApplyTargetProfile] = useState<ProfileRecord | null>(null);
  const [applyPreview, setApplyPreview] = useState<ApplyProfilePreview | null>(null);

  const [lockJson, setLockJson] = useState<string | null>(null);
  const [adoptScan, setAdoptScan] = useState<AdoptScanResult | null>(null);
  const [scanningAdopt, setScanningAdopt] = useState(false);
  const [conflictPicks, setConflictPicks] = useState<Record<string, string>>({});

  const loadProfiles = async () => {
    try {
      setProfiles(await api.listProfiles());
    } catch {
      // ignore
    }
  };

  const runAdoptScan = async () => {
    setScanningAdopt(true);
    try {
      const res = await api.adoptScan(true);
      setAdoptScan(res);
      const picks: Record<string, string> = {};
      for (const c of res.conflicts) {
        if (c.instances[0]) picks[c.slug] = c.instances[0].path;
      }
      setConflictPicks(picks);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Adopt scan failed');
    } finally {
      setScanningAdopt(false);
    }
  };

  useEffect(() => {
    loadProfiles();
    if (autoScanAdopt) runAdoptScan();
  }, [autoScanAdopt]);

  const handleAddProject = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!projectPath.trim()) return;
    setAddingProj(true);
    try {
      const proj = await api.createProject(projectPath.trim());
      setProjectPath('');
      await onRefreshAll();
      onNotify(`Registered project ${proj.name}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to register project');
    } finally {
      setAddingProj(false);
    }
  };

  const handleSaveProfile = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!profName.trim()) return;
    try {
      await api.upsertProfile({
        name: profName.trim(),
        description: profDesc.trim(),
        skill_slugs: profSlugs,
      });
      setProfName('');
      setProfDesc('');
      setProfSlugs([]);
      await loadProfiles();
      onNotify('Saved profile');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to save profile');
    }
  };

  const openApplyPreview = async (profile: ProfileRecord) => {
    setApplyTargetProfile(profile);
    try {
      const preview = await api.applyProfile(profile.id, {
        scope: 'global',
        target_ids: targets.filter((t) => t.detected).map((t) => t.def.id),
        dry_run: true,
      });
      setApplyPreview(preview);
      applyDialogRef.current?.showModal();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to preview profile');
    }
  };

  const confirmApplyProfile = async () => {
    if (!applyTargetProfile) return;
    try {
      await api.applyProfile(applyTargetProfile.id, {
        scope: 'global',
        target_ids: targets.filter((t) => t.detected).map((t) => t.def.id),
        dry_run: false,
      });
      applyDialogRef.current?.close();
      await onRefreshAll();
      onNotify(`Applied profile ${applyTargetProfile.name}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Apply profile failed');
    }
  };

  const handleAdoptAllReady = async () => {
    try {
      const res = await api.adoptApply([], true);
      await onRefreshAll();
      await runAdoptScan();
      onNotify(`Adopted ${res.adopted_slugs.length} skill(s)`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Adopt failed');
    }
  };

  const handleResolveAdoptConflict = async (slug: string) => {
    const chosen = conflictPicks[slug];
    if (!chosen) return;
    try {
      await api.adoptApply([{ slug, chosen_path: chosen }], true);
      await onRefreshAll();
      await runAdoptScan();
      onNotify(`Adopted canonical copy of ${slug}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Conflict adoption failed');
    }
  };

  return (
    <div className="flex flex-col gap-6 max-w-[1440px] animate-panel-enter">
      {/* Section 1: Registered Projects */}
      <section className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h1 className="text-[18px] font-medium text-[var(--text-primary)] m-0 flex items-center gap-2">
            <FolderGit2 size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <span>Registered projects</span>
          </h1>
          <form onSubmit={handleAddProject} className="flex items-center gap-2">
            <label htmlFor="register-project-path" className="visually-hidden">
              Local repository path
            </label>
            <input
              id="register-project-path"
              type="text"
              value={projectPath}
              onChange={(e) => setProjectPath(e.target.value)}
              placeholder="C:\Projects\my-repo"
              className="h-8 w-72 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] font-mono text-[12px]"
            />
            <button
              type="submit"
              disabled={addingProj || !projectPath.trim()}
              className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium"
            >
              <Plus size={14} strokeWidth={1.5} aria-hidden="true" />
              <span>Register project</span>
            </button>
          </form>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          {projects.length === 0 ? (
            <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-muted)]">
              No projects registered yet. Add a local repository path to manage project-scoped skills and `.git/info/exclude`.
            </div>
          ) : (
            projects.map((p) => (
              <div
                key={p.id}
                className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-2.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2 min-w-0">
                    <button
                      type="button"
                      onClick={() => onSelectProjectScope(p.id)}
                      className="text-[14px] font-medium text-[var(--text-primary)] hover:underline truncate"
                    >
                      {p.name}
                    </button>
                    {p.is_worktree && (
                      <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
                        worktree
                      </span>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={async () => {
                      await api.deleteProject(p.id);
                      await onRefreshAll();
                    }}
                    aria-label={`Remove ${p.name}`}
                    className="p-1 text-[var(--text-muted)] hover:text-[var(--status-danger)]"
                  >
                    <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
                  </button>
                </div>

                <div className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                  {p.display_path}
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                  <span className="font-mono text-[11px] text-[var(--text-secondary)] tabular-nums">
                    {p.committed_count} committed · {p.git_excluded_count} local-only
                  </span>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={async () => {
                        const lf = await api.exportLockfile(p.id);
                        setLockJson(JSON.stringify(lf, null, 2));
                      }}
                      className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[11px]"
                    >
                      Export lockfile
                    </button>
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          const res = await api.installLockfile(p.id, true);
                          onNotify(
                            `Lockfile dry-run: ${res.planned.length} planned, ${res.missing_from_vault.length} missing`,
                          );
                        } catch (err) {
                          onNotify(err instanceof Error ? err.message : 'No skilldeck.lock.json found');
                        }
                      }}
                      className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[11px]"
                    >
                      Install lockfile (dry-run)
                    </button>
                  </div>
                </div>
              </div>
            ))
          )}
        </div>

        {lockJson && (
          <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <span className="font-mono text-[12px] text-[var(--text-primary)]">
                skilldeck.lock.json
              </span>
              <button
                type="button"
                onClick={() => setLockJson(null)}
                className="text-[12px] text-[var(--text-muted)]"
              >
                Close
              </button>
            </div>
            <pre className="p-3 m-0 rounded-[6px] bg-[var(--bg-subtle)] font-mono text-[12px] overflow-x-auto">
              {lockJson}
            </pre>
          </div>
        )}
      </section>

      {/* Section 2: Profiles */}
      <section className="flex flex-col gap-3">
        <h2 className="text-[18px] font-medium text-[var(--text-primary)] m-0 flex items-center gap-2">
          <Layers size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
          <span>Skill profiles</span>
        </h2>

        <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
          <form
            onSubmit={handleSaveProfile}
            className="lg:col-span-5 p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-3"
          >
            <input
              type="text"
              required
              value={profName}
              onChange={(e) => setProfName(e.target.value)}
              placeholder="Profile name (e.g. rust-core)"
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[12px]"
            />
            <input
              type="text"
              value={profDesc}
              onChange={(e) => setProfDesc(e.target.value)}
              placeholder="Short description"
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[12px]"
            />
            <div className="max-h-36 overflow-y-auto flex flex-col gap-1 border border-[var(--border-hairline)] rounded-[6px] p-2 bg-[var(--bg-canvas)]">
              {skills.map((s) => (
                <label key={s.slug} className="inline-flex items-center gap-2 text-[12px] font-mono">
                  <input
                    type="checkbox"
                    checked={profSlugs.includes(s.slug)}
                    onChange={(e) => {
                      setProfSlugs((prev) =>
                        e.target.checked
                          ? [...prev, s.slug]
                          : prev.filter((x) => x !== s.slug),
                      );
                    }}
                  />
                  <span>{s.slug}</span>
                </label>
              ))}
            </div>
            <button
              type="submit"
              className="h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium self-start"
            >
              Save profile
            </button>
          </form>

          <div className="lg:col-span-7 flex flex-col gap-2">
            {profiles.map((prof) => (
              <div
                key={prof.id}
                className="p-3.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex items-center justify-between gap-3"
              >
                <div className="min-w-0">
                  <div className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                    {prof.name}{' '}
                    <span className="text-[11px] text-[var(--text-muted)]">
                      ({prof.skill_slugs.length} skills)
                    </span>
                  </div>
                  <div className="text-[12px] text-[var(--text-muted)] truncate">
                    {prof.description || prof.skill_slugs.join(', ')}
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <button
                    type="button"
                    onClick={() => openApplyPreview(prof)}
                    className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px]"
                  >
                    Apply (preview)
                  </button>
                  <button
                    type="button"
                    onClick={async () => {
                      await api.deleteProfile(prof.id);
                      await loadProfiles();
                    }}
                    aria-label={`Delete profile ${prof.name}`}
                    className="p-1 text-[var(--text-muted)] hover:text-[var(--status-danger)]"
                  >
                    <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      </section>

      {/* Section 3: Adopt Unmanaged Local Skills */}
      <section className="flex flex-col gap-3">
        <div className="flex items-center justify-between gap-3">
          <h2 className="text-[18px] font-medium text-[var(--text-primary)] m-0 flex items-center gap-2">
            <Download size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <span>Adopt unmanaged local skills</span>
          </h2>
          <button
            type="button"
            disabled={scanningAdopt}
            onClick={runAdoptScan}
            className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
          >
            {scanningAdopt ? 'Scanning targets...' : 'Scan local targets'}
          </button>
        </div>

        {adoptScan && (
          <div className="flex flex-col gap-4">
            <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-3">
              <div className="flex items-center justify-between">
                <span className="text-[13px] font-medium text-[var(--text-primary)]">
                  Ready to adopt ({adoptScan.ready.length})
                </span>
                {adoptScan.ready.length > 0 && (
                  <button
                    type="button"
                    onClick={handleAdoptAllReady}
                    className="h-7 px-3 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium"
                  >
                    Adopt all
                  </button>
                )}
              </div>
              {adoptScan.ready.length === 0 ? (
                <div className="text-[12px] text-[var(--text-muted)]">
                  No new unique or byte-identical skills waiting to be adopted.
                </div>
              ) : (
                <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                  {adoptScan.ready.map((r) => (
                    <div
                      key={r.slug}
                      className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px]"
                    >
                      <div className="font-mono text-[var(--text-primary)]">{r.slug}</div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {r.instances.map((i) => i.target_id).join(', ')}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {adoptScan.conflicts.length > 0 && (
              <div className="p-4 rounded-[8px] border border-[var(--status-modified)] bg-[var(--bg-surface)] flex flex-col gap-3">
                <div className="text-[13px] font-medium text-[var(--status-modified)]">
                  Divergent conflicts ({adoptScan.conflicts.length}) — choose canonical copy
                </div>
                {adoptScan.conflicts.map((c) => (
                  <div
                    key={c.slug}
                    className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-3"
                  >
                    <div className="flex items-center justify-between">
                      <span className="font-mono text-[13px] text-[var(--text-primary)]">{c.slug}</span>
                      <button
                        type="button"
                        onClick={() => handleResolveAdoptConflict(c.slug)}
                        className="h-7 px-3 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px]"
                      >
                        Adopt selected copy
                      </button>
                    </div>
                    <div className="flex flex-col gap-1">
                      {c.instances.map((inst) => (
                        <label key={inst.path} className="flex items-center gap-2 font-mono text-[11px]">
                          <input
                            type="radio"
                            name={`conflict-${c.slug}`}
                            checked={conflictPicks[c.slug] === inst.path}
                            onChange={() =>
                              setConflictPicks((prev) => ({ ...prev, [c.slug]: inst.path }))
                            }
                          />
                          <span>
                            {inst.target_id}: {inst.path} (~{inst.body_tokens_est} tok)
                          </span>
                        </label>
                      ))}
                    </div>
                    {c.diffs[0] && <DiffViewer diff={c.diffs[0]} />}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* Apply Profile Dry-Run Preview Modal */}
      <dialog ref={applyDialogRef} aria-labelledby="apply-profile-title">
        <div className="w-[min(520px,92vw)] flex flex-col">
          <div className="flex items-center justify-between px-5 py-3.5 border-b border-[var(--border-hairline)]">
            <h1 id="apply-profile-title" className="text-[16px] font-medium m-0">
              Apply profile: {applyPreview?.profile_name}
            </h1>
            <button
              type="button"
              onClick={() => applyDialogRef.current?.close()}
              aria-label="Close profile preview"
              className="p-1 text-[var(--text-muted)]"
            >
              <X size={16} strokeWidth={1.5} aria-hidden="true" />
            </button>
          </div>
          <div className="p-5 flex flex-col gap-3 text-[12px] font-mono">
            <div>Enable ({applyPreview?.to_enable.length ?? 0}):</div>
            <div className="text-[var(--status-synced)]">
              {applyPreview?.to_enable.join(', ') || 'none'}
            </div>
            <div>Disable ({applyPreview?.to_disable.length ?? 0}):</div>
            <div className="text-[var(--status-warn)]">
              {applyPreview?.to_disable.join(', ') || 'none'}
            </div>
          </div>
          <div className="flex items-center justify-end gap-2 px-5 py-3 border-t border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
            <button
              type="button"
              autoFocus
              onClick={() => applyDialogRef.current?.close()}
              className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px]"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={confirmApplyProfile}
              className="h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium"
            >
              Apply profile
            </button>
          </div>
        </div>
      </dialog>
    </div>
  );
};
