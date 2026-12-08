import React, { useEffect, useMemo, useState } from 'react';
import { Bot, ChevronDown, ChevronRight, Clock, FileUp, Info, Play, ShieldAlert, Terminal, Trash2, Upload } from 'lucide-react';
import { api } from '../api/client';
import type {
  CliExecutionResult,
  DiscoveredSkillCandidate,
  FindingAnnotation,
  FullSecurityScanResponse,
  LlmConfig,
  QuarantineCompatibleResponse,
  QuarantineDetail,
  QuarantineItemRecord,
  NormalizedFinding,
  RiskGrade,
} from '../api/types';
import { CliOutputDrawer } from '../components/CliOutputDrawer';
import { InstallChoices } from '../components/InstallChoices';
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

const ATTACK_SURFACE_BUCKETS: { id: string; label: string }[] = [
  { id: 'config_hooks', label: 'Plugin Config, Hooks & MCP' },
  { id: 'skills', label: 'Skills' },
  { id: 'code', label: 'Executable Scripts & Source Code' },
  { id: 'deps_secrets', label: 'Dependencies & Secrets' },
];

/** Mirrors skilldeck-lint `classify_attack_surface` for findings that predate the field. */
function fallbackAttackSurface(f: NormalizedFinding): string {
  const path = f.file_path.replace(/\\/g, '/').toLowerCase();
  const name = path.split('/').pop() ?? path;
  const cat = f.category.toLowerCase();
  if (
    path.includes('.claude-plugin/') ||
    path.includes('.codex-plugin/') ||
    path.includes('hooks/') ||
    name === '.mcp.json' ||
    name === 'plugin.json' ||
    name === 'marketplace.json'
  )
    return 'config_hooks';
  if (cat === 'secret' || cat === 'secret_leak' || cat === 'vuln' || cat === 'vulnerability')
    return 'deps_secrets';
  if (/(^|\/)(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|cargo\.lock|uv\.lock|requirements\.txt|poetry\.lock)$/.test(path))
    return 'deps_secrets';
  if (name === 'skill.md' || path.includes('skills/')) return 'skills';
  return 'code';
}

function findingBucket(f: NormalizedFinding): string {
  const s = f.attack_surface;
  return s && ATTACK_SURFACE_BUCKETS.some((b) => b.id === s) ? s : fallbackAttackSurface(f);
}

function dispositionTone(d: string): 'danger' | 'warn' | 'neutral' {
  if (d === 'confirmed') return 'danger';
  if (d === 'needs_human_review') return 'warn';
  return 'neutral';
}

const FindingBucket: React.FC<{
  label: string;
  findings: NormalizedFinding[];
  annotations: Map<string, FindingAnnotation>;
}> = ({ label, findings, annotations }) => {
  const [open, setOpen] = useState(findings.length > 0 && findings.length <= 25);
  return (
    <div className="rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)]">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        disabled={findings.length === 0}
        className="w-full flex items-center justify-between gap-2 px-2.5 py-2 text-left text-[12px] font-medium text-[var(--text-primary)] disabled:text-[var(--text-muted)]"
      >
        <span className="inline-flex items-center gap-1.5">
          {open ? <ChevronDown size={12} aria-hidden="true" /> : <ChevronRight size={12} aria-hidden="true" />}
          <span>{label}</span>
        </span>
        <span className="font-mono text-[11px] text-[var(--text-muted)] tabular-nums">{findings.length}</span>
      </button>
      {open && findings.length > 0 && (
        <div className="flex flex-col gap-1.5 p-1.5 pt-0">
          {findings.map((f) => {
            const ann = annotations.get(f.fingerprint) ?? annotations.get(f.id);
            return (
              <div
                key={f.id}
                className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-mono text-[12px] text-[var(--text-primary)] truncate">
                    [{f.engine_display}] {f.rule_id}
                  </span>
                  <span className="inline-flex items-center gap-1 shrink-0">
                    {ann && (
                      <StatusPill
                        label={`Stage 2: ${ann.disposition.replace(/_/g, ' ')}`}
                        tone={dispositionTone(ann.disposition)}
                      />
                    )}
                    <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                  </span>
                </div>
                <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                  {f.file_path}:{f.start_line} · {f.category}
                </div>
                <p className="text-[12px] text-[var(--text-secondary)] m-0">{f.message}</p>
                {ann?.evidence && (
                  <p className="text-[11px] text-[var(--text-muted)] m-0 pl-2 border-l border-[var(--border-hairline)]">
                    {ann.evidence}
                  </p>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};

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
  const [compatibleOpts, setCompatibleOpts] = useState<QuarantineCompatibleResponse | null>(null);
  const [selectedHarnesses, setSelectedHarnesses] = useState<string[]>([]);
  const [installScope, setInstallScope] = useState<'user' | 'project'>('user');
  const [installMarketplace, setInstallMarketplace] = useState('');
  const [confirmCaution, setConfirmCaution] = useState(false);
  const [installingCli, setInstallingCli] = useState(false);
  const [cliResults, setCliResults] = useState<CliExecutionResult[] | null>(null);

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
    setConfirmCaution(false);
    setCliResults(null);
    setInstallMarketplace('');
    if (!selectedId) {
      setDetail(null);
      setCompatibleOpts(null);
      setSelectedHarnesses([]);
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

    api
      .getQuarantineCompatible(selectedId)
      .then((compat) => {
        setCompatibleOpts(compat);
        setInstallMarketplace(compat.default_plugin ?? '');
        setSelectedHarnesses(
          compat.compatible_harnesses
            .filter((h) => h.compatible && h.cli_installed)
            .map((h) => h.harness_id),
        );
      })
      .catch(() => setCompatibleOpts(null));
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
      const srcPath = `${homeRoot}/quarantine/${detail.item.id}/src`;
      const res = await api.runSecurityScan({
        path: srcPath,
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
      try {
        const compat = await api.getQuarantineCompatible(detail.item.id);
        setCompatibleOpts(compat);
      } catch {
        // ignore secondary compatibility refresh error
      }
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

  const inventory = detail?.repo_inventory ?? null;
  const invBadge =
    'font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-secondary)]';
  const annotationMap = useMemo(
    () =>
      new Map(
        (pipelineResult?.llm_report?.finding_annotations ?? []).map((a) => [a.fingerprint, a] as const),
      ),
    [pipelineResult],
  );
  const newRisks = pipelineResult?.llm_report?.new_risks ?? [];

  const effectiveVerdict =
    pipelineResult?.run.verdict ??
    compatibleOpts?.verdict ??
    (detail?.item.risk_grade === 'critical' || detail?.item.risk_grade === 'high'
      ? 'REJECT'
      : detail?.item.risk_grade === 'medium'
        ? 'CAUTION'
        : 'APPROVE');

  const handleToggleHarness = (harnessId: string) => {
    setSelectedHarnesses((prev) =>
      prev.includes(harnessId) ? prev.filter((id) => id !== harnessId) : [...prev, harnessId],
    );
  };

  const handleInstallNativeCli = async () => {
    if (!detail || selectedHarnesses.length === 0) return;
    setInstallingCli(true);
    setCliResults(null);
    try {
      const res = await api.installMarketplace({
        harness_ids: selectedHarnesses,
        plugin_or_source: compatibleOpts?.source_hint ?? detail.item.source_locator,
        marketplace: installMarketplace.trim() || null,
        scope: installScope,
        quarantine_id: detail.item.id,
        confirm_caution: confirmCaution,
      });
      setCliResults(res.results);
      await onRefreshAll();
      const succeeded = res.results.filter((r) => r.success).length;
      onNotify(`Native CLI install finished (${succeeded}/${res.results.length} succeeded)`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Native CLI install failed');
    } finally {
      setInstallingCli(false);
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
                    {inventory && (
                      <div className="flex flex-wrap items-center gap-1 mt-1.5">
                        <span className={invBadge}>{inventory.detected_kind.replace(/_/g, ' ')}</span>
                        <span className={invBadge}>
                          {inventory.skills_found.length} skill{inventory.skills_found.length === 1 ? '' : 's'}
                        </span>
                        {inventory.manifests_found.map((m) => (
                          <span key={m} className={invBadge}>
                            {m}
                          </span>
                        ))}
                        {inventory.marketplace_name && (
                          <span className={invBadge}>marketplace: {inventory.marketplace_name}</span>
                        )}
                      </div>
                    )}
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

                {inventory && inventory.manual_setup_hints.length > 0 && (
                  <div className="p-2.5 rounded-[8px] border border-[var(--status-warn)]/40 bg-[var(--bg-surface)] flex items-start gap-2 text-[12px] text-[var(--text-secondary)]">
                    <Info size={14} strokeWidth={1.5} className="text-[var(--status-warn)] shrink-0 mt-0.5" aria-hidden="true" />
                    <span>
                      Manual setup not automated by native CLI install:{' '}
                      {inventory.manual_setup_hints.map((h, i) => (
                        <React.Fragment key={h}>
                          {i > 0 && ', '}
                          <code className="font-mono text-[11px] text-[var(--text-primary)]">{h}</code>
                        </React.Fragment>
                      ))}
                    </span>
                  </div>
                )}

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
                            {newRisks.length > 0 && (
                              <div className="flex flex-col gap-1 pt-1.5 border-t border-[var(--border-hairline)]">
                                <div className="font-medium">Stage 2 Additional Field Risks ({newRisks.length})</div>
                                {newRisks.map((r, i) => (
                                  <div
                                    key={`${r.file_path}:${r.line}:${i}`}
                                    className="p-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-0.5"
                                  >
                                    <div className="flex items-center justify-between gap-2">
                                      <span className="text-[var(--text-primary)]">{r.title}</span>
                                      <StatusPill label={r.severity.toLowerCase()} tone={riskTone(r.severity.toLowerCase() as RiskGrade)} />
                                    </div>
                                    <div className="font-mono text-[10px] text-[var(--text-muted)] break-all">
                                      {r.file_path}
                                      {r.line ? `:${r.line}` : ''}
                                    </div>
                                    <p className="m-0 text-[11px] text-[var(--text-secondary)]">{r.evidence}</p>
                                  </div>
                                ))}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    )}

                    {/* §7.2 Safe Native CLI Install Drawer */}
                    <div className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-2.5 text-[12px]">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="inline-flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                          <Terminal size={14} className="text-[var(--text-muted)]" aria-hidden="true" />
                          <span>Install</span>
                        </span>
                        <StatusPill
                          label={effectiveVerdict}
                          tone={
                            effectiveVerdict === 'REJECT'
                              ? 'danger'
                              : effectiveVerdict === 'CAUTION'
                                ? 'warn'
                                : 'synced'
                          }
                        />
                      </div>

                      {effectiveVerdict === 'REJECT' && (
                        <div className="p-2 rounded-[6px] border border-[var(--status-danger)]/40 bg-[var(--bg-canvas)] text-[11px] text-[var(--status-danger)]">
                          The scan says REJECT, so it can't be installed. Review the findings below or delete it.
                        </div>
                      )}

                      {effectiveVerdict === 'CAUTION' && (
                        <label className="flex items-start gap-2 p-2 rounded-[6px] border border-[var(--status-warn)]/40 bg-[var(--bg-canvas)] text-[11px] text-[var(--status-warn)] cursor-pointer">
                          <input
                            type="checkbox"
                            checked={confirmCaution}
                            onChange={(e) => setConfirmCaution(e.target.checked)}
                            className="mt-0.5"
                          />
                          <span>
                            The scan says CAUTION. I reviewed the findings and want to install it anyway.
                          </span>
                        </label>
                      )}

                      {compatibleOpts ? (
                        <InstallChoices
                          key={compatibleOpts.quarantine_id}
                          compat={compatibleOpts}
                          allowed={effectiveVerdict === 'APPROVE' || (effectiveVerdict === 'CAUTION' && confirmCaution)}
                          confirmCaution={confirmCaution}
                          onResults={setCliResults}
                          onRefreshAll={onRefreshAll}
                          onNotify={onNotify}
                          pluginInstall={
                            <div className="flex flex-col gap-2.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <label className="inline-flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
                          <span>Scope:</span>
                          <select
                            aria-label="Native CLI install scope"
                            value={installScope}
                            onChange={(e) => setInstallScope(e.target.value as 'user' | 'project')}
                            className="h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[11px] font-mono text-[var(--text-primary)]"
                          >
                            <option value="user">user</option>
                            <option value="project">project</option>
                          </select>
                        </label>
                        <input
                          type="text"
                          value={installMarketplace}
                          onChange={(e) => setInstallMarketplace(e.target.value)}
                          placeholder="Optional marketplace/plugin name"
                          aria-label="Optional marketplace or plugin name"
                          className="flex-1 min-w-[180px] h-7 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[11px] font-mono text-[var(--text-primary)]"
                        />
                      </div>

                      {compatibleOpts && compatibleOpts.compatible_harnesses.length > 0 ? (
                        <div className="flex flex-col gap-1.5">
                          {compatibleOpts.compatible_harnesses.map((opt) => {
                            const enabled = opt.compatible && opt.cli_installed && effectiveVerdict !== 'REJECT';
                            const checked = selectedHarnesses.includes(opt.harness_id);
                            return (
                              <label
                                key={opt.harness_id}
                                className={`p-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] flex flex-col gap-1 ${
                                  enabled ? 'cursor-pointer hover:border-[var(--border-strong)]' : 'opacity-60 cursor-not-allowed'
                                }`}
                              >
                                <div className="flex items-center justify-between gap-2">
                                  <span className="inline-flex items-center gap-2 font-medium text-[var(--text-primary)]">
                                    <input
                                      type="checkbox"
                                      disabled={!enabled}
                                      checked={checked && opt.compatible && opt.cli_installed}
                                      onChange={() => handleToggleHarness(opt.harness_id)}
                                    />
                                    <span>{opt.label}</span>
                                  </span>
                                  <span className="font-mono text-[10px] text-[var(--text-muted)]">
                                    {opt.cli_installed ? (opt.compatible ? 'Ready' : 'Incompatible') : 'CLI missing'}
                                  </span>
                                </div>
                                <div className="font-mono text-[10px] text-[var(--text-muted)] truncate pl-5">
                                  {opt.preview_command}
                                </div>
                                <div className="text-[11px] text-[var(--text-secondary)] pl-5">
                                  {opt.reason}
                                </div>
                              </label>
                            );
                          })}
                        </div>
                      ) : (
                        <div className="text-[11px] text-[var(--text-muted)]">
                          No native CLI targets detected for this sandbox item.
                        </div>
                      )}

                      <div className="flex items-center justify-end gap-2">
                        <button
                          type="button"
                          onClick={handleInstallNativeCli}
                          disabled={
                            installingCli ||
                            selectedHarnesses.length === 0 ||
                            effectiveVerdict === 'REJECT' ||
                            (effectiveVerdict === 'CAUTION' && !confirmCaution)
                          }
                          className="h-7 px-3 rounded-[5px] bg-[var(--accent-primary)] text-white text-[12px] font-medium disabled:opacity-50 inline-flex items-center gap-1.5"
                        >
                          <Terminal size={12} aria-hidden="true" />
                          <span>{installingCli ? 'Installing…' : `Install plugin (${selectedHarnesses.length})`}</span>
                        </button>
                      </div>

                            </div>
                          }
                        />
                      ) : (
                        <div className="text-[11px] text-[var(--text-muted)]">Checking what this source contains…</div>
                      )}

                      <CliOutputDrawer
                        title="Install output"
                        results={cliResults}
                        onDismiss={() => setCliResults(null)}
                      />
                    </div>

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
                      <div className="flex flex-col gap-1.5">
                        {ATTACK_SURFACE_BUCKETS.map((b) => (
                          <FindingBucket
                            key={`${pipelineResult.run.id}-${b.id}`}
                            label={b.label}
                            findings={pipelineResult.findings.filter((f) => findingBucket(f) === b.id)}
                            annotations={annotationMap}
                          />
                        ))}
                      </div>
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
