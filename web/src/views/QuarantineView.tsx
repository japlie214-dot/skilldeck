import React, { useEffect, useState } from 'react';
import { Bot, Clock, FileUp, Play, ShieldAlert, Trash2, Upload } from 'lucide-react';
import { api } from '../api/client';
import type {
  DiscoveredSkillCandidate,
  FullSecurityScanResponse,
  LlmConfig,
  QuarantineDetail,
  QuarantineItemRecord,
} from '../api/types';
import { SkillEditor } from '../components/SkillEditor';
import { StatusPill, riskTone } from '../components/StatusPill';

function formatTtlRemaining(expiresAt?: string | null): string {
  if (!expiresAt) return '30d TTL';
  const ms = Date.parse(expiresAt) - Date.now();
  if (Number.isNaN(ms)) return '30d TTL';
  if (ms <= 0) return 'expiring';
  const days = Math.ceil(ms / 86_400_000);
  return `${days}d left`;
}

function isolationBadgeLabel(harness: string): string {
  if (harness === 'cc') return 'Clean';
  if (harness === 'codex') return 'Clean context · host-read caveat';
  if (harness === 'agy') return 'Global MCP/plugins active';
  return 'Sanitized';
}

export const QuarantineView: React.FC<{
  items: QuarantineItemRecord[];
  llmConfig: LlmConfig | null;
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ items, llmConfig, onRefreshAll, onNotify }) => {
  const [selectedId, setSelectedId] = useState<string | null>(() => items[0]?.id ?? null);
  const [detail, setDetail] = useState<QuarantineDetail | null>(null);
  const [activeFile, setActiveFile] = useState('SKILL.md');
  const [fileContent, setFileContent] = useState('');

  const [sourceInput, setSourceInput] = useState('');
  const [ingesting, setIngesting] = useState(false);
  const [candidates, setCandidates] = useState<DiscoveredSkillCandidate[] | null>(null);

  const [showMdPaste, setShowMdPaste] = useState(false);
  const [mdFilename, setMdFilename] = useState('SKILL.md');
  const [mdRaw, setMdRaw] = useState('');
  const [isDragOver, setIsDragOver] = useState(false);

  const [scanMode, setScanMode] = useState<string>(llmConfig?.mode ?? 'off');
  const [scanHarness, setScanHarness] = useState<string>(llmConfig?.cli_harness ?? 'cc');
  const [scanProvider, setScanProvider] = useState<string>(
    llmConfig?.api_provider ?? 'openai_compatible',
  );
  const [scanModel, setScanModel] = useState<string>(llmConfig?.model ?? '');
  const [scanEffort, setScanEffort] = useState<string>(llmConfig?.reasoning_effort ?? 'medium');
  const [runningPipeline, setRunningPipeline] = useState(false);
  const [pipelineResult, setPipelineResult] = useState<FullSecurityScanResponse | null>(null);

  useEffect(() => {
    if (!llmConfig) return;
    setScanMode(llmConfig.mode);
    setScanHarness(llmConfig.cli_harness);
    setScanProvider(llmConfig.api_provider);
    setScanModel(llmConfig.model ?? '');
    setScanEffort(llmConfig.reasoning_effort);
  }, [llmConfig]);

  useEffect(() => {
    if (selectedId && items.some((i) => i.id === selectedId)) return;
    setSelectedId(items[0]?.id ?? null);
  }, [items, selectedId]);

  useEffect(() => {
    setPipelineResult(null);
    if (!selectedId) {
      setDetail(null);
      return;
    }
    api
      .getQuarantine(selectedId)
      .then((d) => {
        setDetail(d);
        const firstFile = d.files[0] ?? 'SKILL.md';
        setActiveFile(firstFile);
        return api.getQuarantineFile(selectedId, firstFile).then((f) => setFileContent(f.content));
      })
      .catch((err) => onNotify(err instanceof Error ? err.message : 'Failed to load detail'));
  }, [selectedId, onNotify]);

  const handleGitIngest = async (e: React.FormEvent, chosenPath?: string) => {
    e.preventDefault();
    if (!sourceInput.trim()) return;
    setIngesting(true);
    setCandidates(null);
    try {
      const outcome = await api.quarantineGit({
        url: sourceInput.trim(),
        skill_path: chosenPath,
      });
      if (outcome.kind === 'needs_selection') {
        setCandidates(outcome.candidates);
      } else {
        setSourceInput('');
        const firstId = outcome.items[0]?.item.id;
        if (firstId) setSelectedId(firstId);
        await onRefreshAll();
        onNotify(`Staged ${outcome.items.length} item(s) in Quarantine sandbox (30-day TTL)`);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Git quarantine ingest failed');
    } finally {
      setIngesting(false);
    }
  };

  const stageMarkdownText = async (filename: string, content: string) => {
    setIngesting(true);
    try {
      const staged = await api.quarantineMarkdown({ filename, content });
      setSelectedId(staged.item.id);
      setMdRaw('');
      setShowMdPaste(false);
      await onRefreshAll();
      onNotify(`Staged '${staged.item.proposed_slug}' from ${filename} (30-day TTL)`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Markdown quarantine ingest failed');
    } finally {
      setIngesting(false);
    }
  };

  const handleMdFile = async (file: File) => {
    const content = await file.text();
    await stageMarkdownText(file.name || 'SKILL.md', content);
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

  const handleDeleteNow = async () => {
    if (!detail) return;
    try {
      await api.deleteQuarantine(detail.item.id);
      setPipelineResult(null);
      await onRefreshAll();
      onNotify('Deleted Quarantine sandbox entry immediately');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Delete failed');
    }
  };

  const handleRunQuarantinePipeline = async () => {
    if (!detail) return;
    setRunningPipeline(true);
    try {
      const health = await api.health();
      const homeRoot = health.home.replace(/\\/g, '/').replace(/\/+$/, '');
      const stagedPath = `${homeRoot}/quarantine/${detail.item.id}/staged`;
      const res = await api.runSecurityScan({
        path: stagedPath,
        target_kind: 'quarantine',
        target_ref: detail.item.proposed_slug,
        quarantine_id: detail.item.id,
        llm_mode: scanMode,
        llm_cli_harness: scanHarness,
        llm_api_provider: scanProvider,
        llm_model: scanModel.trim() || null,
        llm_effort: scanEffort,
      });
      setPipelineResult(res);
      await onRefreshAll();
      if (res.llm_error) {
        onNotify(`Stage 1 finished (${res.run.verdict}); Stage 2 LLM warning: ${res.llm_error}`);
      } else {
        onNotify(`Quarantine pipeline verdict: ${res.run.verdict} (${res.findings.length} hits)`);
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Quarantine scan failed');
    } finally {
      setRunningPipeline(false);
    }
  };

  return (
    <section
      id="section-quarantine"
      tabIndex={-1}
      aria-labelledby="quarantine-heading"
      className="flex flex-col gap-4 max-w-[1720px] pt-6 border-t border-[var(--border-hairline)] scroll-mt-16"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center gap-2.5">
            <ShieldAlert size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <h2 id="quarantine-heading" className="text-[18px] font-medium tracking-tight text-[var(--text-primary)] m-0">
              Quarantine sandbox
            </h2>
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)] tabular-nums">
              {items.length} active · 30-day auto-purge
            </span>
          </div>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Isolated read-only inspection for untrusted Git repositories, standalone <code className="font-mono">.md</code> files, and local skill snapshots. Nothing leaves Quarantine to touch live harnesses.
          </p>
        </div>

        <button
          type="button"
          onClick={() => setShowMdPaste((v) => !v)}
          className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
        >
          <FileUp size={14} strokeWidth={1.5} aria-hidden="true" />
          <span>{showMdPaste ? 'Hide Markdown input' : 'Upload / Paste .md'}</span>
        </button>
      </div>

      {/* Git URL Ingest Bar + Markdown Drop Target */}
      <div
        onDragOver={(e) => {
          e.preventDefault();
          setIsDragOver(true);
        }}
        onDragLeave={() => setIsDragOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setIsDragOver(false);
          const f = e.dataTransfer.files[0];
          if (f) void handleMdFile(f);
        }}
        className={`flex flex-col gap-2 p-3 rounded-[8px] border transition-colors ${
          isDragOver
            ? 'border-[var(--accent-primary)] bg-[var(--bg-raised)]'
            : 'border-[var(--border-hairline)] bg-[var(--bg-surface)]'
        }`}
      >
        <form onSubmit={(e) => handleGitIngest(e)} className="flex flex-wrap items-center gap-2">
          <label htmlFor="ingest-source" className="visually-hidden">
            Git repository URL or GitHub owner/repo
          </label>
          <input
            id="ingest-source"
            type="text"
            value={sourceInput}
            onChange={(e) => setSourceInput(e.target.value)}
            placeholder="https://github.com/owner/repo or owner/repo@ref (or drop a .md file anywhere here)"
            className="flex-1 min-w-[280px] h-9 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[13px] text-[var(--text-primary)]"
          />
          <label className="inline-flex items-center gap-1.5 h-9 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] cursor-pointer hover:bg-[var(--bg-raised)]">
            <FileUp size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>Pick .md</span>
            <input
              type="file"
              accept=".md,.markdown,text/markdown"
              className="hidden"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) void handleMdFile(f);
                e.currentTarget.value = '';
              }}
            />
          </label>
          <button
            type="submit"
            disabled={ingesting || !sourceInput.trim()}
            className="inline-flex items-center gap-1.5 h-9 px-4 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[13px] font-medium disabled:opacity-40"
          >
            <Upload size={14} strokeWidth={1.5} aria-hidden="true" />
            <span>{ingesting ? 'Cloning & scanning…' : 'Clone & scan'}</span>
          </button>
        </form>

        {showMdPaste && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (mdRaw.trim()) void stageMarkdownText(mdFilename.trim() || 'SKILL.md', mdRaw);
            }}
            className="flex flex-col gap-2 pt-2 border-t border-[var(--border-hairline)]"
          >
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={mdFilename}
                onChange={(e) => setMdFilename(e.target.value)}
                placeholder="SKILL.md"
                className="h-8 w-56 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[12px]"
              />
              <button
                type="submit"
                disabled={ingesting || !mdRaw.trim()}
                className="h-8 px-3 rounded-[5px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-40"
              >
                Scan pasted Markdown
              </button>
            </div>
            <textarea
              rows={5}
              value={mdRaw}
              onChange={(e) => setMdRaw(e.target.value)}
              placeholder="Paste raw SKILL.md markdown content here (max 5 MiB)…"
              className="w-full p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[12px]"
            />
          </form>
        )}
      </div>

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
                onClick={(e) => handleGitIngest(e as unknown as React.FormEvent, c.rel_skill_dir || '.')}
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
          Quarantine sandbox is empty. Clone a Git URL, upload/paste a <code className="font-mono">.md</code> file above, or click a skill row in Inventory and pick <span className="font-mono text-[var(--text-primary)]">Inspect copy in Quarantine</span>.
        </div>
      ) : (
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
          <div className="lg:col-span-3 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden">
            <div className="px-3 py-2.5 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex items-center justify-between">
              <h3 className="text-[13px] font-medium text-[var(--text-primary)] m-0">
                Sandbox items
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
                        <span className="font-mono text-[13px] text-[var(--text-primary)] truncate">
                          {item.proposed_slug}
                        </span>
                        <StatusPill label={item.risk_grade} tone={riskTone(item.risk_grade)} />
                      </div>
                      <div className="flex items-center justify-between gap-2 text-[11px] font-mono text-[var(--text-muted)]">
                        <span className="truncate">{item.source_locator}</span>
                        <span className="inline-flex items-center gap-1 shrink-0">
                          <Clock size={10} strokeWidth={1.5} aria-hidden="true" />
                          <span>{formatTtlRemaining(item.expires_at)}</span>
                        </span>
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>

          <div className="lg:col-span-9 flex flex-col gap-3">
            {detail && (
              <div className="flex flex-col gap-3">
                <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="font-mono text-[14px] font-medium">{detail.item.proposed_slug}</span>
                      <StatusPill label={detail.scan_report.risk_grade} tone={riskTone(detail.scan_report.risk_grade)} />
                    </div>
                    <div className="font-mono text-[11px] text-[var(--text-muted)] truncate">
                      {detail.item.source_locator} · hash {detail.item.staged_hash.slice(0, 16)}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={handleDeleteNow}
                    className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] text-[var(--status-danger)] hover:bg-[var(--bg-raised)]"
                  >
                    <Trash2 size={14} strokeWidth={1.5} aria-hidden="true" />
                    <span>Delete Now</span>
                  </button>
                </div>

                {/* On-demand Stage 1 SARIF + Stage 2 LLM Review Bar */}
                <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-wrap items-center gap-2 text-[12px]">
                  <span className="inline-flex items-center gap-1.5 font-medium text-[var(--text-primary)] mr-1">
                    <Bot size={14} className="text-[var(--text-muted)]" aria-hidden="true" />
                    <span>Pipeline Triage:</span>
                  </span>
                  <select
                    aria-label="Quarantine LLM mode"
                    value={scanMode}
                    onChange={(e) => setScanMode(e.target.value)}
                    className="h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[12px]"
                  >
                    <option value="off">Stage 1 Static Only</option>
                    <option value="cli">Stage 1 + CLI Agent</option>
                    <option value="api">Stage 1 + API</option>
                  </select>

                  {scanMode === 'cli' && (
                    <>
                      <select
                        aria-label="Quarantine CLI harness"
                        value={scanHarness}
                        onChange={(e) => setScanHarness(e.target.value)}
                        className="h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[11px]"
                      >
                        <option value="cc">cc (Claude Code)</option>
                        <option value="codex">codex (Codex CLI)</option>
                        <option value="agy">agy (Antigravity)</option>
                      </select>
                      <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                        {isolationBadgeLabel(scanHarness)}
                      </span>
                    </>
                  )}

                  {scanMode === 'api' && (
                    <select
                      aria-label="Quarantine API provider"
                      value={scanProvider}
                      onChange={(e) => setScanProvider(e.target.value)}
                      className="h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[11px]"
                    >
                      <option value="openai_compatible">openai_compatible</option>
                      <option value="openai">openai</option>
                      <option value="anthropic">anthropic</option>
                      <option value="gemini">gemini</option>
                      <option value="nv_build">nv_build</option>
                      <option value="ollama">ollama</option>
                    </select>
                  )}

                  {scanMode !== 'off' && (
                    <>
                      <input
                        type="text"
                        value={scanModel}
                        onChange={(e) => setScanModel(e.target.value)}
                        placeholder="default model…"
                        className="h-7 w-32 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[11px]"
                      />
                      <select
                        aria-label="Quarantine thinking effort"
                        value={scanEffort}
                        onChange={(e) => setScanEffort(e.target.value)}
                        className="h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[11px]"
                      >
                        <option value="low">low effort</option>
                        <option value="medium">medium effort</option>
                        <option value="high">high effort</option>
                      </select>
                    </>
                  )}

                  <button
                    type="button"
                    disabled={runningPipeline}
                    onClick={handleRunQuarantinePipeline}
                    className="ml-auto inline-flex items-center gap-1.5 h-7 px-3 rounded-[5px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-50"
                  >
                    <Play size={12} aria-hidden="true" />
                    <span>{runningPipeline ? 'Running pipeline…' : 'Run Multi-Engine Scan'}</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 xl:grid-cols-12 gap-4">
                  <div className="xl:col-span-7 flex gap-3 min-h-[380px]">
                    <div className="w-[176px] shrink-0 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] p-1.5 flex flex-col gap-0.5 overflow-y-auto">
                      {detail.files.map((rel) => (
                        <button
                          key={rel}
                          type="button"
                          onClick={() => handleSelectFile(rel)}
                          className={`px-2 py-1.5 rounded-[5px] text-left font-mono text-[12px] truncate ${
                            rel === activeFile
                              ? 'bg-[var(--bg-raised)] text-[var(--text-primary)]'
                              : 'text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]'
                          }`}
                        >
                          {rel}
                        </button>
                      ))}
                    </div>
                    <div className="flex-1 min-w-0 border border-[var(--border-hairline)] rounded-[8px] overflow-hidden">
                      <SkillEditor relPath={activeFile} value={fileContent} readOnly />
                    </div>
                  </div>

                  <div className="xl:col-span-5 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] p-4 flex flex-col gap-3">
                    {pipelineResult && (
                      <div className="p-3 rounded-[6px] border border-[var(--border-strong)] bg-[var(--bg-subtle)] flex flex-col gap-2 text-[12px]">
                        <div className="flex items-center justify-between gap-2">
                          <span className="font-mono font-medium">
                            Verdict: {pipelineResult.run.verdict} ({pipelineResult.run.risk_score}/100)
                          </span>
                          <span className="font-mono text-[10px] text-[var(--text-muted)]">
                            {pipelineResult.target_shape}
                          </span>
                        </div>
                        <div className="flex flex-wrap gap-1">
                          {pipelineResult.engine_statuses.map((es) => (
                            <span
                              key={es.engine}
                              className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)]"
                              title={es.note ?? undefined}
                            >
                              {es.engine}: {es.status}
                            </span>
                          ))}
                        </div>
                        {pipelineResult.llm_report && (
                          <div className="pt-1.5 border-t border-[var(--border-hairline)] flex flex-col gap-1">
                            <div className="font-medium">
                              Stage 2 LLM ({pipelineResult.llm_report.provider_or_harness}) · {pipelineResult.llm_report.isolation_badge}
                            </div>
                            <p className="m-0 text-[var(--text-secondary)]">{pipelineResult.llm_report.summary}</p>
                            {pipelineResult.llm_report.confirmed_risks.length > 0 && (
                              <div className="text-[var(--status-danger)]">
                                Confirmed: {pipelineResult.llm_report.confirmed_risks.join('; ')}
                              </div>
                            )}
                            {pipelineResult.llm_report.likely_false_positives.length > 0 && (
                              <div className="text-[var(--text-muted)]">
                                False positives: {pipelineResult.llm_report.likely_false_positives.join('; ')}
                              </div>
                            )}
                            {pipelineResult.llm_report.missed_risks.length > 0 && (
                              <div className="text-[var(--status-warn)]">
                                Additional risks: {pipelineResult.llm_report.missed_risks.join('; ')}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    )}

                    <h3 className="text-[14px] font-medium m-0">
                      {pipelineResult
                        ? `Stage 1 Deduplicated Findings (${pipelineResult.findings.length})`
                        : `Stage 1 Findings (${detail.scan_report.findings.length})`}
                    </h3>
                    {(pipelineResult ? pipelineResult.findings.length === 0 : detail.scan_report.findings.length === 0) ? (
                      <div className="text-[13px] text-[var(--status-synced)]">
                        No static findings triggered on staged files.
                      </div>
                    ) : pipelineResult ? (
                      pipelineResult.findings.map((f) => (
                        <div
                          key={f.id}
                          className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="font-mono text-[12px] text-[var(--text-primary)]">
                              [{f.engine_display}] {f.rule_id}
                            </span>
                            <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                          </div>
                          <div className="font-mono text-[11px] text-[var(--text-muted)]">
                            {f.file_path}:{f.start_line} · {f.category}
                          </div>
                          <p className="text-[12px] text-[var(--text-secondary)] m-0">{f.message}</p>
                        </div>
                      ))
                    ) : (
                      detail.scan_report.findings.map((f, i) => (
                        <div
                          key={i}
                          className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="font-mono text-[12px] text-[var(--text-primary)]">{f.rule_id}</span>
                            <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                          </div>
                          <div className="font-mono text-[11px] text-[var(--text-muted)]">
                            {f.rel_path}:{f.line}
                          </div>
                          <p className="text-[12px] text-[var(--text-secondary)] m-0">{f.message}</p>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  );
};
