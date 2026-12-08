import React, { useCallback, useEffect, useState } from 'react';
import { RefreshCw, Store } from 'lucide-react';
import { api } from '../api/client';
import type { CliExecutionResult, MarketplacesOverview } from '../api/types';
import { CliOutputDrawer } from '../components/CliOutputDrawer';

/** Marketplace catalogs per agent, updated only through each agent's own CLI. */
export const MarketplacesPanel: React.FC<{
  onRefreshAll: () => Promise<void>;
  onNotify: (msg: string) => void;
}> = ({ onRefreshAll, onNotify }) => {
  const [overview, setOverview] = useState<MarketplacesOverview | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [cliResults, setCliResults] = useState<CliExecutionResult[] | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setOverview(await api.getMarketplaces());
    } catch (err) {
      onNotify(err instanceof Error ? err.message : "Couldn't load marketplaces.");
    } finally {
      setLoading(false);
    }
  }, [onNotify]);

  useEffect(() => {
    void load();
  }, [load]);

  const updateCatalog = async (harnessId: string) => {
    setBusy(harnessId);
    try {
      const res = await api.updateMarketplace({ harness_id: harnessId, marketplace: null, scope: 'user' });
      setOverview(res.overview);
      setCliResults(res.results);
      await onRefreshAll();
      onNotify(
        res.results.every((r) => r.success)
          ? `Catalog updated for ${harnessId}.`
          : `Catalog update for ${harnessId} finished with errors.`,
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Catalog update failed.');
    } finally {
      setBusy(null);
    }
  };

  return (
    <section aria-labelledby="marketplaces-heading" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-col gap-0.5">
          <h2 id="marketplaces-heading" className="flex items-center gap-2 text-[16px] font-semibold tracking-tight m-0">
            <Store size={16} strokeWidth={1.5} className="text-[var(--text-muted)]" aria-hidden="true" />
            Marketplaces
          </h2>
          <p className="text-[12px] text-[var(--text-muted)] m-0">
            Catalogs each agent installs plugins from. Updates run through that agent's own CLI.
          </p>
        </div>
        <button
          type="button"
          disabled={loading}
          onClick={() => void load()}
          className="inline-flex items-center gap-1.5 h-8 px-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[12px] hover:bg-[var(--bg-subtle)] disabled:opacity-50"
        >
          <RefreshCw size={12} className={loading ? 'animate-spin' : ''} aria-hidden="true" />
          <span>Rescan</span>
        </button>
      </div>

      {overview && (
        <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-2">
          {overview.harnesses.map((h) => {
            const canUpdate =
              h.mode === 'full_native_cli' &&
              h.cli_installed &&
              ['claude-code', 'codex', 'gemini-cli', 'github-copilot'].includes(h.harness_id);
            const catalogs = overview.marketplaces.filter((m) => m.harness_id === h.harness_id);
            return (
              <div
                key={h.harness_id}
                className="p-3 rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)] flex flex-col gap-1.5 text-[12px]"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-[var(--text-primary)]">{h.label}</span>
                  <span className="font-mono text-[10px] text-[var(--text-muted)]">
                    {h.mode === 'full_native_cli' ? (h.cli_installed ? 'CLI ready' : 'CLI missing') : 'view only'}
                  </span>
                </div>
                <span className="text-[11px] text-[var(--text-secondary)]">{h.note}</span>
                {catalogs.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {catalogs.map((m) => (
                      <span
                        key={m.id}
                        className="font-mono text-[10px] px-1.5 py-0.5 rounded-[4px] border border-[var(--border-hairline)] text-[var(--text-secondary)]"
                      >
                        {m.name}
                      </span>
                    ))}
                  </div>
                )}
                {canUpdate && (
                  <div className="flex justify-end">
                    <button
                      type="button"
                      disabled={busy !== null}
                      onClick={() => void updateCatalog(h.harness_id)}
                      className="h-7 px-2.5 rounded-[5px] border border-[var(--border-hairline)] bg-[var(--bg-subtle)] text-[11px] hover:bg-[var(--bg-raised)] disabled:opacity-50"
                    >
                      {busy === h.harness_id ? 'Updating…' : 'Update catalog'}
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      <CliOutputDrawer title="Marketplace CLI output" results={cliResults} onDismiss={() => setCliResults(null)} />
    </section>
  );
};
