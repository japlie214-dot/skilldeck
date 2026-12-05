import React, { useEffect, useMemo, useState } from 'react';
import { Plug, RefreshCw, Search, Upload } from 'lucide-react';
import { api } from '../api/client';
import type { PluginDiscoveryResult, PluginSkillEntry } from '../api/types';
import { ColumnHeaderHelp, HoverTip } from '../components/ColumnHeaderHelp';
import { StatusPill, riskTone } from '../components/StatusPill';

type RuntimeFilter = 'all' | 'claude-desktop' | 'claude-code' | 'antigravity';

const RUNTIME_LABELS: Record<string, string> = {
  'claude-desktop': 'Claude Desktop',
  'claude-code': 'Claude Code',
  antigravity: 'Antigravity',
};

export const PluginsView: React.FC<{
  onLoadedCount: (count: number) => void;
  onStagedToQuarantine: () => void;
  onNotify: (msg: string) => void;
}> = ({ onLoadedCount, onStagedToQuarantine, onNotify }) => {
  const [data, setData] = useState<PluginDiscoveryResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState('');
  const [runtime, setRuntime] = useState<RuntimeFilter>('all');
  const [enabledOnly, setEnabledOnly] = useState(false);
  const [stagingDir, setStagingDir] = useState<string | null>(null);

  const scan = async () => {
    setLoading(true);
    try {
      const res = await api.plugins();
      setData(res);
      onLoadedCount(res.skills.length);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to scan plugin skills');
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    scan();
  }, []);

  const filtered: PluginSkillEntry[] = useMemo(() => {
    if (!data) return [];
    const q = query.trim().toLowerCase();
    return data.skills.filter((s) => {
      if (runtime !== 'all' && s.runtime !== runtime) return false;
      if (enabledOnly && !s.enabled) return false;
      if (q) {
        return (
          s.skill_slug.toLowerCase().includes(q) ||
          s.plugin_name.toLowerCase().includes(q) ||
          s.description.toLowerCase().includes(q)
        );
      }
      return true;
    });
  }, [data, query, runtime, enabledOnly]);

  const handleStage = async (entry: PluginSkillEntry) => {
    setStagingDir(entry.skill_dir);
    try {
      await api.ingestQuarantine({
        source: entry.skill_dir,
        source_type: 'local',
      });
      onNotify(`Staged '${entry.skill_slug}' from ${entry.plugin_name} into quarantine`);
      onStagedToQuarantine();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to stage plugin skill');
    } finally {
      setStagingDir(null);
    }
  };

  const runtimeChips: Array<{ id: RuntimeFilter; label: string }> = [
    { id: 'all', label: 'All runtimes' },
    { id: 'claude-desktop', label: 'Claude Desktop' },
    { id: 'claude-code', label: 'Claude Code' },
    { id: 'antigravity', label: 'Antigravity' },
  ];

  return (
    <div className="flex flex-col gap-4 max-w-[1600px] animate-panel-enter">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center gap-2.5">
            <Plug size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <h1 className="text-[20px] font-medium tracking-tight text-[var(--text-primary)] m-0">
              Plugin discovery
            </h1>
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)]">
              read-only
            </span>
          </div>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Skills bundled inside Claude Desktop, Claude Code, and Antigravity plugins. Stage a copy into Quarantine to fork into your vault without modifying plugin caches.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <div className="relative">
            <Search
              size={14}
              strokeWidth={1.5}
              className="absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] pointer-events-none"
              aria-hidden="true"
            />
            <label htmlFor="plugins-search" className="visually-hidden">
              Search plugin skills
            </label>
            <input
              id="plugins-search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search plugins or skills"
              className="h-8 w-56 pl-8 pr-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
            />
          </div>
          <button
            type="button"
            disabled={loading}
            onClick={scan}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
          >
            <RefreshCw size={14} strokeWidth={1.5} className={loading ? 'animate-spin' : ''} aria-hidden="true" />
            <span>Rescan</span>
          </button>
        </div>
      </div>

      {/* Summary & Filters */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label="Runtime filters">
          {runtimeChips.map((c) => {
            const active = runtime === c.id;
            return (
              <button
                key={c.id}
                type="button"
                aria-pressed={active}
                onClick={() => setRuntime(c.id)}
                className={`h-7 px-2.5 rounded-[6px] text-[12px] border transition-colors duration-150 ${
                  active
                    ? 'bg-[var(--bg-raised)] border-[var(--border-strong)] text-[var(--text-primary)] font-medium'
                    : 'bg-transparent border-[var(--border-hairline)] text-[var(--text-muted)] hover:text-[var(--text-primary)]'
                }`}
              >
                {c.label}
              </button>
            );
          })}
          <label className="inline-flex items-center gap-1.5 ml-2 text-[12px] text-[var(--text-secondary)]">
            <input
              type="checkbox"
              checked={enabledOnly}
              onChange={(e) => setEnabledOnly(e.target.checked)}
            />
            <span>Enabled only</span>
          </label>
        </div>

        {data && (
          <div className="font-mono text-[12px] text-[var(--text-muted)] tabular-nums">
            {filtered.length} shown · {data.plugin_count} plugins · {data.enabled_skill_count} enabled ·{' '}
            {data.total_description_chars.toLocaleString()} catalog ch
          </div>
        )}
      </div>

      {/* Plugin Skills Table */}
      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-x-auto">
        <table className="w-full border-collapse text-left">
          <caption className="visually-hidden">
            Read-only catalog of skills provided by installed local plugins
          </caption>
          <thead>
            <tr className="border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)]">
              <th scope="col" className="py-2.5 px-3">
                <ColumnHeaderHelp
                  label="Runtime & Plugin"
                  description="Which local agent runtime owns this plugin (Claude Desktop, Claude Code CLI, or Antigravity) along with the plugin name and installed version."
                />
              </th>
              <th scope="col" className="py-2.5 px-3">
                <ColumnHeaderHelp
                  label="Skill"
                  description="Canonical slug, trigger description, and read-only folder path of the skill bundled inside the plugin."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 w-[100px]">
                <ColumnHeaderHelp
                  label="State"
                  description="Whether the plugin is currently active in its runtime (from Claude Desktop plugins.json or Claude Code settings.json)."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 w-[120px]">
                <ColumnHeaderHelp
                  label="Budget"
                  description="Context cost of this skill: description character count (always loaded at session start; warn > 1,024 ch) and estimated SKILL.md body tokens (loaded when invoked; warn > 5,000 tok)."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 w-[110px]">
                <ColumnHeaderHelp
                  label="Risk"
                  description="Static security preflight grade computed from scripts/, SKILL.md prose, adversarial Unicode/ANSI bytes, and allowed-tools scope (not antivirus)."
                  details={[
                    'clean / low: read-only tools or docs only',
                    'medium: scoped shell commands or raw IP/webhook URLs',
                    'high: unrestricted Bash/Write+WebFetch, eval/shell=True, or SSH/AWS key access',
                    'critical: remote script pipes (curl | sh / iex), env exfil, or Trojan Source bidi/tags',
                  ]}
                />
              </th>
              <th scope="col" className="py-2.5 px-3 w-[140px]">
                <ColumnHeaderHelp
                  label="Vault"
                  description="Comparison against your Skilldeck vault (~/.skilldeck/store/): plugin-only, in vault (identical SHA-256), or vault differs."
                />
              </th>
              <th scope="col" className="py-2.5 px-3 w-[160px] text-right">
                <ColumnHeaderHelp
                  label="Action"
                  description="Stage an independent copy into Quarantine so you can inspect files, suppress acceptable findings, and project to other harnesses without modifying the plugin."
                />
              </th>
            </tr>
          </thead>
          <tbody>
            {filtered.length === 0 ? (
              <tr>
                <td colSpan={7} className="py-10 px-4 text-center text-[13px] text-[var(--text-muted)]">
                  {loading ? 'Scanning plugin folders...' : 'No plugin skills match the current filter.'}
                </td>
              </tr>
            ) : (
              filtered.map((entry) => {
                const vaultLabel = entry.vault_matches_hash
                  ? 'in vault (identical)'
                  : entry.already_in_vault
                    ? 'vault differs'
                    : 'plugin-only';
                return (
                  <tr
                    key={`${entry.runtime}:${entry.plugin_id}:${entry.skill_dir}`}
                    className="border-b border-[var(--border-hairline)] last:border-b-0 hover:bg-[var(--bg-subtle)]"
                  >
                    <td className="px-3 py-2 align-top">
                      <div className="font-mono text-[12px] text-[var(--text-primary)]">
                        {entry.plugin_name}
                        {entry.plugin_version && (
                          <span className="text-[11px] text-[var(--text-muted)]">
                            {' '}
                            v{entry.plugin_version}
                          </span>
                        )}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        {RUNTIME_LABELS[entry.runtime] ?? entry.runtime}
                      </div>
                    </td>

                    <td className="px-3 py-2 max-w-[420px]">
                      <div className="font-mono text-[13px] font-medium text-[var(--text-primary)]">
                        {entry.skill_slug}
                      </div>
                      <p className="text-[12px] text-[var(--text-muted)] m-0 truncate">
                        {entry.description}
                      </p>
                      <div className="font-mono text-[10px] text-[var(--text-muted)] truncate mt-0.5">
                        {entry.skill_dir}
                      </div>
                    </td>

                    <td className="px-3 py-2">
                      <StatusPill
                        label={entry.enabled ? 'enabled' : 'disabled'}
                        tone={entry.enabled ? 'synced' : 'neutral'}
                      />
                    </td>

                    <td className="px-3 py-2 font-mono text-[12px] tabular-nums text-[var(--text-secondary)]">
                      <div>{entry.description_chars} ch</div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        ~{entry.body_tokens_est} tok
                      </div>
                    </td>

                    <td className="px-3 py-2">
                      {entry.findings.length > 0 ? (
                        <HoverTip
                          triggerAsWrapper
                          ariaLabel={`Inspect ${entry.findings.length} risk finding(s) for ${entry.skill_slug}`}
                          title={`${entry.risk_grade} risk · ${entry.findings.length} finding(s)`}
                          trigger={
                            <StatusPill label={entry.risk_grade} tone={riskTone(entry.risk_grade)} />
                          }
                        >
                          <div className="flex flex-col gap-2">
                            {entry.findings.slice(0, 4).map((f, idx) => (
                              <div key={idx} className="border-t border-[var(--border-hairline)] pt-1.5 first:border-t-0 first:pt-0">
                                <div className="font-mono text-[11px] text-[var(--text-primary)]">
                                  [{f.severity}] {f.rule_id}
                                </div>
                                <div className="font-mono text-[10px] text-[var(--text-muted)]">
                                  {f.rel_path}:{f.line}
                                </div>
                                <div className="text-[11px] text-[var(--text-secondary)]">
                                  {f.message}
                                </div>
                              </div>
                            ))}
                            {entry.findings.length > 4 && (
                              <div className="font-mono text-[10px] text-[var(--text-muted)]">
                                +{entry.findings.length - 4} more — click Stage copy to inspect all
                              </div>
                            )}
                          </div>
                        </HoverTip>
                      ) : (
                        <StatusPill label={entry.risk_grade} tone={riskTone(entry.risk_grade)} />
                      )}
                    </td>

                    <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                      {vaultLabel}
                    </td>

                    <td className="px-3 py-2 text-right">
                      <button
                        type="button"
                        disabled={stagingDir === entry.skill_dir}
                        onClick={() => handleStage(entry)}
                        className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-raised)] disabled:opacity-50"
                      >
                        <Upload size={12} strokeWidth={1.5} aria-hidden="true" />
                        <span>{stagingDir === entry.skill_dir ? 'Staging...' : 'Stage copy'}</span>
                      </button>
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
};
