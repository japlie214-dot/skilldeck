import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { AlertTriangle, ChevronDown, ChevronRight, RefreshCw, Server } from 'lucide-react';
import { api } from '../api/client';
import type { McpDiscoveryResult, McpServerEntry } from '../api/types';

const RUNTIME_ORDER = ['claude-desktop', 'claude-code', 'codex', 'antigravity-cli', 'gemini-cli'];

function launchLine(e: McpServerEntry): string {
  if (e.command) return [e.command, ...e.args].join(' ');
  return e.url ?? '';
}

interface ServerGroup {
  key: string;
  name: string;
  entries: McpServerEntry[];
}

const chip =
  'font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-secondary)]';

const McpRow: React.FC<{ group: ServerGroup }> = ({ group }) => {
  const [open, setOpen] = useState(false);
  const runtimes = [...new Set(group.entries.map((e) => e.runtime_label))];
  const launchVariants = new Set(group.entries.map(launchLine));
  const missing = group.entries.some((e) => e.command_found === false);
  const allDisabled = group.entries.every((e) => !e.enabled);
  return (
    <li className="border-b border-[var(--border-hairline)] last:border-b-0">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="w-full grid grid-cols-[minmax(160px,1fr)_minmax(200px,2fr)_200px] items-center gap-3 px-3 py-2.5 text-left hover:bg-[var(--bg-subtle)]"
      >
        <span className="inline-flex items-center gap-1.5 min-w-0">
          {open ? <ChevronDown size={12} aria-hidden="true" /> : <ChevronRight size={12} aria-hidden="true" />}
          <span className={`font-mono text-[13px] truncate ${allDisabled ? 'text-[var(--text-muted)]' : 'text-[var(--text-primary)]'}`}>
            {group.name}
          </span>
        </span>
        <span className="flex flex-wrap gap-1">
          {runtimes.map((r) => (
            <span key={r} className={chip}>
              {r}
            </span>
          ))}
        </span>
        <span className="flex items-center gap-1.5 justify-end">
          {launchVariants.size > 1 && (
            <span className="text-[11px] text-[var(--status-warn)]" title="Each runtime launches a different command or binary">
              differs per runtime
            </span>
          )}
          {missing && (
            <span className="inline-flex items-center gap-1 text-[11px] text-[var(--status-danger)]">
              <AlertTriangle size={11} aria-hidden="true" /> binary missing
            </span>
          )}
          {allDisabled && <span className="text-[11px] text-[var(--text-muted)]">disabled</span>}
        </span>
      </button>
      {open && (
        <div className="flex flex-col gap-1.5 px-3 pb-3 pl-8">
          {group.entries.map((e) => (
            <div
              key={`${e.runtime}:${e.scope}:${e.project_path ?? ''}:${e.source_file}`}
              className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] flex flex-col gap-1 text-[12px]"
            >
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-medium text-[var(--text-primary)]">{e.runtime_label}</span>
                <span className={chip}>{e.scope}</span>
                <span className={chip}>{e.transport}</span>
                {e.version && <span className={chip}>v{e.version}</span>}
                {!e.enabled && <span className={chip}>disabled</span>}
                {e.command_found === false && (
                  <span className="font-mono text-[10px] text-[var(--status-danger)]">command not found on disk</span>
                )}
              </div>
              {e.project_path && (
                <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">project: {e.project_path}</div>
              )}
              <code className="font-mono text-[11px] text-[var(--text-primary)] break-all">{launchLine(e)}</code>
              {(e.env_keys.length > 0 || e.header_keys.length > 0) && (
                <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                  {e.env_keys.length > 0 && <>env: {e.env_keys.join(', ')} </>}
                  {e.header_keys.length > 0 && <>headers: {e.header_keys.join(', ')}</>}
                  <span className="text-[var(--text-muted)]"> (values hidden)</span>
                </div>
              )}
              <div className="font-mono text-[10px] text-[var(--text-muted)] break-all">{e.source_file}</div>
            </div>
          ))}
        </div>
      )}
    </li>
  );
};

export const McpView: React.FC<{ onCount?: (n: number) => void }> = ({ onCount }) => {
  const [data, setData] = useState<McpDiscoveryResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [runtimeFilter, setRuntimeFilter] = useState<string>('all');

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setData(await api.mcpServers());
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to discover MCP servers');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const groups = useMemo<ServerGroup[]>(() => {
    const map = new Map<string, ServerGroup>();
    for (const e of data?.servers ?? []) {
      if (runtimeFilter !== 'all' && e.runtime !== runtimeFilter) continue;
      const key = e.name.toLowerCase();
      const g = map.get(key) ?? { key, name: e.name, entries: [] };
      g.entries.push(e);
      map.set(key, g);
    }
    return [...map.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));
  }, [data, runtimeFilter]);

  const totalNames = useMemo(
    () => new Set((data?.servers ?? []).map((e) => e.name.toLowerCase())).size,
    [data],
  );
  useEffect(() => {
    onCount?.(totalNames);
  }, [totalNames, onCount]);

  const runtimes = useMemo(() => {
    const present = new Map<string, string>();
    for (const e of data?.servers ?? []) present.set(e.runtime, e.runtime_label);
    return RUNTIME_ORDER.filter((r) => present.has(r))
      .map((r) => [r, present.get(r)!] as const)
      .concat([...present].filter(([r]) => !RUNTIME_ORDER.includes(r)));
  }, [data]);

  return (
    <section
      id="section-mcp"
      tabIndex={-1}
      aria-labelledby="mcp-heading"
      className="flex flex-col gap-3 max-w-[1720px] pt-6 border-t border-[var(--border-hairline)] scroll-mt-16"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center gap-2.5">
            <Server size={18} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            <h2 id="mcp-heading" className="text-[18px] font-medium tracking-tight text-[var(--text-primary)] m-0">
              MCP servers
            </h2>
            <span className="font-mono text-[11px] px-2 py-0.5 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-muted)] tabular-nums">
              {totalNames} servers · {data?.servers.length ?? 0} registrations
            </span>
          </div>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Standalone MCP servers registered in each runtime's own config (plugin-bundled servers are counted under their plugin). Read-only; env and header values are never shown.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <select
            aria-label="Filter MCP servers by runtime"
            value={runtimeFilter}
            onChange={(e) => setRuntimeFilter(e.target.value)}
            className="h-8 px-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px]"
          >
            <option value="all">All runtimes</option>
            {runtimes.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
          <button
            type="button"
            onClick={() => void load()}
            disabled={loading}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] hover:bg-[var(--bg-subtle)] disabled:opacity-50"
          >
            <RefreshCw size={13} strokeWidth={1.5} className={loading ? 'animate-spin' : ''} aria-hidden="true" />
            <span>Rescan</span>
          </button>
        </div>
      </div>

      {error && <div className="text-[12px] text-[var(--status-danger)]">{error}</div>}
      {data && data.warnings.length > 0 && (
        <div className="text-[11px] text-[var(--status-warn)] font-mono">{data.warnings.join(' · ')}</div>
      )}

      <div className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden">
        <div className="grid grid-cols-[minmax(160px,1fr)_minmax(200px,2fr)_200px] gap-3 px-3 py-2 border-b border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)]">
          <span className="pl-[18px]">Server</span>
          <span>Registered in</span>
          <span className="text-right">Notes</span>
        </div>
        {groups.length === 0 ? (
          <div className="p-4 text-[13px] text-[var(--text-muted)]">
            {loading ? 'Scanning runtime configs…' : 'No standalone MCP servers found.'}
          </div>
        ) : (
          <ul className="m-0 p-0 list-none">
            {groups.map((g) => (
              <McpRow key={g.key} group={g} />
            ))}
          </ul>
        )}
      </div>
    </section>
  );
};
