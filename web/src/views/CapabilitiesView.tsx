import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Search, X } from 'lucide-react';
import {
  compareByAttention,
  needsAttention,
  type AgentDef,
  type CapabilityModel,
  type CapabilityRow,
  type CapabilityStatus,
  type CellState,
} from '../api/capabilities';
import type { UnifiedSkillRow } from '../api/grouping';

type KindFilter = 'all' | 'skill' | 'mcp';

const DOT: Record<CapabilityStatus, string> = {
  ok: 'bg-[var(--status-synced)] opacity-55',
  drift: 'bg-[var(--status-modified)]',
  broken: 'bg-[var(--status-warn)]',
  risk: 'bg-[var(--status-danger)]',
};

const STATUS_LABEL: Record<CapabilityStatus, string> = {
  ok: 'Healthy',
  drift: 'Copies differ',
  broken: 'Broken or missing',
  risk: 'Risk',
};

function Cell({ state }: { state: CellState | undefined }) {
  if (state === 'yes') return <span className="text-[var(--text-primary)]">✓</span>;
  if (state === 'differs')
    return (
      <span className="text-[var(--status-modified)]" title="Set up differently from other agents">
        ✓*
      </span>
    );
  if (state === 'off')
    return <span className="text-[11px] text-[var(--text-muted)] line-through">off</span>;
  return <span className="text-[var(--border-strong)]">—</span>;
}

const Drawer: React.FC<{
  row: CapabilityRow;
  agents: AgentDef[];
  onClose: () => void;
  onOpenFiles: (skill: UnifiedSkillRow) => void;
  onVet: () => void;
}> = ({ row, agents, onClose, onOpenFiles, onVet }) => {
  const label = (id: string) => agents.find((a) => a.id === id)?.label ?? id;
  const availableIn = agents.filter((a) => row.cells[a.id]).map((a) => a.label);
  const findings = row.skill?.findings ?? [];
  const closeRef = useRef<HTMLButtonElement | null>(null);
  // Move keyboard focus into the drawer whenever it opens or shows another row.
  useEffect(() => {
    closeRef.current?.focus();
  }, [row.key]);
  return (
    <aside
      aria-label={`Details for ${row.name}`}
      className="fixed top-0 right-0 bottom-0 z-30 w-[440px] max-w-full overflow-auto bg-[var(--bg-surface)] border-l border-[var(--border-hairline)] px-6 py-5 animate-drawer-in"
    >
      <button
        ref={closeRef}
        type="button"
        onClick={onClose}
        aria-label="Close details"
        className="absolute top-3 right-3 p-1.5 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
      >
        <X size={16} strokeWidth={1.5} aria-hidden="true" />
      </button>
      <h2 className="font-mono text-[16px] font-semibold m-0 pr-8 break-all">{row.name}</h2>
      <p className="text-[12px] text-[var(--text-muted)] mt-1 mb-4">
        {row.kind === 'mcp' ? 'MCP server' : 'Skill'} · {row.creator} ·{' '}
        {availableIn.length ? `available in ${availableIn.join(', ')}` : 'not available to any detected agent'}
      </p>
      {row.description && <p className="text-[13px] text-[var(--text-secondary)] m-0">{row.description}</p>}

      {row.attention && (
        <>
          <h3 className="text-[11px] font-medium text-[var(--text-muted)] mt-5 mb-1.5">Attention</h3>
          <p
            className={`text-[12px] m-0 ${row.status === 'risk' ? 'text-[var(--status-danger)]' : 'text-[var(--text-secondary)]'}`}
          >
            {row.attention}
          </p>
        </>
      )}

      <h3 className="text-[11px] font-medium text-[var(--text-muted)] mt-5 mb-1.5">Where each agent finds it</h3>
      <div className="flex flex-col gap-1">
        {row.locations.map((l, i) => (
          <div
            key={`${l.agentId}:${i}`}
            className="font-mono text-[11px] text-[var(--text-secondary)] px-2.5 py-1.5 rounded-[6px] bg-[var(--bg-subtle)] break-all"
          >
            <span className="text-[var(--text-primary)] font-medium">{label(l.agentId)}</span> · {l.detail}
            {!l.enabled && <span className="text-[var(--text-muted)]"> (off)</span>}
          </div>
        ))}
      </div>

      {row.mcp && (
        <>
          <h3 className="text-[11px] font-medium text-[var(--text-muted)] mt-5 mb-1.5">Configuration</h3>
          <div className="flex flex-col gap-1.5">
            {row.mcp.map((e, i) => (
              <div key={i} className="text-[12px] text-[var(--text-secondary)]">
                <span className="text-[var(--text-primary)]">{e.runtime_label}</span> · {e.scope} · {e.transport}
                {e.version && ` · v${e.version}`}
                {e.project_path && <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">project {e.project_path}</div>}
                {(e.env_keys.length > 0 || e.header_keys.length > 0) && (
                  <div className="font-mono text-[11px] text-[var(--text-muted)] break-all">
                    {[...e.env_keys, ...e.header_keys].join(', ')} (values hidden)
                  </div>
                )}
                <div className="font-mono text-[10px] text-[var(--text-muted)] break-all">{e.source_file}</div>
              </div>
            ))}
          </div>
        </>
      )}

      {row.skill && (
        <>
          <h3 className="text-[11px] font-medium text-[var(--text-muted)] mt-5 mb-1.5">Security</h3>
          {findings.length === 0 ? (
            <p className="text-[12px] text-[var(--text-secondary)] m-0">No findings from the last scan.</p>
          ) : (
            <ul className="m-0 p-0 list-none flex flex-col gap-1.5">
              {findings.slice(0, 5).map((f, i) => (
                <li key={i} className="text-[12px] text-[var(--text-secondary)]">
                  <span className="font-mono text-[11px] text-[var(--text-primary)]">{f.severity}</span> · {f.message}
                  <div className="font-mono text-[10px] text-[var(--text-muted)] break-all">
                    {f.rel_path}:{f.line}
                  </div>
                </li>
              ))}
              {findings.length > 5 && (
                <li className="text-[11px] text-[var(--text-muted)]">{findings.length - 5} more in Vet &amp; install.</li>
              )}
            </ul>
          )}
        </>
      )}

      <div className="flex flex-wrap gap-2 mt-6">
        {row.skill && (
          <button
            type="button"
            onClick={() => onOpenFiles(row.skill!)}
            className="h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] text-[12px] font-medium"
          >
            Open files
          </button>
        )}
        <button
          type="button"
          onClick={onVet}
          className="h-8 px-3 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)]"
        >
          Open Vet &amp; install
        </button>
      </div>
    </aside>
  );
};

export const CapabilitiesView: React.FC<{
  model: CapabilityModel;
  loading: boolean;
  warnings: string[];
  onOpenFiles: (skill: UnifiedSkillRow) => void;
  onVet: () => void;
}> = ({ model, loading, warnings, onOpenFiles, onVet }) => {
  const [kind, setKind] = useState<KindFilter>('all');
  const [query, setQuery] = useState('');
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);

  const skillCount = model.rows.filter((r) => r.kind === 'skill').length;
  const mcpCount = model.rows.length - skillCount;
  const attentionCount = model.rows.filter(needsAttention).length;

  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = model.rows.filter(
      (r) =>
        (kind === 'all' || r.kind === kind) &&
        (!attentionOnly || needsAttention(r)) &&
        (!q || `${r.name} ${r.description} ${r.creator}`.toLowerCase().includes(q)),
    );
    return attentionOnly ? [...list].sort(compareByAttention) : list;
  }, [model.rows, kind, query, attentionOnly]);

  const selected = model.rows.find((r) => r.key === selectedKey) ?? null;

  // Remember what opened the drawer so focus can return there when it closes.
  const openerRef = useRef<HTMLElement | null>(null);
  const openRow = (key: string) => {
    if (!selectedKey) openerRef.current = document.activeElement as HTMLElement | null;
    setSelectedKey(key);
  };
  const closeDrawer = useCallback(() => {
    setSelectedKey(null);
    const opener = openerRef.current;
    openerRef.current = null;
    if (opener?.isConnected) requestAnimationFrame(() => opener.focus());
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (e.key === 'Escape' && selectedKey) closeDrawer();
      if (e.key === '/' && tag !== 'INPUT' && tag !== 'TEXTAREA') {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [selectedKey, closeDrawer]);

  const segBtn = (id: KindFilter, label: string) => (
    <button
      type="button"
      aria-pressed={kind === id}
      onClick={() => setKind(id)}
      className={`h-7 px-2.5 rounded-[6px] text-[12px] transition-colors duration-150 ${
        kind === id
          ? 'bg-[var(--bg-surface)] text-[var(--text-primary)] font-medium shadow-[0_0_0_1px_var(--border-strong)]'
          : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
      }`}
    >
      {label}
    </button>
  );

  return (
    <section aria-labelledby="capabilities-heading" className="flex flex-col gap-3 max-w-[1400px]">
      <div className="flex items-baseline gap-3">
        <h1 id="capabilities-heading" className="text-[20px] font-semibold tracking-tight m-0">
          What your agents can do
        </h1>
        <span className="font-mono text-[12px] text-[var(--text-muted)] tabular-nums">
          {skillCount} skills · {mcpCount} MCP servers · {model.agents.length} agents
        </span>
      </div>

      <div className="flex flex-wrap items-center gap-2.5">
        <div
          role="group"
          aria-label="Kind"
          className="inline-flex gap-0.5 p-0.5 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)]"
        >
          {segBtn('all', 'All')}
          {segBtn('skill', 'Skills')}
          {segBtn('mcp', 'MCP servers')}
        </div>
        <div className="relative">
          <Search
            size={14}
            strokeWidth={1.5}
            className="absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)] pointer-events-none"
            aria-hidden="true"
          />
          <input
            ref={searchRef}
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search capabilities"
            aria-label="Search capabilities"
            className="h-8 w-72 pl-8 pr-8 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[13px] text-[var(--text-primary)]"
          />
          <kbd className="keycap absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">/</kbd>
        </div>
        <button
          type="button"
          aria-pressed={attentionOnly}
          onClick={() => setAttentionOnly((v) => !v)}
          className={`inline-flex items-center gap-1.5 h-8 px-2 text-[12px] rounded-[6px] ${
            attentionOnly ? 'text-[var(--text-primary)] font-medium bg-[var(--bg-subtle)]' : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
          }`}
        >
          <span className={`w-[7px] h-[7px] rounded-full ${attentionCount ? 'bg-[var(--status-danger)]' : 'bg-[var(--border-strong)]'}`} aria-hidden="true" />
          Needs attention <span className="font-mono tabular-nums">{attentionCount}</span>
        </button>
      </div>

      {warnings.length > 0 && (
        <p className="m-0 text-[11px] font-mono text-[var(--status-warn)]">{warnings.join(' · ')}</p>
      )}

      <div className="rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] overflow-x-auto">
        <table className="w-full border-separate border-spacing-0 text-[13px]">
          <thead>
            <tr>
              <th scope="col" className="text-left font-medium text-[12px] text-[var(--text-secondary)] px-3 py-2.5 bg-[var(--bg-subtle)] border-b border-[var(--border-hairline)]">
                Capability
              </th>
              <th scope="col" className="text-left font-medium text-[12px] text-[var(--text-secondary)] px-3 py-2.5 bg-[var(--bg-subtle)] border-b border-[var(--border-hairline)] w-[170px]">
                Creator
              </th>
              {model.agents.map((a) => (
                <th
                  key={a.id}
                  scope="col"
                  className="text-center font-medium text-[12px] text-[var(--text-primary)] px-2 py-2.5 bg-[var(--bg-subtle)] border-b border-[var(--border-hairline)] w-[112px] whitespace-nowrap"
                >
                  {a.label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.length === 0 ? (
              <tr>
                <td colSpan={2 + model.agents.length} className="px-4 py-10 text-center text-[13px] text-[var(--text-muted)]">
                  {loading && model.rows.length === 0
                    ? 'Reading your agents’ skills and MCP servers…'
                    : model.rows.length === 0
                      ? 'No skills or MCP servers found for any agent.'
                      : 'Nothing matches. Clear the search or filters to see every capability.'}
                </td>
              </tr>
            ) : (
              rows.map((r) => (
                <tr
                  key={r.key}
                  onClick={() => openRow(r.key)}
                  aria-selected={selectedKey === r.key}
                  className={`cursor-pointer transition-colors duration-[120ms] ${
                    selectedKey === r.key ? 'bg-[var(--bg-raised)]' : 'hover:bg-[var(--bg-subtle)]'
                  }`}
                >
                  <td className="px-3 py-2 border-b border-[var(--border-hairline)]">
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        openRow(r.key);
                      }}
                      className="flex items-center gap-2 text-left bg-transparent p-0 border-0"
                      aria-label={`${r.name} ${r.kind === 'mcp' ? 'MCP server' : 'skill'}, ${STATUS_LABEL[r.status]}. Show details`}
                    >
                      <span className={`w-[7px] h-[7px] rounded-full shrink-0 ${DOT[r.status]}`} title={STATUS_LABEL[r.status]} />
                      <span className="font-mono text-[13px] font-medium text-[var(--text-primary)]">{r.name}</span>
                      <span className="font-mono text-[10px] leading-4 px-1.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-muted)]">
                        {r.kind === 'mcp' ? 'MCP' : 'Skill'}
                      </span>
                    </button>
                    {r.description && (
                      <div className="pl-[15px] text-[12px] text-[var(--text-muted)] truncate max-w-[520px]">{r.description}</div>
                    )}
                  </td>
                  <td className="px-3 py-2 border-b border-[var(--border-hairline)] text-[12px] text-[var(--text-secondary)] whitespace-nowrap">
                    {r.creator}
                  </td>
                  {model.agents.map((a) => (
                    <td key={a.id} className="px-2 py-2 border-b border-[var(--border-hairline)] text-center font-mono text-[13px]">
                      <Cell state={r.cells[a.id]} />
                    </td>
                  ))}
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      <div className="flex flex-wrap gap-4 text-[11px] text-[var(--text-muted)]">
        <span>✓ agent can use it</span>
        <span>— not available</span>
        <span>
          <span className="line-through">off</span> installed but disabled
        </span>
        <span>
          <span className="text-[var(--status-modified)]">✓*</span> set up differently
        </span>
        {(['risk', 'drift', 'broken'] as const).map((s) => (
          <span key={s} className="inline-flex items-center gap-1.5">
            <span className={`w-[7px] h-[7px] rounded-full ${DOT[s]}`} aria-hidden="true" />
            {STATUS_LABEL[s].toLowerCase()}
          </span>
        ))}
      </div>

      {selected && (
        <Drawer
          row={selected}
          agents={model.agents}
          onClose={closeDrawer}
          onOpenFiles={onOpenFiles}
          onVet={onVet}
        />
      )}
    </section>
  );
};
