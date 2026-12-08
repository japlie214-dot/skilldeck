import React, { useState } from 'react';
import { api } from '../api/client';
import type { CliExecutionResult, QuarantineCompatibleResponse } from '../api/types';
import { describeScannedSource, marketplaceAddSupport, mcpAddSupport } from '../api/marketplaceUpdates';

const AGENTS: Array<{ id: string; label: string }> = [
  { id: 'claude-code', label: 'Claude Code' },
  { id: 'codex', label: 'Codex' },
  { id: 'antigravity-cli', label: 'Antigravity' },
];

interface Props {
  compat: QuarantineCompatibleResponse;
  /** False while the verdict blocks installing (REJECT, or CAUTION not yet confirmed). */
  allowed: boolean;
  confirmCaution: boolean;
  /** The plugin install controls, shown under "Plugin" or "Marketplace". */
  pluginInstall: React.ReactNode;
  onResults: (results: CliExecutionResult[]) => void;
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}

function AgentPicker({
  support,
  withCli,
  picked,
  onToggle,
}: {
  support: (id: string) => { ok: boolean; reason?: string };
  withCli: string[];
  picked: string[];
  onToggle: (id: string) => void;
}) {
  return (
    <div className="flex flex-wrap gap-x-4 gap-y-1">
      {AGENTS.map((a) => {
        const s = support(a.id);
        const hasCli = withCli.includes(a.id);
        const why = !s.ok ? s.reason : !hasCli ? `${a.label}'s command-line tool isn't on PATH.` : undefined;
        return (
          <label
            key={a.id}
            title={why}
            className={`inline-flex items-center gap-1.5 text-[12px] ${why ? 'text-[var(--text-muted)] cursor-not-allowed' : 'cursor-pointer'}`}
          >
            <input type="checkbox" disabled={!!why} checked={!why && picked.includes(a.id)} onChange={() => onToggle(a.id)} />
            <span>{a.label}</span>
            {why && <span className="text-[11px]">(not available)</span>}
          </label>
        );
      })}
    </div>
  );
}

/** Says what a scanned source is and offers the matching install, each through the agent's own CLI. */
export function InstallChoices({ compat, allowed, confirmCaution, pluginInstall, onResults, onRefreshAll, onNotify }: Props) {
  const usable = (support: (id: string) => { ok: boolean }) =>
    AGENTS.map((a) => a.id).filter((id) => support(id).ok && compat.agents_with_cli.includes(id));
  const [mpAgents, setMpAgents] = useState<string[]>(() => usable(marketplaceAddSupport));
  const [mcpAgents, setMcpAgents] = useState<string[]>(() => usable(mcpAddSupport));
  const [busy, setBusy] = useState<string | null>(null);
  const toggle = (set: React.Dispatch<React.SetStateAction<string[]>>) => (id: string) =>
    set((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));

  const run = async (what: 'marketplace' | 'mcp', agents: string[]) => {
    setBusy(what);
    try {
      const payload = { harness_ids: agents, quarantine_id: compat.quarantine_id, confirm_caution: confirmCaution };
      const res = what === 'marketplace' ? await api.addMarketplace(payload) : await api.addMcpServer(payload);
      onResults(res.results);
      await onRefreshAll();
      const ok = res.results.filter((r) => r.success).length;
      onNotify(`${what === 'marketplace' ? 'Marketplace' : 'MCP server'} added for ${ok} of ${res.results.length} agents`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Install failed');
    } finally {
      setBusy(null);
    }
  };

  const kinds = describeScannedSource(compat);
  const btn =
    'h-7 px-3 rounded-[5px] bg-[var(--accent-primary)] text-white text-[12px] font-medium disabled:opacity-50 self-start';

  if (kinds.length === 0) {
    return <div className="text-[11px] text-[var(--text-muted)]">Skilldeck found no marketplace, plugin, MCP server or skill in this source.</div>;
  }

  return (
    <div className="flex flex-col gap-3">
      {kinds.map((k) => (
        <div key={k.kind} className="flex flex-col gap-1.5 p-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)]">
          <div className="flex items-baseline gap-2">
            <span className="font-medium text-[var(--text-primary)]">{k.label}</span>
            <span className="font-mono text-[11px] text-[var(--text-secondary)] truncate">{k.detail}</span>
          </div>

          {k.kind === 'marketplace' && (
            <>
              <span className="text-[11px] text-[var(--text-muted)]">
                Adding the marketplace installs nothing; its plugins show up in the agent's plugin list.
              </span>
              <AgentPicker support={marketplaceAddSupport} withCli={compat.agents_with_cli} picked={mpAgents} onToggle={toggle(setMpAgents)} />
              <button
                type="button"
                className={btn}
                disabled={!allowed || busy !== null || mpAgents.length === 0}
                onClick={() => run('marketplace', mpAgents)}
              >
                {busy === 'marketplace' ? 'Adding…' : `Add marketplace (${mpAgents.length})`}
              </button>
              <details className="text-[11px]">
                <summary className="cursor-pointer text-[var(--text-secondary)]">Or install one plugin from it</summary>
                <div className="pt-2">{pluginInstall}</div>
              </details>
            </>
          )}

          {k.kind === 'plugin' && pluginInstall}

          {k.kind === 'mcp_server' && compat.mcp && !compat.mcp.blocked && (
            <>
              {compat.mcp.required_env.length > 0 && (
                <span className="text-[11px] text-[var(--status-warn)]">
                  Needs {compat.mcp.required_env.join(', ')}. Skilldeck doesn't set values; add them in the agent's config afterwards.
                </span>
              )}
              <AgentPicker support={mcpAddSupport} withCli={compat.agents_with_cli} picked={mcpAgents} onToggle={toggle(setMcpAgents)} />
              <button
                type="button"
                className={btn}
                disabled={!allowed || busy !== null || mcpAgents.length === 0}
                onClick={() => run('mcp', mcpAgents)}
              >
                {busy === 'mcp' ? 'Adding…' : `Add MCP server (${mcpAgents.length})`}
              </button>
            </>
          )}

          {k.kind === 'skills' && (
            <span className="text-[11px] text-[var(--text-muted)]">
              No agent installs loose skills by command. To use one, copy its folder into the agent's skills folder,
              for example <span className="font-mono">~/.claude/skills/{compat.skills[0]?.split('/').slice(-2)[0] ?? '<name>'}</span>.
            </span>
          )}
        </div>
      ))}
    </div>
  );
}
