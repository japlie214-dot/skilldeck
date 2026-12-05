import React, { useEffect, useState } from 'react';
import { Check, ShieldAlert, Trash2, Upload } from 'lucide-react';
import { api } from '../api/client';
import type {
  DiscoveredSkillCandidate,
  QuarantineDetail,
  QuarantineItemRecord,
  TargetInfo,
} from '../api/types';
import { DiffViewer } from '../components/DiffViewer';
import { SkillEditor } from '../components/SkillEditor';
import { StatusPill, riskTone } from '../components/StatusPill';

export const QuarantineView: React.FC<{
  items: QuarantineItemRecord[];
  targets: TargetInfo[];
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ items, targets, onRefreshAll, onNotify }) => {
  const [selectedId, setSelectedId] = useState<string | null>(() => items[0]?.id ?? null);
  const [detail, setDetail] = useState<QuarantineDetail | null>(null);
  const [activeFile, setActiveFile] = useState('SKILL.md');
  const [fileContent, setFileContent] = useState('');

  const [sourceInput, setSourceInput] = useState('');
  const [ingesting, setIngesting] = useState(false);
  const [candidates, setCandidates] = useState<DiscoveredSkillCandidate[] | null>(null);

  const [selectedTargets, setSelectedTargets] = useState<string[]>([]);
  const [acceptedFps, setAcceptedFps] = useState<Record<string, string>>({});
  const [confirmHighRisk, setConfirmHighRisk] = useState(false);
  const [overrideSlug, setOverrideSlug] = useState('');
  const [approving, setApproving] = useState(false);

  useEffect(() => {
    if (selectedId && items.some((i) => i.id === selectedId)) return;
    setSelectedId(items[0]?.id ?? null);
  }, [items, selectedId]);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      return;
    }
    setConfirmHighRisk(false);
    setAcceptedFps({});
    setSelectedTargets(targets.filter((t) => t.detected && !t.def.secondary).map((t) => t.def.id));
    api
      .getQuarantine(selectedId)
      .then((d) => {
        setDetail(d);
        setOverrideSlug(d.item.proposed_slug);
        const firstFile = d.files[0] ?? 'SKILL.md';
        setActiveFile(firstFile);
        return api.getQuarantineFile(selectedId, firstFile).then((f) => setFileContent(f.content));
      })
      .catch((err) => onNotify(err instanceof Error ? err.message : 'Failed to load detail'));
  }, [selectedId]);

  const handleIngest = async (e: React.FormEvent, chosenPath?: string) => {
    e.preventDefault();
    if (!sourceInput.trim()) return;
    setIngesting(true);
    setCandidates(null);
    try {
      const outcome = await api.ingestQuarantine({
        source: sourceInput.trim(),
        skill_path: chosenPath,
      });
      if (outcome.kind === 'needs_selection') {
        setCandidates(outcome.candidates);
      } else {
        setSourceInput('');
        const firstId = outcome.items[0]?.item.id;
        if (firstId) setSelectedId(firstId);
        await onRefreshAll();
        onNotify(`Staged ${outcome.items.length} item(s) in quarantine`);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Ingest failed');
    } finally {
      setIngesting(false);
    }
  };

  const handleSelectFile = async (rel: string) => {
    if (!selectedId) return;
    setActiveFile(rel);
    try {
      const f = await api.getQuarantineFile(selectedId, rel);
      setFileContent(f.content);
    } catch {
      setFileContent('(binary or unreadable UTF-8 file)');
    }
  };

  const handleApprove = async () => {
    if (!detail) return;
    setApproving(true);
    try {
      const accept_baselines = detail.scan_report.findings
        .filter((f) => acceptedFps[f.fingerprint] !== undefined)
        .map((f) => ({
          rule_id: f.rule_id,
          fingerprint: f.fingerprint,
          reason: acceptedFps[f.fingerprint] || 'Approved during quarantine review',
        }));

      const approved = await api.approveQuarantine(detail.item.id, {
        target_ids: selectedTargets,
        accept_baselines,
        override_slug: overrideSlug.trim() || undefined,
        confirm_high_risk: confirmHighRisk,
      });
      await onRefreshAll();
      onNotify(`Approved '${approved.slug}' into vault`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Approval failed');
    } finally {
      setApproving(false);
    }
  };

  const handleReject = async () => {
    if (!detail) return;
    try {
      await api.rejectQuarantine(detail.item.id);
      await onRefreshAll();
      onNotify('Rejected and purged quarantine item');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Reject failed');
    }
  };

  const unsuppressedRemaining = detail
    ? detail.scan_report.findings.filter(
        (f) => !f.suppressed && acceptedFps[f.fingerprint] === undefined,
      )
    : [];
  const needsRiskConfirm = unsuppressedRemaining.some(
    (f) => f.severity === 'high' || f.severity === 'critical',
  );

  return (
    <section
      id="section-quarantine"
      tabIndex={-1}
      aria-labelledby="quarantine-heading"
      className="flex flex-col gap-4 max-w-[1600px] pt-6 border-t border-[var(--border-hairline)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center gap-2.5">
            <ShieldAlert size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <h2 id="quarantine-heading" className="text-[18px] font-medium tracking-tight text-[var(--text-primary)] m-0">
              Quarantine & security preflight
            </h2>
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)] tabular-nums">
              {items.length} queued
            </span>
          </div>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Ingest skills from GitHub, local folders, plugins, or zip archives to scan scripts and Unicode bytes before promoting to your vault.
          </p>
        </div>
      </div>

      {/* Top Ingest Bar */}
      <form
        onSubmit={(e) => handleIngest(e)}
        className="flex flex-wrap items-center gap-2 p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)]"
      >
        <label htmlFor="ingest-source" className="visually-hidden">
          Skill source URL, GitHub shorthand, local directory, or archive path
        </label>
        <input
          id="ingest-source"
          type="text"
          value={sourceInput}
          onChange={(e) => setSourceInput(e.target.value)}
          placeholder="owner/repo, owner/repo@ref, https://..., ./local-skill, or C:\path\skill.zip"
          className="flex-1 min-w-[280px] h-9 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[13px] text-[var(--text-primary)]"
        />
        <button
          type="submit"
          disabled={ingesting || !sourceInput.trim()}
          className="inline-flex items-center gap-1.5 h-9 px-4 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium disabled:opacity-40"
        >
          <Upload size={14} strokeWidth={1.5} aria-hidden="true" />
          <span>{ingesting ? 'Fetching & scanning...' : 'Stage in quarantine'}</span>
        </button>
      </form>

      {candidates && (
        <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-2">
          <div className="text-[13px] font-medium text-[var(--text-primary)]">
            Multiple skills discovered in repository — pick one to stage:
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
            {candidates.map((c) => (
              <button
                key={c.skill_md_path}
                type="button"
                onClick={(e) => handleIngest(e as unknown as React.FormEvent, c.rel_skill_dir || '.')}
                className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-left hover:bg-[var(--bg-raised)]"
              >
                <div className="font-mono text-[13px] text-[var(--text-primary)]">
                  {c.proposed_slug}
                </div>
                <div className="font-mono text-[11px] text-[var(--text-muted)]">
                  {c.skill_md_path}
                </div>
                <p className="text-[12px] text-[var(--text-secondary)] m-0 mt-1 line-clamp-2">
                  {c.description}
                </p>
              </button>
            ))}
          </div>
        </div>
      )}

      {items.length === 0 ? (
        <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-muted)]">
          Quarantine queue is empty. Paste a GitHub repo or local path above, or click <span className="font-mono text-[var(--text-primary)]">Stage copy</span> on any plugin above to inspect it before adding to your vault.
        </div>
      ) : (
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        <div className="lg:col-span-3 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden">
          <div className="px-3 py-2.5 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex items-center justify-between">
            <h3 className="text-[13px] font-medium text-[var(--text-primary)] m-0">
              Review queue
            </h3>
            <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">
              {items.length}
            </span>
          </div>
          <ul className="p-1.5 m-0 list-none flex flex-col gap-1">
            {items.map((item) => {
              const active = item.id === selectedId;
              return (
                <li key={item.id}>
                  <button
                    type="button"
                    onClick={() => setSelectedId(item.id)}
                    className={`w-full p-2.5 rounded-[6px] text-left flex flex-col gap-1 border transition-colors duration-100 ${
                      active
                        ? 'bg-[var(--bg-raised)] border-[var(--border-strong)]'
                        : 'bg-transparent border-transparent hover:bg-[var(--bg-subtle)]'
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-mono text-[13px] font-medium text-[var(--text-primary)] truncate">
                        {item.proposed_slug}
                      </span>
                      <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                        {item.replaces_slug ? 'UPDATE' : 'NEW'}
                      </span>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                        {item.source_commit ? item.source_commit.slice(0, 7) : item.source_type}
                      </span>
                      <StatusPill label={item.risk_grade} tone={riskTone(item.risk_grade)} />
                    </div>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>

        <div className="lg:col-span-9 flex flex-col gap-4">
          {detail ? (
            <>
              {/* Delta Summary Strip */}
              <div className="p-3.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-col gap-1">
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-[15px] font-medium text-[var(--text-primary)]">
                      {detail.item.proposed_slug}
                    </span>
                    <StatusPill
                      label={detail.scan_report.risk_grade}
                      tone={riskTone(detail.scan_report.risk_grade)}
                    />
                  </div>
                  <div className="font-mono text-[12px] text-[var(--text-muted)]">
                    {detail.item.source_locator}
                    {detail.item.source_commit && ` · ${detail.item.source_commit.slice(0, 7)}`}
                    {detail.token_delta !== null &&
                      ` · ${detail.token_delta >= 0 ? '+' : ''}${detail.token_delta} est. tokens`}
                    {detail.new_findings.length > 0 &&
                      ` · ${detail.new_findings.length} new finding(s)`}
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  <label htmlFor="override-slug" className="text-[12px] text-[var(--text-muted)]">
                    Slug
                  </label>
                  <input
                    id="override-slug"
                    type="text"
                    value={overrideSlug}
                    onChange={(e) => setOverrideSlug(e.target.value)}
                    className="h-8 w-44 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[12px]"
                  />
                </div>
              </div>

              {/* Update Diff OR Read-Only Source Browser */}
              {detail.update_diff ? (
                <DiffViewer diff={detail.update_diff} emptyText="No textual diff vs. vault" />
              ) : (
                <div className="grid grid-cols-1 md:grid-cols-12 gap-3 h-[340px]">
                  <div className="md:col-span-3 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-y-auto p-1.5">
                    {detail.files.map((rel) => (
                      <button
                        key={rel}
                        type="button"
                        onClick={() => handleSelectFile(rel)}
                        className={`w-full px-2.5 py-1.5 rounded-[6px] text-left font-mono text-[12px] truncate ${
                          rel === activeFile
                            ? 'bg-[var(--bg-raised)] text-[var(--text-primary)]'
                            : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
                        }`}
                      >
                        {rel}
                      </button>
                    ))}
                  </div>
                  <div className="md:col-span-9 min-h-0">
                    <SkillEditor relPath={activeFile} value={fileContent} readOnly />
                  </div>
                </div>
              )}

              {/* Security Gate Checklist */}
              <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-3">
                <div className="flex items-center justify-between">
                  <h3 className="text-[14px] font-medium text-[var(--text-primary)] m-0 flex items-center gap-2">
                    <ShieldAlert size={15} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
                    <span>Security preflight checklist</span>
                  </h3>
                  <span className="font-mono text-[11px] text-[var(--text-muted)]">
                    {unsuppressedRemaining.length} unsuppressed
                  </span>
                </div>

                {detail.scan_report.findings.length === 0 ? (
                  <div className="text-[13px] text-[var(--status-synced)]">
                    Clean scan — zero adversarial Unicode, ANSI escapes, or risky script patterns.
                  </div>
                ) : (
                  <div className="flex flex-col gap-2">
                    {detail.scan_report.findings.map((f) => {
                      const checked = acceptedFps[f.fingerprint] !== undefined;
                      return (
                        <div
                          key={`${f.rule_id}:${f.fingerprint}:${f.line}`}
                          className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1.5"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="font-mono text-[12px] text-[var(--text-primary)]">
                              {f.rule_id} · {f.rel_path}:{f.line}
                            </span>
                            <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                          </div>
                          <div className="text-[12px] text-[var(--text-secondary)]">{f.message}</div>
                          <pre className="p-2 m-0 rounded-[4px] bg-[var(--bg-surface)] font-mono text-[11px] overflow-x-auto">
                            {f.snippet}
                          </pre>
                          {!f.suppressed && (
                            <label className="inline-flex items-center gap-2 text-[12px] text-[var(--text-secondary)]">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={(e) => {
                                  setAcceptedFps((prev) => {
                                    const next = { ...prev };
                                    if (e.target.checked) next[f.fingerprint] = 'Verified in quarantine';
                                    else delete next[f.fingerprint];
                                    return next;
                                  });
                                }}
                              />
                              <span>Accept & suppress fingerprint in scan_baselines</span>
                            </label>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}

                {needsRiskConfirm && (
                  <label className="flex items-center gap-2 p-2.5 rounded-[6px] border border-[var(--status-danger)] text-[13px] text-[var(--status-danger)]">
                    <input
                      type="checkbox"
                      checked={confirmHighRisk}
                      onChange={(e) => setConfirmHighRisk(e.target.checked)}
                    />
                    <span>I reviewed the unsuppressed high/critical findings and still want to approve</span>
                  </label>
                )}
              </div>

              {/* Target Assignment & Action Bar */}
              <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-3 text-[12px] text-[var(--text-secondary)]">
                  <span className="text-[var(--text-muted)]">Enable on:</span>
                  {targets
                    .filter((t) => !t.def.secondary || t.detected)
                    .map((t) => {
                      const active = selectedTargets.includes(t.def.id);
                      return (
                        <label key={t.def.id} className="inline-flex items-center gap-1.5">
                          <input
                            type="checkbox"
                            checked={active}
                            onChange={(e) => {
                              setSelectedTargets((prev) =>
                                e.target.checked
                                  ? [...prev, t.def.id]
                                  : prev.filter((id) => id !== t.def.id),
                              );
                            }}
                          />
                          <span>{t.def.label}</span>
                        </label>
                      );
                    })}
                </div>

                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={handleReject}
                    className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[13px] text-[var(--status-danger)]"
                  >
                    <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
                    <span>Reject & purge</span>
                  </button>
                  <button
                    type="button"
                    disabled={approving || (needsRiskConfirm && !confirmHighRisk)}
                    onClick={handleApprove}
                    className="inline-flex items-center gap-1.5 h-8 px-3.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium disabled:opacity-40"
                  >
                    <Check size={14} strokeWidth={1.5} aria-hidden="true" />
                    <span>{approving ? 'Approving...' : 'Approve & add to vault'}</span>
                  </button>
                </div>
              </div>
            </>
          ) : (
            <div className="p-8 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-muted)]">
              Select a staged item from the left queue to inspect its contents and security report.
            </div>
          )}
        </div>
      </div>
      )}
    </section>
  );
};
