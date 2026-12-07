import React from 'react';
import { CheckCircle2, Terminal, XCircle } from 'lucide-react';
import type { CliExecutionResult } from '../api/types';

export const CliOutputDrawer: React.FC<{
  title?: string;
  results: CliExecutionResult[] | null;
  onDismiss?: () => void;
}> = ({ title = 'CLI Execution Output', results, onDismiss }) => {
  if (!results || results.length === 0) return null;

  return (
    <div className="p-3 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-subtle)] flex flex-col gap-2 text-[12px]">
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
          <Terminal size={13} strokeWidth={1.5} aria-hidden="true" />
          <span>{title}</span>
        </span>
        {onDismiss && (
          <button
            type="button"
            onClick={onDismiss}
            className="text-[11px] font-mono text-[var(--text-muted)] hover:text-[var(--text-primary)]"
          >
            Dismiss
          </button>
        )}
      </div>

      <div className="flex flex-col gap-2">
        {results.map((res, idx) => (
          <div
            key={`${res.harness_id}-${res.action}-${idx}`}
            className="p-2.5 rounded-[6px] border border-[var(--border-hairline)] bg-[var(--bg-canvas)] flex flex-col gap-1.5"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="inline-flex items-center gap-1.5 font-mono text-[11px] text-[var(--text-primary)]">
                {res.success ? (
                  <CheckCircle2 size={13} className="text-[var(--status-synced)] shrink-0" aria-hidden="true" />
                ) : (
                  <XCircle size={13} className="text-[var(--status-danger)] shrink-0" aria-hidden="true" />
                )}
                <span>{res.command_line}</span>
              </div>
              <span className="font-mono text-[10px] text-[var(--text-muted)] tabular-nums">
                {res.harness_id} · exit {res.exit_code} · {res.duration_ms}ms
              </span>
            </div>
            {res.stdout.trim() && (
              <pre className="m-0 p-2 rounded-[4px] bg-[var(--bg-surface)] border border-[var(--border-hairline)] font-mono text-[11px] text-[var(--text-secondary)] whitespace-pre-wrap break-all max-h-36 overflow-auto">
                {res.stdout.trim()}
              </pre>
            )}
            {res.stderr.trim() && (
              <pre className="m-0 p-2 rounded-[4px] bg-[var(--bg-surface)] border border-[var(--border-hairline)] font-mono text-[11px] text-[var(--status-danger)] whitespace-pre-wrap break-all max-h-36 overflow-auto">
                {res.stderr.trim()}
              </pre>
            )}
          </div>
        ))}
      </div>
    </div>
  );
};
