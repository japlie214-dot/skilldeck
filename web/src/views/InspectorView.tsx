import React, { useEffect, useState } from 'react';
import {
  ArrowLeft,
  ChevronDown,
  FileText,
  Plus,
  Save,
  Trash2,
} from 'lucide-react';
import { api } from '../api/client';
import type { DirectoryDiff, SkillDetailResponse } from '../api/types';
import { DiffViewer } from '../components/DiffViewer';
import { MarkdownPreview } from '../components/MarkdownPreview';
import { SkillEditor } from '../components/SkillEditor';
import { StatusPill, driftTone, lintTone, riskTone } from '../components/StatusPill';

type InspectorTab = 'preview' | 'projections' | 'security' | 'budgets';

export type InspectTarget =
  | { kind: 'vault'; slug: string }
  | {
      kind: 'path';
      path: string;
      slug: string;
      originLabel?: string;
      creator?: string;
    };

export const InspectorView: React.FC<{
  target: InspectTarget;
  editInitial?: boolean;
  onBack: () => void;
  onRefreshMatrix: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ target, onBack, onRefreshMatrix, onNotify }) => {
  const isReadOnlyPath = target.kind === 'path';
  const slug = target.slug;
  const [detail, setDetail] = useState<SkillDetailResponse | null>(null);
  const [activeFile, setActiveFile] = useState('SKILL.md');
  const [editorText, setEditorText] = useState('');
  const [savedText, setSavedText] = useState('');
  const [tab, setTab] = useState<InspectorTab>('preview');
  const [saving, setSaving] = useState(false);

  const [newFileName, setNewFileName] = useState('');
  const [addingFile, setAddingFile] = useState(false);

  const [suppressingFp, setSuppressingFp] = useState<string | null>(null);
  const [suppressReason, setSuppressReason] = useState('');
  const [showAck, setShowAck] = useState(false);

  const [projDiff, setProjDiff] = useState<{ id: string; diff: DirectoryDiff } | null>(null);

  const loadDetailAndFile = async (fileToLoad: string) => {
    try {
      if (target.kind === 'path') {
        const [p, f] = await Promise.all([
          api.inspectPath(target.path),
          api.inspectPathFile(target.path, fileToLoad),
        ]);
        const synthetic: SkillDetailResponse = {
          skill: {
            slug: target.slug || p.slug_hint,
            display_name: p.frontmatter.name,
            description: p.frontmatter.description,
            description_chars: p.description_chars,
            body_tokens_est: p.body_tokens_est,
            frontmatter_json: JSON.stringify(p.frontmatter),
            has_scripts: p.files.some((item) => item.rel_path.startsWith('scripts/')),
            has_openai_yaml: false,
            source_type: target.originLabel?.toLowerCase() ?? 'local',
            source_locator: p.path,
            source_url: null,
            source_ref: null,
            source_commit: null,
            source_skill_path: p.path,
            vault_hash: target.creator ?? p.creator,
            lint_status: p.lint_issues.some((i) => i.severity === 'error')
              ? 'error'
              : p.lint_issues.length > 0
                ? 'warn'
                : 'clean',
            risk_grade: p.scan_report.risk_grade,
            created_at: '',
            updated_at: '',
          },
          frontmatter: p.frontmatter,
          body_markdown: p.body_markdown,
          files: p.files,
          projections: [],
          scan_report: p.scan_report,
          lint_issues: p.lint_issues,
          baselines: [],
          trigger_overlaps: [],
        };
        setDetail(synthetic);
        setActiveFile(f.rel_path);
        setEditorText(f.content);
        setSavedText(f.content);
      } else {
        const [d, f] = await Promise.all([
          api.getSkill(target.slug),
          api.getSkillFile(target.slug, fileToLoad),
        ]);
        setDetail(d);
        setActiveFile(f.rel_path);
        setEditorText(f.content);
        setSavedText(f.content);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to load skill');
    }
  };

  useEffect(() => {
    setDetail(null);
    setTab('preview');
    loadDetailAndFile('SKILL.md');
  }, [target]);

  const isDirty = !isReadOnlyPath && editorText !== savedText;

  const handleSave = async () => {
    if (!detail || saving || isReadOnlyPath) return;
    setSaving(true);
    try {
      await api.putSkillFile(slug, activeFile, editorText);
      setSavedText(editorText);
      const updated = await api.getSkill(slug);
      setDetail(updated);
      await onRefreshMatrix();
      onNotify(`Saved ${activeFile}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Save failed');
    } finally {
      setSaving(false);
    }
  };

  const handleSelectFile = async (relPath: string) => {
    if (relPath === activeFile) return;
    if (isDirty && !window.confirm(`Discard unsaved changes in ${activeFile}?`)) {
      return;
    }
    try {
      const f =
        target.kind === 'path'
          ? await api.inspectPathFile(target.path, relPath)
          : await api.getSkillFile(slug, relPath);
      setActiveFile(f.rel_path);
      setEditorText(f.content);
      setSavedText(f.content);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to open file');
    }
  };

  const handleCreateFile = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newFileName.trim();
    if (!clean) return;
    try {
      await api.putSkillFile(slug, clean, clean.endsWith('.md') ? '# Notes\n' : '');
      setNewFileName('');
      setAddingFile(false);
      await loadDetailAndFile(clean);
      onNotify(`Created ${clean}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to create file');
    }
  };

  const handleSuppress = async (ruleId: string, fingerprint: string) => {
    try {
      await api.createBaseline({
        skill_slug: slug,
        rule_id: ruleId,
        fingerprint,
        reason: suppressReason.trim() || 'Accepted in inspector',
      });
      setSuppressingFp(null);
      setSuppressReason('');
      const updated = await api.getSkill(slug);
      setDetail(updated);
      await onRefreshMatrix();
      onNotify('Finding suppressed in baseline');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Baseline failed');
    }
  };

  const handleDeleteBaseline = async (id: string) => {
    try {
      await api.deleteBaseline(id);
      const updated = await api.getSkill(slug);
      setDetail(updated);
      await onRefreshMatrix();
      onNotify('Baseline suppression removed');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to remove baseline');
    }
  };

  const handleDeleteSkill = async () => {
    if (!window.confirm(`Remove canonical skill '${slug}' from vault (backup will be kept)?`)) {
      return;
    }
    try {
      await api.deleteSkill(slug, true);
      await onRefreshMatrix();
      onNotify(`Removed ${slug}`);
      onBack();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Delete failed');
    }
  };

  if (!detail) {
    return (
      <div className="p-6 text-[13px] text-[var(--text-muted)]">Loading skill {slug}...</div>
    );
  }

  const unsuppressed = detail.scan_report.findings.filter((f) => !f.suppressed);
  const suppressed = detail.scan_report.findings.filter((f) => f.suppressed);

  return (
    <div className="flex flex-col gap-3 h-[calc(100vh-88px)] animate-panel-enter">
      {/* Header Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={onBack}
            className="inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            <ArrowLeft size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Close</span>
          </button>
          <h1 className="text-[18px] font-medium font-mono text-[var(--text-primary)] m-0 truncate">
            {detail.skill.slug}
          </h1>
          {isReadOnlyPath && (
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
              read-only · {target.originLabel ?? 'external'}
            </span>
          )}
          <StatusPill label={detail.skill.risk_grade} tone={riskTone(detail.skill.risk_grade)} />
          <StatusPill label={`lint: ${detail.skill.lint_status}`} tone={lintTone(detail.skill.lint_status)} />
          <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums truncate max-w-[260px]">
            {isReadOnlyPath ? detail.skill.source_locator : detail.skill.vault_hash.slice(0, 19)}
          </span>
        </div>

        {!isReadOnlyPath && (
        <div className="flex items-center gap-2">
          {isDirty && (
            <span className="font-mono text-[12px] text-[var(--status-warn)]">• Unsaved</span>
          )}
          <button
            type="button"
            onClick={handleSave}
            disabled={!isDirty || saving}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium disabled:opacity-40"
          >
            <Save size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>{saving ? 'Saving...' : 'Save'}</span>
            <kbd className="keycap">Ctrl+S</kbd>
          </button>
          <button
            type="button"
            onClick={handleDeleteSkill}
            className="inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--status-danger)] hover:bg-[var(--bg-subtle)]"
          >
            <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Remove</span>
          </button>
        </div>
        )}
      </div>

      {/* 55% / 45% Split Workbench */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4 flex-1 min-h-0">
        {/* Left 55% -> 7 cols: File Tree + CodeMirror 6 */}
        <div className="lg:col-span-7 flex gap-3 min-h-0">
          <div className="w-[184px] shrink-0 flex flex-col border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden">
            <div className="flex items-center justify-between px-3 py-2 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
              <span className="text-[12px] font-medium text-[var(--text-secondary)]">Files</span>
              {!isReadOnlyPath && (
              <button
                type="button"
                onClick={() => setAddingFile((v) => !v)}
                aria-label="Add file"
                className="p-0.5 rounded-[4px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              >
                <Plus size={14} strokeWidth={1.5} aria-hidden="true" />
              </button>
              )}
            </div>

            {addingFile && (
              <form onSubmit={handleCreateFile} className="p-2 border-b border-[var(--border-hairline)] flex flex-col gap-1.5">
                <input
                  type="text"
                  value={newFileName}
                  onChange={(e) => setNewFileName(e.target.value)}
                  placeholder="references/guide.md"
                  className="h-7 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[11px]"
                />
                <button
                  type="submit"
                  className="h-7 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[11px] font-medium"
                >
                  Add
                </button>
              </form>
            )}

            <ul className="flex-1 overflow-y-auto p-1.5 m-0 list-none flex flex-col gap-0.5">
              {detail.files.map((f) => {
                const active = f.rel_path === activeFile;
                return (
                  <li key={f.rel_path}>
                    <button
                      type="button"
                      onClick={() => handleSelectFile(f.rel_path)}
                      className={`w-full flex items-center justify-between gap-1.5 px-2 py-1.5 rounded-[6px] text-left font-mono text-[12px] ${
                        active
                          ? 'bg-[var(--bg-raised)] text-[var(--text-primary)]'
                          : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
                      }`}
                    >
                      <span className="flex items-center gap-1.5 min-w-0">
                        <FileText size={13} strokeWidth={1.5} className="text-[var(--text-muted)] shrink-0" aria-hidden="true" />
                        <span className="truncate">{f.rel_path}</span>
                      </span>
                      <span className="text-[10px] text-[var(--text-muted)] tabular-nums shrink-0">
                        {f.size_bytes}B
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>

          <div className="flex-1 min-w-0 min-h-[360px]">
            <SkillEditor
              relPath={activeFile}
              value={editorText}
              readOnly={isReadOnlyPath}
              onChange={setEditorText}
              onSave={handleSave}
            />
          </div>
        </div>

        {/* Right 45% -> 5 cols: Diagnostics Tabs */}
        <div className="lg:col-span-5 flex flex-col border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] min-h-0 overflow-hidden">
          <div
            role="tablist"
            aria-label="Skill diagnostics"
            className="flex items-center gap-1 px-2 pt-2 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] shrink-0"
          >
            {(
              [
                ['preview', 'Preview'],
                ['projections', `Projections (${detail.projections.length})`],
                ['security', `Security (${unsuppressed.length})`],
                ['budgets', `Budgets & Lint (${detail.lint_issues.length})`],
              ] as const
            ).map(([id, label]) => {
              const active = tab === id;
              return (
                <button
                  key={id}
                  role="tab"
                  type="button"
                  aria-selected={active}
                  onClick={() => setTab(id)}
                  className={`px-3 py-2 text-[12px] rounded-t-[6px] border-b-2 transition-colors duration-150 ${
                    active
                      ? 'border-[var(--accent-primary)] text-[var(--text-primary)] font-medium bg-[var(--bg-surface)]'
                      : 'border-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'
                  }`}
                >
                  {label}
                </button>
              );
            })}
          </div>

          <div role="tabpanel" className="flex-1 overflow-y-auto p-4 flex flex-col gap-4">
            {tab === 'preview' && (
              <>
                <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                      {detail.frontmatter.name}
                    </span>
                    {detail.frontmatter.license && (
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {detail.frontmatter.license}
                      </span>
                    )}
                  </div>
                  <p className="text-[13px] text-[var(--text-secondary)] m-0">
                    {detail.frontmatter.description}
                  </p>
                  {detail.scan_report.tool_tokens.length > 0 && (
                    <div className="flex flex-wrap gap-1 pt-1">
                      {detail.scan_report.tool_tokens.map((t) => (
                        <span
                          key={t}
                          className="font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--text-secondary)]"
                        >
                          {t}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
                <MarkdownPreview markdown={detail.body_markdown} />
              </>
            )}

            {tab === 'projections' && (
              <div className="flex flex-col gap-3">
                {detail.projections.length === 0 ? (
                  <p className="text-[13px] text-[var(--text-muted)] m-0">
                    Not projected to any target yet. Toggle targets from the Matrix.
                  </p>
                ) : (
                  detail.projections.map((p) => (
                    <div
                      key={p.id}
                      className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[13px] font-medium text-[var(--text-primary)]">
                          {p.target_label}{' '}
                          <span className="font-mono text-[11px] text-[var(--text-muted)]">
                            ({p.scope})
                          </span>
                        </span>
                        <StatusPill label={p.drift_state} tone={driftTone(p.drift_state)} />
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                        {p.resolved_path}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        <select
                          aria-label={`Sync mode for ${p.target_label}`}
                          value={p.sync_mode}
                          onChange={async (e) => {
                            try {
                              await api.putProjection({
                                skill_slug: p.skill_slug,
                                target_id: p.target_id,
                                scope: p.scope,
                                project_id: p.project_id,
                                enabled: p.enabled,
                                sync_mode: e.target.value as 'copy' | 'symlink' | 'codex_config',
                                git_exclude: p.git_exclude,
                              });
                              await loadDetailAndFile(activeFile);
                              onNotify(`Updated sync_mode to ${e.target.value}`);
                            } catch (err) {
                              onNotify(err instanceof Error ? err.message : 'Mode update failed');
                            }
                          }}
                          className="h-7 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] font-mono text-[11px]"
                        >
                          <option value="copy">copy</option>
                          <option value="symlink">symlink</option>
                          {p.target_id === 'universal_agents' && (
                            <option value="codex_config">codex_config</option>
                          )}
                        </select>

                        {(p.drift_state === 'target_modified' || p.drift_state === 'conflict') && (
                          <>
                            <button
                              type="button"
                              onClick={async () => {
                                const diff = await api.getProjectionDiff(p.id);
                                setProjDiff({ id: p.id, diff });
                              }}
                              className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px]"
                            >
                              Diff
                            </button>
                            <button
                              type="button"
                              onClick={async () => {
                                await api.resolveProjection(p.id, 'promote');
                                await loadDetailAndFile(activeFile);
                                await onRefreshMatrix();
                                onNotify('Promoted target edits to vault');
                              }}
                              className="h-7 px-2.5 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium"
                            >
                              Promote
                            </button>
                            <button
                              type="button"
                              onClick={async () => {
                                await api.resolveProjection(p.id, 'revert');
                                await loadDetailAndFile(activeFile);
                                await onRefreshMatrix();
                                onNotify('Reverted target to vault copy');
                              }}
                              className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--status-warn)]"
                            >
                              Revert
                            </button>
                          </>
                        )}
                      </div>
                      {projDiff?.id === p.id && (
                        <div className="pt-2">
                          <DiffViewer diff={projDiff.diff} />
                        </div>
                      )}
                    </div>
                  ))
                )}
              </div>
            )}

            {tab === 'security' && (
              <div className="flex flex-col gap-3">
                <div className="flex items-center justify-between text-[12px] text-[var(--text-secondary)]">
                  <span>
                    Tool blast radius:{' '}
                    <strong className="font-mono text-[var(--text-primary)]">
                      {detail.scan_report.tool_blast_radius}
                    </strong>
                  </span>
                  <span className="font-mono text-[var(--text-muted)] tabular-nums">
                    {unsuppressed.length} active · {suppressed.length} suppressed
                  </span>
                </div>

                {unsuppressed.length === 0 ? (
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--status-synced)]">
                    No active security findings.
                  </div>
                ) : (
                  unsuppressed.map((f) => (
                    <div
                      key={`${f.rule_id}:${f.line}:${f.fingerprint}`}
                      className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono text-[12px] text-[var(--text-primary)]">
                          {f.rule_id}
                        </span>
                        <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {f.rel_path}:{f.line} ({f.scope})
                      </div>
                      <p className="text-[12px] text-[var(--text-secondary)] m-0">{f.message}</p>
                      <pre className="p-2 m-0 rounded-[4px] bg-[var(--bg-surface)] border border-[var(--border-hairline)] font-mono text-[11px] overflow-x-auto text-[var(--text-primary)]">
                        {f.snippet}
                      </pre>
                      {suppressingFp === f.fingerprint ? (
                        <div className="flex items-center gap-2 pt-1">
                          <input
                            type="text"
                            value={suppressReason}
                            onChange={(e) => setSuppressReason(e.target.value)}
                            placeholder="Reason for accepting risk"
                            className="flex-1 h-7 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px]"
                          />
                          <button
                            type="button"
                            onClick={() => handleSuppress(f.rule_id, f.fingerprint)}
                            className="h-7 px-2.5 rounded-[4px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px]"
                          >
                            Confirm
                          </button>
                          <button
                            type="button"
                            onClick={() => setSuppressingFp(null)}
                            className="h-7 px-2 text-[12px] text-[var(--text-muted)]"
                          >
                            Cancel
                          </button>
                        </div>
                      ) : (
                        <div>
                          <button
                            type="button"
                            onClick={() => {
                              setSuppressingFp(f.fingerprint);
                              setSuppressReason('');
                            }}
                            className="h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)]"
                          >
                            Accept & suppress
                          </button>
                        </div>
                      )}
                    </div>
                  ))
                )}

                {detail.baselines.length > 0 && (
                  <div className="border-t border-[var(--border-hairline)] pt-3">
                    <button
                      type="button"
                      aria-expanded={showAck}
                      onClick={() => setShowAck((v) => !v)}
                      className="flex items-center gap-1.5 text-[12px] font-medium text-[var(--text-secondary)]"
                    >
                      <ChevronDown
                        size={14}
                        strokeWidth={1.5}
                        className={`transition-transform duration-150 ${showAck ? 'rotate-180' : ''}`}
                        aria-hidden="true"
                      />
                      <span>Acknowledged baselines ({detail.baselines.length})</span>
                    </button>
                    {showAck && (
                      <div className="mt-2 flex flex-col gap-2">
                        {detail.baselines.map((b) => (
                          <div
                            key={b.id}
                            className="flex items-center justify-between gap-2 p-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px]"
                          >
                            <div className="min-w-0">
                              <div className="font-mono text-[11px] text-[var(--text-primary)] truncate">
                                {b.rule_id} · {b.fingerprint.slice(0, 14)}
                              </div>
                              <div className="text-[11px] text-[var(--text-muted)] truncate">
                                {b.reason || 'Accepted'}
                              </div>
                            </div>
                            <button
                              type="button"
                              onClick={() => handleDeleteBaseline(b.id)}
                              className="h-7 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[11px] text-[var(--status-danger)] shrink-0"
                            >
                              Revoke
                            </button>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}

            {tab === 'budgets' && (
              <div className="flex flex-col gap-3">
                <div className="grid grid-cols-2 gap-3">
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
                    <div className="text-[11px] text-[var(--text-muted)]">Description chars</div>
                    <div className="text-[18px] font-mono tabular-nums text-[var(--text-primary)]">
                      {detail.skill.description_chars} / 1,024
                    </div>
                  </div>
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)]">
                    <div className="text-[11px] text-[var(--text-muted)]">Body tokens est.</div>
                    <div className="text-[18px] font-mono tabular-nums text-[var(--text-primary)]">
                      ~{detail.skill.body_tokens_est.toLocaleString()} / 5,000
                    </div>
                  </div>
                </div>

                {detail.lint_issues.length === 0 ? (
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--status-synced)]">
                    All spec and portability checks passed.
                  </div>
                ) : (
                  detail.lint_issues.map((issue, idx) => (
                    <div
                      key={idx}
                      className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono text-[12px] text-[var(--text-primary)]">
                          {issue.rule_id}
                        </span>
                        <StatusPill label={issue.severity} tone={lintTone(issue.severity)} />
                      </div>
                      <p className="text-[12px] text-[var(--text-secondary)] m-0">{issue.message}</p>
                    </div>
                  ))
                )}

                {detail.trigger_overlaps.length > 0 && (
                  <div className="flex flex-col gap-2 pt-2">
                    <h3 className="text-[13px] font-medium text-[var(--text-primary)] m-0">
                      Competing trigger descriptions
                    </h3>
                    {detail.trigger_overlaps.map((ov, i) => (
                      <div
                        key={i}
                        className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px]"
                      >
                        <div className="flex items-center justify-between">
                          <span className="font-mono text-[var(--text-primary)]">
                            {ov.skill_a === detail.skill.slug ? ov.skill_b : ov.skill_a}
                          </span>
                          <span className="font-mono text-[var(--status-warn)] tabular-nums">
                            {Math.round(ov.similarity * 100)}% overlap
                          </span>
                        </div>
                        <div className="text-[11px] text-[var(--text-muted)] mt-1 font-mono">
                          shared terms: {ov.shared_terms.join(', ')}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
