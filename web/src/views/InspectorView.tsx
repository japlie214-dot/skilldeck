import React, { useEffect, useState } from 'react';
import { ArrowLeft, FileText, GitCompare, Package, ShieldCheck } from 'lucide-react';
import { api } from '../api/client';
import { RUNTIME_DISPLAY, type SkillSourceCopy } from '../api/grouping';
import type { DirectoryDiff, PathInspectResponse, PluginBundleEntry } from '../api/types';
import { DiffViewer } from '../components/DiffViewer';
import { MarkdownPreview } from '../components/MarkdownPreview';
import { SkillEditor } from '../components/SkillEditor';
import { StatusPill, lintTone, riskTone } from '../components/StatusPill';

export type InspectorTab = 'preview' | 'copies' | 'manifest' | 'security';

export interface InspectTarget {
  path: string;
  slug: string;
  originLabel?: string;
  creator?: string;
  initialTab?: InspectorTab;
  copies?: SkillSourceCopy[];
  bundles?: PluginBundleEntry[];
}

export const InspectorView: React.FC<{
  target: InspectTarget;
  onBack: () => void;
  onJumpToSecurity: () => void;
  onNotify: (msg: string) => void;
}> = ({ target, onBack, onJumpToSecurity, onNotify }) => {
  const [inspect, setInspect] = useState<PathInspectResponse | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [activeFile, setActiveFile] = useState('SKILL.md');
  const [fileText, setFileText] = useState('');
  const [tab, setTab] = useState<InspectorTab>(target.initialTab ?? 'preview');
  const [diffResult, setDiffResult] = useState<DirectoryDiff | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setInspect(null);
    setErrorMsg(null);
    setDiffResult(null);
    setTab(target.initialTab ?? 'preview');

    const load = async () => {
      try {
        const meta = await api.inspectPath(target.path);
        if (cancelled) return;
        setInspect(meta);

        const preferredManifest = [
          '.claude-plugin/plugin.json',
          '.cursor-plugin/plugin.json',
          '.codex-plugin/plugin.json',
          'plugin.json',
          'gemini-extension.json',
        ].find((cand) => meta.files.some((f) => f.rel_path === cand));

        const initialRel =
          target.initialTab === 'manifest' && preferredManifest
            ? preferredManifest
            : meta.files.some((f) => f.rel_path === 'SKILL.md')
              ? 'SKILL.md'
              : (preferredManifest ?? meta.files[0]?.rel_path ?? '');

        if (initialRel) {
          const file = await api.inspectPathFile(target.path, initialRel);
          if (cancelled) return;
          setActiveFile(file.rel_path);
          setFileText(file.content);
        } else {
          setActiveFile('');
          setFileText('');
        }
      } catch (err) {
        if (cancelled) return;
        const msg = err instanceof Error ? err.message : 'Failed to inspect path';
        setErrorMsg(msg);
        onNotify(msg);
      }
    };

    void load();
    return () => {
      cancelled = true;
    };
  }, [target, onNotify]);

  const handleSelectFile = async (relPath: string) => {
    try {
      const f = await api.inspectPathFile(target.path, relPath);
      setActiveFile(f.rel_path);
      setFileText(f.content);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to read file');
    }
  };

  const handleCompareCopies = async (a: SkillSourceCopy, b: SkillSourceCopy) => {
    setDiffLoading(true);
    try {
      const lblA = `${RUNTIME_DISPLAY[a.runtime] ?? a.runtime} (${a.hash.replace(/^sha256:/, '').slice(0, 8)})`;
      const lblB = `${RUNTIME_DISPLAY[b.runtime] ?? b.runtime} (${b.hash.replace(/^sha256:/, '').slice(0, 8)})`;
      const res = await api.getInventoryDiff(a.path, b.path, lblA, lblB);
      setDiffResult(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Diff comparison failed');
    } finally {
      setDiffLoading(false);
    }
  };

  if (!inspect) {
    return (
      <div className="p-6 flex flex-col items-start gap-3">
        <button
          type="button"
          onClick={onBack}
          className="inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
        >
          <ArrowLeft size={14} strokeWidth={1.5} aria-hidden="true" />
          <span>Close</span>
        </button>
        {errorMsg ? (
          <div className="p-3 rounded-[8px] border border-[color-mix(in_srgb,var(--status-danger)_35%,transparent)] bg-[var(--bg-surface)] text-[13px] text-[var(--status-danger)]">
            Failed to inspect <strong className="font-mono">{target.slug}</strong>: {errorMsg}
          </div>
        ) : (
          <div className="text-[13px] text-[var(--text-muted)]">Loading {target.slug}…</div>
        )}
      </div>
    );
  }

  const copies = target.copies ?? [];
  const primaryBundle = target.bundles?.[0];

  return (
    <div className="flex flex-col gap-3 h-[calc(100vh-88px)] animate-panel-enter">
      {/* Header Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0">
          <button
            type="button"
            onClick={onBack}
            className="inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            <ArrowLeft size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Close</span>
          </button>
          <h1 className="text-[18px] font-medium font-mono text-[var(--text-primary)] m-0 truncate">
            {target.slug}
          </h1>
          <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
            read-only · {target.originLabel ?? 'discovered'}
          </span>
          {(inspect.declared_version || primaryBundle?.version) && (
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-secondary)]">
              v{inspect.declared_version ?? primaryBundle?.version}
            </span>
          )}
          <StatusPill label={inspect.scan_report.risk_grade} tone={riskTone(inspect.scan_report.risk_grade)} />
        </div>

        <button
          type="button"
          onClick={() => {
            onBack();
            onJumpToSecurity();
          }}
          className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
        >
          <ShieldCheck size={14} strokeWidth={1.5} aria-hidden="true" />
          <span>Full findings in Security</span>
        </button>
      </div>

      {/* 55% / 45% Split Drawer */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4 flex-1 min-h-0">
        {/* Left: Read-Only File Tree & CodeMirror 6 */}
        <div className="lg:col-span-7 flex gap-3 min-h-0">
          <div className="w-[196px] shrink-0 flex flex-col border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden">
            <div className="px-3 py-2 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)]">
              Files ({inspect.files.length})
            </div>
            <ul className="flex-1 overflow-y-auto p-1.5 m-0 list-none flex flex-col gap-0.5">
              {inspect.files.map((f) => {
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
            <SkillEditor relPath={activeFile} value={fileText} readOnly />
          </div>
        </div>

        {/* Right: Inspector Tabs */}
        <div className="lg:col-span-5 flex flex-col border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] min-h-0 overflow-hidden">
          <div className="flex items-center gap-1 p-1.5 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] shrink-0">
            {(
              [
                ['preview', 'Preview'],
                ['copies', `Copies (${Math.max(1, copies.length)})`],
                ['manifest', 'Manifest'],
                ['security', `Security (${inspect.scan_report.unsuppressed_count})`],
              ] as const
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                onClick={() => setTab(id)}
                className={`h-7 px-2.5 rounded-[5px] text-[12px] ${
                  tab === id
                    ? 'bg-[var(--bg-surface)] text-[var(--text-primary)] font-medium border border-[var(--border-hairline)]'
                    : 'text-[var(--text-muted)] hover:text-[var(--text-primary)]'
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-3">
            {tab === 'preview' && (
              <div className="flex flex-col gap-3">
                <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] flex flex-col gap-1">
                  <div className="font-mono font-medium text-[var(--text-primary)]">{inspect.frontmatter.name}</div>
                  <p className="m-0 text-[var(--text-secondary)]">{inspect.frontmatter.description}</p>
                </div>
                <MarkdownPreview markdown={inspect.body_markdown} />
              </div>
            )}

            {tab === 'copies' && (
              <div className="flex flex-col gap-3">
                <div className="text-[12px] text-[var(--text-secondary)]">
                  Per-harness installations for <strong className="font-mono">{target.slug}</strong>.
                  {copies.length > 1 && ' Select Compare to inspect directory diffs.'}
                </div>

                {(copies.length > 0 ? copies : [
                  {
                    kind: 'local' as const,
                    runtime: target.originLabel ?? 'local',
                    targetId: '',
                    qualifier: '',
                    version: inspect.declared_version,
                    hash: '',
                    path: inspect.path,
                    modifiedAt: null,
                    enabled: true,
                  },
                ]).map((c, idx) => (
                  <div
                    key={`${c.runtime}:${c.path}:${idx}`}
                    className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1.5 text-[12px]"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-medium text-[var(--text-primary)]">
                        {RUNTIME_DISPLAY[c.runtime] ?? c.runtime}
                        {c.qualifier ? ` · ${c.qualifier}` : ''}
                      </span>
                      <div className="flex items-center gap-1.5 font-mono text-[11px]">
                        {c.version && (
                          <span className="px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
                            v{c.version}
                          </span>
                        )}
                        {c.hash && (
                          <span className="text-[var(--text-muted)]">
                            {c.hash.replace(/^sha256:/, '').slice(0, 10)}
                          </span>
                        )}
                      </div>
                    </div>
                    <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                      {c.path}
                    </div>
                    {c.modifiedAt && (
                      <div className="font-mono text-[10px] text-[var(--text-muted)]">
                        Modified: {c.modifiedAt}
                      </div>
                    )}
                    {copies.length > 1 && idx > 0 && (
                      <div className="pt-1">
                        <button
                          type="button"
                          disabled={diffLoading}
                          onClick={() => handleCompareCopies(copies[0], c)}
                          className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[11px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)]"
                        >
                          <GitCompare size={12} strokeWidth={1.5} aria-hidden="true" />
                          <span>Compare with {RUNTIME_DISPLAY[copies[0].runtime] ?? copies[0].runtime}</span>
                        </button>
                      </div>
                    )}
                  </div>
                ))}

                {diffLoading && (
                  <div className="text-[12px] text-[var(--text-muted)] font-mono">Computing diff…</div>
                )}
                {diffResult && <DiffViewer diff={diffResult} emptyText="Directories are identical." />}
              </div>
            )}

            {tab === 'manifest' && (
              <div className="flex flex-col gap-3 text-[12px]">
                <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1.5">
                  <div className="font-medium text-[var(--text-primary)] flex items-center gap-1.5">
                    <Package size={14} strokeWidth={1.5} aria-hidden="true" />
                    <span>Manifest metadata</span>
                  </div>
                  <div className="grid grid-cols-[110px_1fr] gap-y-1 text-[12px]">
                    <span className="text-[var(--text-muted)]">Creator</span>
                    <span className="font-mono">{target.creator || inspect.creator}</span>
                    <span className="text-[var(--text-muted)]">Version</span>
                    <span className="font-mono">{inspect.declared_version ?? primaryBundle?.version ?? 'unversioned'}</span>
                    {primaryBundle?.marketplace && (
                      <>
                        <span className="text-[var(--text-muted)]">Marketplace</span>
                        <span className="font-mono">{primaryBundle.marketplace}</span>
                      </>
                    )}
                    {(inspect.frontmatter.license || primaryBundle?.license) && (
                      <>
                        <span className="text-[var(--text-muted)]">License</span>
                        <span className="font-mono">{inspect.frontmatter.license ?? primaryBundle?.license}</span>
                      </>
                    )}
                    {(inspect.frontmatter.compatibility || primaryBundle?.compatibility) && (
                      <>
                        <span className="text-[var(--text-muted)]">Compatibility</span>
                        <span className="font-mono">{inspect.frontmatter.compatibility ?? primaryBundle?.compatibility}</span>
                      </>
                    )}
                    {primaryBundle?.repository && (
                      <>
                        <span className="text-[var(--text-muted)]">Repository</span>
                        <span className="font-mono break-all">{primaryBundle.repository}</span>
                      </>
                    )}
                  </div>
                </div>

                {primaryBundle && (
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2">
                    <div className="font-medium text-[var(--text-primary)]">
                      Bundled plugin assets ({primaryBundle.assets.length})
                    </div>
                    <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                      {primaryBundle.component_counts.skills} skills · {primaryBundle.component_counts.mcp_servers} MCP ·{' '}
                      {primaryBundle.component_counts.hooks} hooks · {primaryBundle.component_counts.agents} agents ·{' '}
                      {primaryBundle.component_counts.scripts} scripts
                    </div>
                    {primaryBundle.assets.length > 0 && (
                      <ul className="m-0 pl-4 font-mono text-[11px] text-[var(--text-muted)] max-h-48 overflow-y-auto">
                        {primaryBundle.assets.map((a) => (
                          <li key={a}>{a}</li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </div>
            )}

            {tab === 'security' && (
              <div className="flex flex-col gap-3">
                <div className="flex items-center justify-between text-[12px] text-[var(--text-secondary)]">
                  <span>
                    Tool blast radius:{' '}
                    <strong className="font-mono text-[var(--text-primary)]">
                      {inspect.scan_report.tool_blast_radius}
                    </strong>
                  </span>
                  <span className="font-mono text-[var(--text-muted)]">
                    {inspect.description_chars} ch · ~{inspect.body_tokens_est} tok
                  </span>
                </div>

                {inspect.scan_report.findings.length === 0 ? (
                  <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--status-synced)]">
                    No static findings triggered by Stage 1 baseline rules.
                  </div>
                ) : (
                  inspect.scan_report.findings.map((f, i) => (
                    <div
                      key={i}
                      className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1.5"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono text-[12px] text-[var(--text-primary)]">{f.rule_id}</span>
                        <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {f.rel_path}:{f.line} ({f.scope})
                      </div>
                      <p className="text-[12px] text-[var(--text-secondary)] m-0">{f.message}</p>
                    </div>
                  ))
                )}

                {inspect.lint_issues.length > 0 && (
                  <div className="flex flex-col gap-2">
                    <div className="text-[12px] font-medium text-[var(--text-primary)]">Portability notes</div>
                    {inspect.lint_issues.map((issue, idx) => (
                      <div
                        key={idx}
                        className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px]"
                      >
                        <div className="flex items-center justify-between">
                          <span className="font-mono">{issue.rule_id}</span>
                          <StatusPill label={issue.severity} tone={lintTone(issue.severity)} />
                        </div>
                        <p className="m-0 mt-1 text-[var(--text-secondary)]">{issue.message}</p>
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
