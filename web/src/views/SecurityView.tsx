import React, { useCallback, useEffect, useMemo, useState } from 'react';
import {
  Bot,
  CheckCircle2,
  Cpu,
  Download,
  Play,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Wrench,
} from 'lucide-react';
import { api } from '../api/client';
import { normalizeWorkbenchRows, type UnifiedSkillRow } from '../api/grouping';
import type {
  ApiProviderOption,
  CliHarnessStatus,
  LlmConfig,
  LlmVerdictReport,
  ScanRunWithFindings,
  SecurityVerdict,
  ToolsOverview,
  WorkbenchSnapshot,
} from '../api/types';
import { StatusPill, riskTone } from '../components/StatusPill';

function fallbackVerdict(row: UnifiedSkillRow): SecurityVerdict {
  if (row.riskGrade === 'critical' || row.riskGrade === 'high') return 'REJECT';
  if (row.riskGrade === 'medium') return 'CAUTION';
  return 'APPROVE';
}

function verdictPillClass(verdict: string): string {
  if (verdict === 'REJECT') {
    return 'border-[var(--status-danger)] text-[var(--status-danger)]';
  }
  if (verdict === 'CAUTION') {
    return 'border-[var(--status-warn)] text-[var(--status-warn)]';
  }
  return 'border-[var(--status-synced)] text-[var(--status-synced)]';
}

function parseEnginesUsed(rawJson: string): string[] {
  try {
    const arr = JSON.parse(rawJson);
    return Array.isArray(arr) ? arr.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

function parseLlmDetails(rawJson: string): LlmVerdictReport | null {
  try {
    const val = JSON.parse(rawJson);
    if (val && typeof val === 'object' && typeof val.verdict === 'string') {
      return val as LlmVerdictReport;
    }
    return null;
  } catch {
    return null;
  }
}

export const SecurityView: React.FC<{
  workbench: WorkbenchSnapshot | null;
  onInspectRow: (row: UnifiedSkillRow) => void;
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ workbench, onInspectRow, onRefreshAll, onNotify }) => {
  const [verdictFilter, setVerdictFilter] = useState<'all' | SecurityVerdict>('all');
  const [showScannersDrawer, setShowScannersDrawer] = useState(false);
  const [showLlmPanel, setShowLlmPanel] = useState(false);

  const [toolsOverview, setToolsOverview] = useState<ToolsOverview | null>(null);
  const [scanRuns, setScanRuns] = useState<ScanRunWithFindings[]>([]);
  const [cliHarnesses, setCliHarnesses] = useState<CliHarnessStatus[]>([]);
  const [apiProviders, setApiProviders] = useState<ApiProviderOption[]>([]);
  const [llmDraft, setLlmDraft] = useState<LlmConfig>({
    mode: workbench?.llm_config?.mode ?? 'off',
    cli_harness: workbench?.llm_config?.cli_harness ?? 'cc',
    api_provider: workbench?.llm_config?.api_provider ?? 'openai_compatible',
    model: workbench?.llm_config?.model ?? null,
    reasoning_effort: workbench?.llm_config?.reasoning_effort ?? 'medium',
  });

  const [checkingTools, setCheckingTools] = useState(false);
  const [updatingToolId, setUpdatingToolId] = useState<string | null>(null);
  const [savingLlm, setSavingLlm] = useState(false);
  const [scanningKey, setScanningKey] = useState<string | null>(null);
  const [selectedRun, setSelectedRun] = useState<ScanRunWithFindings | null>(null);

  const loadOverview = useCallback(async () => {
    try {
      const ov = await api.getSecurityOverview();
      setToolsOverview(ov.tools);
      setScanRuns(ov.scan_runs);
      setCliHarnesses(ov.cli_harnesses);
      setApiProviders(ov.api_providers);
      setLlmDraft(ov.llm);
    } catch {
      // Keep UI functional offline or during initial boot
    }
  }, []);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  const rows = useMemo(() => normalizeWorkbenchRows(workbench), [workbench]);

  const latestRunByRef = useMemo(() => {
    const map = new Map<string, ScanRunWithFindings>();
    for (const run of scanRuns) {
      if (!map.has(run.target_ref)) {
        map.set(run.target_ref, run);
      }
    }
    return map;
  }, [scanRuns]);

  const enriched = useMemo(
    () =>
      rows.map((row) => {
        const persisted = latestRunByRef.get(row.slug) ?? (row.primaryPath ? latestRunByRef.get(row.primaryPath) : undefined);
        const verdict: SecurityVerdict = persisted?.verdict ?? fallbackVerdict(row);
        const engines = persisted ? parseEnginesUsed(persisted.engines_used_json) : ['Built-in'];
        const findingsCount = persisted ? persisted.findings.length : row.findings.length;
        const llmDetails = persisted ? parseLlmDetails(persisted.llm_details_json) : null;
        return { row, persisted, verdict, engines, findingsCount, llmDetails };
      }),
    [rows, latestRunByRef],
  );

  const counts = useMemo(() => {
    let reject = 0;
    let caution = 0;
    let approve = 0;
    for (const item of enriched) {
      if (item.verdict === 'REJECT') reject += 1;
      else if (item.verdict === 'CAUTION') caution += 1;
      else approve += 1;
    }
    return { all: enriched.length, reject, caution, approve };
  }, [enriched]);

  const filtered = useMemo(() => {
    if (verdictFilter === 'all') return enriched;
    return enriched.filter((e) => e.verdict === verdictFilter);
  }, [enriched, verdictFilter]);

  const scannersSummary = useMemo(() => {
    const list = toolsOverview?.tools ?? [];
    if (list.length === 0) return { label: 'Scanners', tone: 'neutral' as const };
    if (list.some((t) => t.status === 'blocked_policy')) {
      return { label: 'Scanners · Policy note', tone: 'warn' as const };
    }
    if (list.some((t) => t.status === 'update_available')) {
      return { label: 'Scanners · Updates available', tone: 'warn' as const };
    }
    if (list.every((t) => t.status === 'missing')) {
      return { label: 'Scanners · Built-in only', tone: 'neutral' as const };
    }
    return { label: 'Scanners · Up to date', tone: 'ok' as const };
  }, [toolsOverview]);

  const activeHarness = useMemo(
    () => cliHarnesses.find((h) => h.id === llmDraft.cli_harness) ?? null,
    [cliHarnesses, llmDraft.cli_harness],
  );

  const activeProvider = useMemo(
    () => apiProviders.find((p) => p.id === llmDraft.api_provider) ?? null,
    [apiProviders, llmDraft.api_provider],
  );

  const recommendedModels = useMemo(() => {
    if (llmDraft.mode === 'cli') return activeHarness?.recommended_models ?? [];
    if (llmDraft.mode === 'api') return activeProvider?.recommended_models ?? [];
    return [];
  }, [llmDraft.mode, activeHarness, activeProvider]);

  const handleCheckTools = async () => {
    setCheckingTools(true);
    try {
      const ov = await api.checkTools();
      setToolsOverview(ov);
      onNotify('Checked upstream scanner releases cleanly');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Scanner version check failed');
    } finally {
      setCheckingTools(false);
    }
  };

  const handleUpdateTool = async (toolId: string) => {
    setUpdatingToolId(toolId);
    try {
      const ov = await api.updateTools(toolId);
      setToolsOverview(ov);
      await onRefreshAll();
      onNotify(`Installed / updated ${toolId === 'all' ? 'all scanners' : toolId}`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : `Failed to update ${toolId}`);
    } finally {
      setUpdatingToolId(null);
    }
  };

  const handleSaveLlm = async (e: React.FormEvent) => {
    e.preventDefault();
    setSavingLlm(true);
    try {
      const res = await api.updateLlmSettings(llmDraft);
      setLlmDraft(res.config);
      setCliHarnesses(res.cli_harnesses);
      setApiProviders(res.api_providers);
      await onRefreshAll();
      onNotify('Saved Stage 2 LLM review settings');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to save LLM settings');
    } finally {
      setSavingLlm(false);
    }
  };

  const handleRunScan = async (e: React.MouseEvent, row: UnifiedSkillRow) => {
    e.stopPropagation();
    const targetPath = row.pluginBundles[0]?.root_path ?? row.primaryPath;
    if (!targetPath) {
      onNotify(`No scannable folder path found for ${row.slug}`);
      return;
    }
    setScanningKey(row.itemKey);
    try {
      const res = await api.runSecurityScan({
        path: targetPath,
        target_kind: row.pluginBundles.length > 0 ? 'plugin' : 'local',
        target_ref: row.slug,
      });
      await loadOverview();
      await onRefreshAll();
      const persistedRun: ScanRunWithFindings = {
        ...res.run,
        findings: res.findings.map((f) => ({
          id: f.id,
          scan_run_id: res.run.id,
          engine: f.engine_display,
          rule_id: f.rule_id,
          category: f.category,
          severity: f.severity,
          file_path: f.file_path,
          start_line: f.start_line,
          message: f.message,
          fingerprint: f.fingerprint,
        })),
      };
      setSelectedRun(persistedRun);
      onNotify(`Scan complete for ${row.slug}: ${res.run.verdict} (${res.findings.length} hits)`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : `Scan failed for ${row.slug}`);
    } finally {
      setScanningKey(null);
    }
  };

  return (
    <section
      id="section-security"
      tabIndex={-1}
      aria-labelledby="security-heading"
      className="flex flex-col gap-4 max-w-[1720px] pt-6 border-t border-[var(--border-hairline)] scroll-mt-16"
    >
      {/* Header Row */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <div className="flex flex-wrap items-center gap-2.5">
            <ShieldCheck size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <h2 id="security-heading" className="text-[18px] font-medium tracking-tight text-[var(--text-primary)] m-0">
              Security audit
            </h2>
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
              flag-only · never mutates live harnesses
            </span>

            {/* Compact Scanners Pill */}
            <button
              type="button"
              onClick={() => setShowScannersDrawer((v) => !v)}
              aria-expanded={showScannersDrawer}
              className={`inline-flex items-center gap-1.5 font-mono text-[11px] h-6 px-2 rounded-[4px] border transition-colors ${
                scannersSummary.tone === 'ok'
                  ? 'border-[var(--status-synced)] text-[var(--status-synced)] bg-[var(--bg-surface)]'
                  : scannersSummary.tone === 'warn'
                    ? 'border-[var(--status-warn)] text-[var(--status-warn)] bg-[var(--bg-surface)]'
                    : 'border-[var(--border-hairline)] text-[var(--text-secondary)] bg-[var(--bg-surface)]'
              }`}
            >
              <Wrench size={11} strokeWidth={1.5} aria-hidden="true" />
              <span>{scannersSummary.label}</span>
            </button>

            {/* Stage 2 LLM Mode Pill */}
            <button
              type="button"
              onClick={() => setShowLlmPanel((v) => !v)}
              aria-expanded={showLlmPanel}
              className="inline-flex items-center gap-1.5 font-mono text-[11px] h-6 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            >
              <Bot size={11} strokeWidth={1.5} aria-hidden="true" />
              <span>
                Stage 2 LLM: {llmDraft.mode === 'off' ? 'Off' : llmDraft.mode === 'cli' ? `CLI (${llmDraft.cli_harness})` : `API (${llmDraft.api_provider})`}
              </span>
            </button>
          </div>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Smart-routed Stage 1 SARIF pipeline (Built-in + SkillSpector + Trivy + Opengrep) with optional Stage 2 LLM triage. Flagged files remain untouched.
          </p>
        </div>

        <div className="flex items-center gap-1.5" role="group" aria-label="Security verdict filters">
          {(
            [
              ['all', `All (${counts.all})`],
              ['REJECT', `High / Reject (${counts.reject})`],
              ['CAUTION', `Caution (${counts.caution})`],
              ['APPROVE', `Clean (${counts.approve})`],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setVerdictFilter(id)}
              className={`h-7 px-2.5 rounded-[6px] text-[12px] border tabular-nums ${
                verdictFilter === id
                  ? 'bg-[var(--bg-raised)] border-[var(--border-strong)] text-[var(--text-primary)] font-medium'
                  : 'bg-transparent border-[var(--border-hairline)] text-[var(--text-muted)] hover:text-[var(--text-primary)]'
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {/* Collapsible Scanners 7-day Dependency Drawer */}
      {showScannersDrawer && (
        <div className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="text-[13px] font-medium text-[var(--text-primary)]">
                Isolated Security Engines (7-day background cadence)
              </div>
              <div className="font-mono text-[11px] text-[var(--text-muted)]">
                Root: {toolsOverview?.tools_dir ?? '~/.skilldeck/tools'} · Docker fallback: {toolsOverview?.docker_available ? 'available' : 'not detected'}
              </div>
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={checkingTools}
                onClick={handleCheckTools}
                className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50"
              >
                <RefreshCw size={12} className={checkingTools ? 'animate-spin' : ''} aria-hidden="true" />
                <span>{checkingTools ? 'Checking…' : 'Check Now'}</span>
              </button>
              <button
                type="button"
                disabled={updatingToolId !== null}
                onClick={() => handleUpdateTool('all')}
                className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-50"
              >
                <Download size={12} aria-hidden="true" />
                <span>{updatingToolId === 'all' ? 'Installing all…' : 'Update All'}</span>
              </button>
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-4 gap-2.5">
            {(toolsOverview?.tools ?? []).map((tool) => (
              <div
                key={tool.tool_id}
                className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col justify-between gap-2"
              >
                <div className="flex flex-col gap-1">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[13px] font-medium text-[var(--text-primary)]">
                      {tool.display_name}
                    </span>
                    <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--text-secondary)]">
                      {tool.status}
                    </span>
                  </div>
                  <p className="text-[11px] text-[var(--text-muted)] m-0">{tool.role}</p>
                  <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                    Installed: {tool.installed_version ?? 'none'} · Latest: {tool.latest_version ?? '—'}
                  </div>
                  {tool.tool_id === 'opengrep' && (
                    <div className="font-mono text-[10px] text-[var(--text-muted)]">
                      Rules + hooks_rules.yaml: {tool.rules_present ? 'ready' : 'missing'}
                    </div>
                  )}
                  {tool.policy_note && (
                    <div className="text-[11px] text-[var(--status-warn)]">{tool.policy_note}</div>
                  )}
                </div>

                <button
                  type="button"
                  disabled={updatingToolId !== null}
                  onClick={() => handleUpdateTool(tool.tool_id)}
                  className="h-7 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50"
                >
                  {updatingToolId === tool.tool_id
                    ? 'Installing…'
                    : tool.installed_version
                      ? 'Update'
                      : 'Install'}
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Collapsible Stage 2 LLM Review Settings */}
      {showLlmPanel && (
        <form
          onSubmit={handleSaveLlm}
          className="p-4 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-3"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Cpu size={15} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span className="text-[13px] font-medium text-[var(--text-primary)]">
                Stage 2 LLM Semantic Review Settings
              </span>
            </div>
            <button
              type="submit"
              disabled={savingLlm}
              className="h-7 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium disabled:opacity-50"
            >
              {savingLlm ? 'Saving…' : 'Save Settings'}
            </button>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-3 text-[12px]">
            <label className="flex flex-col gap-1">
              <span className="text-[var(--text-muted)] font-mono text-[11px]">LLM Analysis Mode</span>
              <select
                value={llmDraft.mode}
                onChange={(e) => setLlmDraft((d) => ({ ...d, mode: e.target.value, model: null }))}
                className="h-8 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)]"
              >
                <option value="off">Off (Static Only)</option>
                <option value="cli">CLI Agent</option>
                <option value="api">API</option>
              </select>
            </label>

            {llmDraft.mode === 'cli' && (
              <label className="flex flex-col gap-1">
                <span className="text-[var(--text-muted)] font-mono text-[11px]">CLI Harness</span>
                <select
                  value={llmDraft.cli_harness}
                  onChange={(e) =>
                    setLlmDraft((d) => ({ ...d, cli_harness: e.target.value, model: null }))
                  }
                  className="h-8 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)]"
                >
                  {(cliHarnesses.length > 0
                    ? cliHarnesses
                    : [
                        { id: 'cc', label: 'Claude Code (cc)', installed: true },
                        { id: 'codex', label: 'Codex CLI (codex)', installed: true },
                        { id: 'agy', label: 'Antigravity CLI (agy)', installed: true },
                      ]
                  ).map((h) => (
                    <option key={h.id} value={h.id}>
                      {h.label} {h.installed ? '✓' : '(missing)'}
                    </option>
                  ))}
                </select>
              </label>
            )}

            {llmDraft.mode === 'api' && (
              <label className="flex flex-col gap-1">
                <span className="text-[var(--text-muted)] font-mono text-[11px]">API Provider</span>
                <select
                  value={llmDraft.api_provider}
                  onChange={(e) =>
                    setLlmDraft((d) => ({ ...d, api_provider: e.target.value, model: null }))
                  }
                  className="h-8 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)]"
                >
                  {(apiProviders.length > 0
                    ? apiProviders
                    : [
                        { id: 'openai_compatible', label: 'OpenAI-Compatible', key_present: true },
                        { id: 'openai', label: 'OpenAI', key_present: false },
                        { id: 'anthropic', label: 'Anthropic', key_present: false },
                        { id: 'gemini', label: 'Gemini', key_present: false },
                        { id: 'nv_build', label: 'NVIDIA NIM', key_present: false },
                        { id: 'ollama', label: 'Ollama', key_present: true },
                      ]
                  ).map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.label} {p.key_present ? '✓' : '(env key missing)'}
                    </option>
                  ))}
                </select>
              </label>
            )}

            {llmDraft.mode !== 'off' && (
              <>
                <label className="flex flex-col gap-1">
                  <span className="text-[var(--text-muted)] font-mono text-[11px]">
                    Model (preset or custom ID)
                  </span>
                  <div className="flex gap-1">
                    <select
                      aria-label="Preset model"
                      value={recommendedModels.includes(llmDraft.model ?? '') ? llmDraft.model ?? '' : ''}
                      onChange={(e) =>
                        setLlmDraft((d) => ({ ...d, model: e.target.value || null }))
                      }
                      className="h-8 w-1/2 px-1.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)] font-mono text-[11px]"
                    >
                      <option value="">Provider default</option>
                      {recommendedModels.map((m) => (
                        <option key={m} value={m}>
                          {m}
                        </option>
                      ))}
                    </select>
                    <input
                      type="text"
                      value={llmDraft.model ?? ''}
                      onChange={(e) =>
                        setLlmDraft((d) => ({ ...d, model: e.target.value || null }))
                      }
                      placeholder="custom model…"
                      className="h-8 w-1/2 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)] font-mono text-[11px]"
                    />
                  </div>
                </label>

                <label className="flex flex-col gap-1">
                  <span className="text-[var(--text-muted)] font-mono text-[11px]">
                    Thinking / Reasoning Effort
                  </span>
                  <select
                    value={llmDraft.reasoning_effort}
                    onChange={(e) =>
                      setLlmDraft((d) => ({ ...d, reasoning_effort: e.target.value }))
                    }
                    className="h-8 px-2 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[var(--text-primary)]"
                  >
                    <option value="low">low</option>
                    <option value="medium">medium (default)</option>
                    <option value="high">high</option>
                  </select>
                </label>
              </>
            )}
          </div>

          {llmDraft.mode === 'cli' && activeHarness && (
            <div className="flex flex-wrap items-center gap-2 pt-1 text-[11px]">
              <span
                className={`font-mono px-2 py-0.5 rounded-[4px] border ${
                  activeHarness.isolation_level === 'full'
                    ? 'border-[var(--status-synced)] text-[var(--status-synced)]'
                    : 'border-[var(--status-warn)] text-[var(--status-warn)]'
                }`}
              >
                Isolation Badge: {activeHarness.isolation_badge}
              </span>
              <span className="text-[var(--text-muted)]">{activeHarness.isolation_note}</span>
            </div>
          )}

          {llmDraft.mode === 'api' && activeProvider && !activeProvider.key_present && (
            <div className="text-[11px] text-[var(--status-warn)]">
              Set <code className="font-mono">{activeProvider.env_hint}</code> in your environment before launching the Skilldeck daemon. API secrets are never saved in SQLite.
            </div>
          )}
        </form>
      )}

      {/* Selected Scan Run Multi-Engine Findings + LLM Verdict Detail Drawer */}
      {selectedRun && (
        <div className="p-4 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-surface)] flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ShieldAlert size={16} className="text-[var(--text-muted)]" aria-hidden="true" />
              <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                Latest Pipeline Run: {selectedRun.target_ref}
              </span>
              <span className={`font-mono text-[11px] px-2 py-0.5 rounded-[4px] border ${verdictPillClass(selectedRun.verdict)}`}>
                {selectedRun.verdict} · {selectedRun.risk_score}/100
              </span>
            </div>
            <button
              type="button"
              onClick={() => setSelectedRun(null)}
              className="h-7 px-2.5 rounded-[5px] border border-[var(--border-hairline)] text-[12px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              Close details
            </button>
          </div>
          <p className="text-[12px] text-[var(--text-secondary)] m-0">{selectedRun.summary}</p>

          {(() => {
            const llm = parseLlmDetails(selectedRun.llm_details_json);
            if (!llm) return null;
            return (
              <div className="p-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1.5 text-[12px]">
                <div className="flex flex-wrap items-center gap-2">
                  <CheckCircle2 size={13} className="text-[var(--text-muted)]" aria-hidden="true" />
                  <span className="font-medium">Stage 2 LLM Review ({llm.provider_or_harness})</span>
                  <span className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)]">
                    {llm.isolation_badge}
                  </span>
                </div>
                {llm.confirmed_risks.length > 0 && (
                  <div className="text-[var(--status-danger)]">Confirmed: {llm.confirmed_risks.join('; ')}</div>
                )}
                {llm.likely_false_positives.length > 0 && (
                  <div className="text-[var(--text-muted)]">Likely false positives: {llm.likely_false_positives.join('; ')}</div>
                )}
                {llm.missed_risks.length > 0 && (
                  <div className="text-[var(--status-warn)]">Additional risks: {llm.missed_risks.join('; ')}</div>
                )}
              </div>
            );
          })()}

          {selectedRun.findings.length > 0 && (
            <div className="flex flex-col gap-1.5">
              {selectedRun.findings.map((f) => (
                <div
                  key={f.id}
                  className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-wrap items-center justify-between gap-2 text-[12px]"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono text-[11px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
                        {f.engine}
                      </span>
                      <span className="font-mono font-medium text-[var(--text-primary)]">{f.rule_id}</span>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {f.file_path}:{f.start_line}
                      </span>
                    </div>
                    <p className="m-0 mt-0.5 text-[var(--text-secondary)]">{f.message}</p>
                  </div>
                  <StatusPill label={f.severity} tone={riskTone(f.severity)} />
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Main Verdict Table */}
      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-x-auto">
        <table className="w-full border-collapse text-left">
          <thead>
            <tr className="border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] text-[var(--text-secondary)]">
              <th scope="col" className="py-2 px-3 font-medium">Skill / Plugin</th>
              <th scope="col" className="py-2 px-3 font-medium">Verdict</th>
              <th scope="col" className="py-2 px-3 font-medium">Risk Grade</th>
              <th scope="col" className="py-2 px-3 font-medium">Findings</th>
              <th scope="col" className="py-2 px-3 font-medium">Coverage</th>
              <th scope="col" className="py-2 px-3 font-medium text-right">Pipeline</th>
            </tr>
          </thead>
          <tbody>
            {filtered.length === 0 ? (
              <tr>
                <td colSpan={6} className="py-8 px-4 text-center text-[13px] text-[var(--text-muted)]">
                  No skills match this security filter.
                </td>
              </tr>
            ) : (
              filtered.map(({ row, persisted, verdict, engines, findingsCount, llmDetails }) => {
                const cov = (name: string) => (engines.includes(name) ? '✓' : '○');
                const isScanning = scanningKey === row.itemKey;
                return (
                  <tr
                    key={`sec:${row.itemKey}`}
                    onClick={() => (persisted ? setSelectedRun(persisted) : onInspectRow(row))}
                    className="border-b border-[var(--border-hairline)] last:border-b-0 cursor-pointer hover:bg-[var(--bg-subtle)]"
                  >
                    <td className="px-3 py-2">
                      <div className="flex items-center gap-2">
                        <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                          {row.slug}
                        </span>
                        <span className="text-[11px] text-[var(--text-muted)]">
                          {row.creator} · {row.runtimeLabel}
                        </span>
                      </div>
                    </td>
                    <td className="px-3 py-2">
                      <span className={`font-mono text-[11px] px-2 py-0.5 rounded-[4px] border ${verdictPillClass(verdict)}`}>
                        {verdict}
                      </span>
                    </td>
                    <td className="px-3 py-2">
                      <StatusPill label={row.riskGrade} tone={riskTone(row.riskGrade)} />
                    </td>
                    <td className="px-3 py-2 font-mono text-[12px] text-[var(--text-secondary)] tabular-nums">
                      {findingsCount} hit{findingsCount === 1 ? '' : 's'}
                      {llmDetails ? ' · LLM verified' : ''}
                    </td>
                    <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-muted)] whitespace-nowrap">
                      Built-in {cov('Built-in')} · SkillSpector {cov('SkillSpector')} · Trivy {cov('Trivy')} · Opengrep {cov('Opengrep')}
                    </td>
                    <td className="px-3 py-2 text-right">
                      <button
                        type="button"
                        disabled={isScanning}
                        onClick={(e) => handleRunScan(e, row)}
                        className="inline-flex items-center gap-1 h-7 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50"
                      >
                        <Play size={11} aria-hidden="true" />
                        <span>{isScanning ? 'Scanning…' : 'Run Scan'}</span>
                      </button>
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
};
