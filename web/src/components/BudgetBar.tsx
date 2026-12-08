import React from 'react';

export const BudgetBar: React.FC<{
  used: number;
  max: number | null;
  compact?: boolean;
}> = ({ used, max, compact = true }) => {
  const effectiveMax = max ?? 8000;
  const pct = effectiveMax > 0 ? Math.min(100, Math.round((used / effectiveMax) * 100)) : 0;
  const fillColor =
    used > effectiveMax
      ? 'bg-[var(--status-danger)]'
      : pct >= 80
        ? 'bg-[var(--status-warn)]'
        : 'bg-[var(--text-muted)]';

  return (
    <div className="flex flex-col gap-1 min-w-0">
      <div className="flex items-center justify-between gap-2 text-[11px] leading-4 font-mono tabular-nums text-[var(--text-muted)]">
        <span>
          {used.toLocaleString()} / {effectiveMax.toLocaleString()} ch
        </span>
        {!compact && <span>{pct}%</span>}
      </div>
      <div
        className="w-full h-1 rounded-[2px] bg-[var(--bg-subtle)] overflow-hidden"
        role="progressbar"
        aria-valuenow={used}
        aria-valuemin={0}
        aria-valuemax={effectiveMax}
        aria-label="Target catalog character budget"
      >
        <div
          className={`h-full transition-[width] duration-150 ${fillColor}`}
          style={{ width: `${pct}%` }}
        />
      </div>
    </div>
  );
};
