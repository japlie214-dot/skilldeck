import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Plus, RefreshCw, Store } from 'lucide-react';
import { api } from '../api/client';
import {
  MARKETPLACE_AGENTS,
  checkedAgo,
  marketplaceAddSupport,
  marketplaceSummary,
  planMarketplaceUpdate,
  updateCommandText,
} from '../api/marketplaceUpdates';
import type {
  CliExecutionResult,
  MarketplacesOverview,
  MarketplaceUpdateStatus,
  MarketplaceUpdatesResult,
} from '../api/types';
import { CliOutputDrawer } from '../components/CliOutputDrawer';

/** Update-check agent id for a harness card ('antigravity-cli' card shows 'antigravity' catalogs). */
const agentOfHarness = (h: string) => (h === 'antigravity-cli' ? 'antigravity' : h);

/**
 * Marketplaces for every agent in one place: add a catalog to several agents at once, see each
 * agent's catalogs with their update status, and update them through that agent's own CLI.
 */
export const MarketplacesPanel: React.FC<{
  updates: MarketplaceUpdatesResult | null;
  checkingUpdates: boolean;
  onCheckUpdates: (force: boolean) => Promise<void>;
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ updates, checkingUpdates, onCheckUpdates, onRefreshAll, onNotify }) => {
  const [overview, setOverview] = useState<MarketplacesOverview | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [cliResults, setCliResults] = useState<CliExecutionResult[] | null>(null);
  const [source, setSource] = useState('');
  const [chosen, setChosen] = useState<Record<string, boolean>>({});

  const load = useCallback(async () => {
    try {
      setOverview(await api.getMarketplaces());
    } catch (err) {
      onNotify(err instanceof Error ? err.message : "Couldn't load marketplaces.");
    }
  }, [onNotify]);

  useEffect(() => {
    void load();
  }, [load]);

  const harnesses = (overview?.harnesses ?? [])
    .filter((h) => MARKETPLACE_AGENTS.includes(h.harness_id))
    .sort((a, b) => MARKETPLACE_AGENTS.indexOf(a.harness_id) - MARKETPLACE_AGENTS.indexOf(b.harness_id));
  const addable = useMemo(
    () => harnesses.filter((h) => marketplaceAddSupport(h.harness_id).ok && h.cli_installed),
    [harnesses],
  );
  // Default: every agent that can take the marketplace.
  useEffect(() => {
    setChosen((prev) =>
      Object.keys(prev).length ? prev : Object.fromEntries(addable.map((h) => [h.harness_id, true])),
    );
  }, [addable]);
  const selected = addable.filter((h) => chosen[h.harness_id]).map((h) => h.harness_id);

  const afterChange = async (res: { results: CliExecutionResult[]; overview: MarketplacesOverview }, what: string) => {
    setOverview(res.overview);
    setCliResults(res.results);
    const ok = res.results.every((r) => r.success);
    onNotify(ok ? `${what} done.` : `${what} finished with errors. The command output is below.`);
    await onRefreshAll();
    await onCheckUpdates(false);
  };

  const addMarketplace = async (e: React.FormEvent) => {
    e.preventDefault();
    const src = source.trim();
    if (!src || selected.length === 0) return;
    setBusy('add');
    try {
      const res = await api.addMarketplace({ harness_ids: selected, source: src });
      await afterChange(res, `Adding ${src}`);
      if (res.results.every((r) => r.success)) setSource('');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : `Couldn't add ${src}.`);
    } finally {
      setBusy(null);
    }
  };

  const updateOne = async (m: MarketplaceUpdateStatus) => {
    const steps = planMarketplaceUpdate(m);
    if (steps.length === 0) return;
    setBusy(`${m.harness_id}:${m.name}`);
    const results: CliExecutionResult[] = [];
    let last: MarketplacesOverview | null = null;
    try {
      for (const s of steps) {
        const res = await api.updateMarketplace(s);
        results.push(...res.results);
        last = res.overview;
      }
      if (last) await afterChange({ results, overview: last }, `Updating ${m.name}`);
    } catch (err) {
      // Keep the output of the steps that did run.
      if (results.length) setCliResults(results);
      onNotify(err instanceof Error ? err.message : `Couldn't update ${m.name}.`);
    } finally {
      setBusy(null);
    }
  };

  const updateAllFor = async (harnessId: string) => {
    setBusy(`all:${harnessId}`);
    try {
      const res = await api.updateMarketplace({ harness_id: harnessId, marketplace: null, scope: 'user' });
      await afterChange(res, 'Updating every catalog');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Catalog update failed.');
    } finally {
      setBusy(null);
    }
  };

  return (
    <section aria-labelledby="marketplaces-heading" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <h2 id="marketplaces-heading" className="flex items-center gap-2 text-[16px] font-semibold tracking-tight m-0">
            <Store size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            Marketplaces
          </h2>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Catalogs your agents install plugins from. Adding and updating run through each agent's own CLI.
          </p>
        </div>
        <span className="inline-flex items-center gap-2 text-[12px] text-[var(--text-muted)]">
          {checkingUpdates
            ? 'Checking…'
            : updates?.remote_checked_at
              ? `Checked ${checkedAgo(updates.remote_checked_at)}`
              : 'Not checked yet'}
          <button
            type="button"
            disabled={checkingUpdates}
            onClick={() => void onCheckUpdates(true)}
            className="inline-flex items-center gap-1 h-7 px-2 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] hover:bg-[var(--bg-subtle)] disabled:opacity-50"
          >
            <RefreshCw size={12} className={checkingUpdates ? 'animate-spin' : ''} aria-hidden="true" />
            Check now
          </button>
        </span>
      </div>

      {/* Add a marketplace to several agents at once */}
      <form
        onSubmit={addMarketplace}
        className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-2.5 text-[12px]"
      >
        <label htmlFor="mp-source" className="font-medium text-[13px] text-[var(--text-primary)]">
          Add a marketplace
        </label>
        <div className="flex flex-wrap items-center gap-2">
          <input
            id="mp-source"
            value={source}
            onChange={(e) => setSource(e.target.value)}
            placeholder="owner/repo, a Git URL, or a local folder"
            className="h-8 flex-1 min-w-[280px] px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] font-mono text-[12px]"
          />
          <button
            type="submit"
            disabled={busy !== null || !source.trim() || selected.length === 0}
            className="inline-flex items-center gap-1.5 h-8 px-3 rounded-[6px] bg-[var(--accent-primary)] text-[var(--accent-primary-text)] font-medium disabled:opacity-50"
          >
            <Plus size={14} aria-hidden="true" />
            {busy === 'add'
              ? 'Adding…'
              : `Add to ${selected.length} agent${selected.length === 1 ? '' : 's'}`}
          </button>
        </div>
        <fieldset className="flex flex-wrap gap-x-5 gap-y-1.5 border-0 p-0 m-0">
          <legend className="visually-hidden">Agents to add it to</legend>
          {harnesses.map((h) => {
            const support = marketplaceAddSupport(h.harness_id);
            const why = !support.ok ? support.reason : !h.cli_installed ? `${h.label} isn't installed on this machine.` : undefined;
            return (
              <label
                key={h.harness_id}
                title={why}
                className={`inline-flex items-center gap-1.5 ${why ? 'text-[var(--text-muted)] opacity-60' : 'text-[var(--text-secondary)]'}`}
              >
                <input
                  type="checkbox"
                  disabled={!!why}
                  checked={!why && !!chosen[h.harness_id]}
                  onChange={(e) => setChosen((c) => ({ ...c, [h.harness_id]: e.target.checked }))}
                />
                {h.label}
                {why && <span className="text-[11px]">({support.ok ? 'not installed' : "can't"})</span>}
              </label>
            );
          })}
        </fieldset>
        <p className="m-0 text-[11px] text-[var(--text-muted)]">
          Adding a catalog installs nothing. Plugins from it are still installed one by one, after vetting.
        </p>
      </form>

      {/* Every agent's catalogs with status and Update */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
        {harnesses.map((h) => {
          const agent = agentOfHarness(h.harness_id);
          const list = (updates?.marketplaces ?? []).filter((m) => m.harness_id === agent);
          const canUpdateAll = h.cli_installed && (h.harness_id === 'claude-code' || h.harness_id === 'codex');
          return (
            <div
              key={h.harness_id}
              className="rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] flex flex-col"
            >
              <div className="flex items-center justify-between gap-2 px-3 py-2 border-b border-[var(--border-hairline)]">
                <span className="font-medium text-[13px] text-[var(--text-primary)]">{h.label}</span>
                <span className="flex items-center gap-2">
                  <span className="font-mono text-[10px] text-[var(--text-muted)]">
                    {h.cli_installed ? 'CLI ready' : 'not installed'}
                  </span>
                  {canUpdateAll && list.length > 0 && (
                    <button
                      type="button"
                      disabled={busy !== null}
                      onClick={() => void updateAllFor(h.harness_id)}
                      title={`Runs: ${updateCommandText(h.harness_id, '', null).replace(/ $/, '')} (every catalog)`}
                      className="h-6 px-2 rounded-[4px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[11px] hover:bg-[var(--bg-raised)] disabled:opacity-50"
                    >
                      {busy === `all:${h.harness_id}` ? 'Updating…' : 'Update all catalogs'}
                    </button>
                  )}
                </span>
              </div>
              {list.length === 0 ? (
                <p className="m-0 px-3 py-2.5 text-[var(--text-muted)]">
                  {!h.cli_installed ? `${h.label} isn't installed on this machine.` : 'No marketplaces found.'}
                </p>
              ) : (
                <ul className="m-0 p-0 list-none divide-y divide-[var(--border-hairline)]">
                  {list.map((m) => {
                    const sum = marketplaceSummary(m);
                    const steps = planMarketplaceUpdate(m);
                    const key = `${m.harness_id}:${m.name}`;
                    return (
                      <li key={key} className="flex items-center gap-3 px-3 py-2">
                        <div className="min-w-0 flex-1">
                          <div className="font-mono text-[12px] text-[var(--text-primary)] truncate">{m.name}</div>
                          {m.source_url && (
                            <div className="font-mono text-[10px] text-[var(--text-muted)] truncate" title={m.source_url}>
                              {m.source_url}
                            </div>
                          )}
                        </div>
                        <span
                          className={`text-[11px] text-right max-w-[45%] ${
                            sum.tone === 'update' ? 'text-[var(--status-synced)]' : 'text-[var(--text-muted)]'
                          }`}
                        >
                          {sum.text}
                          {m.plugins.length > 0 && (
                            <span className="text-[var(--text-muted)]">
                              {' '}
                              · {m.plugins.length} installed
                            </span>
                          )}
                        </span>
                        {steps.length > 0 && h.cli_installed && (
                          <button
                            type="button"
                            disabled={busy !== null}
                            onClick={() => void updateOne(m)}
                            title={`Runs: ${steps.map((s) => updateCommandText(m.harness_id, s.marketplace, s.plugin, s.scope)).join('; ')}`}
                            className={`h-6 px-2 rounded-[4px] border text-[11px] shrink-0 disabled:opacity-50 ${
                              m.update_available
                                ? 'border-[var(--status-synced)] text-[var(--status-synced)] bg-[var(--bg-surface)]'
                                : 'border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:bg-[var(--bg-raised)]'
                            }`}
                          >
                            {busy === key ? 'Updating…' : 'Update'}
                          </button>
                        )}
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          );
        })}
      </div>

      <CliOutputDrawer title="Marketplace command output" results={cliResults} onDismiss={() => setCliResults(null)} />
    </section>
  );
};
