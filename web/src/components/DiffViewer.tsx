import React from 'react';
import { FileDiff as FileDiffIcon } from 'lucide-react';
import type { DirectoryDiff } from '../api/types';

export const DiffViewer: React.FC<{
  diff: DirectoryDiff | null;
  emptyText?: string;
}> = ({ diff, emptyText = 'No file differences detected' }) => {
  if (!diff || !diff.has_changes || diff.files.length === 0) {
    return (
      <div className="p-4 border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] text-[13px] text-[var(--text-muted)]">
        {emptyText}
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      {diff.files.map((file) => (
        <div
          key={file.rel_path}
          className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-surface)] overflow-hidden"
        >
          <div className="flex items-center justify-between gap-3 px-3 py-2 bg-[var(--bg-subtle)] border-b border-[var(--border-hairline)]">
            <div className="flex items-center gap-2 min-w-0">
              <FileDiffIcon size={15} strokeWidth={1.5} className="text-[var(--text-muted)] shrink-0" aria-hidden="true" />
              <span className="font-mono text-[12px] text-[var(--text-primary)] truncate">
                {file.rel_path}
              </span>
            </div>
            <span className="font-mono text-[11px] text-[var(--text-muted)] shrink-0">
              {file.status}
            </span>
          </div>

          {file.binary ? (
            <div className="px-3 py-2 font-mono text-[12px] text-[var(--text-muted)]">
              Binary file differs
            </div>
          ) : (
            <div className="overflow-x-auto font-mono text-[12px] leading-[18px]">
              <table className="w-full border-collapse">
                <tbody>
                  {file.lines.map((line, idx) => {
                    const rowBg =
                      line.kind === 'insert'
                        ? 'bg-[color-mix(in_srgb,var(--status-synced)_12%,transparent)]'
                        : line.kind === 'delete'
                          ? 'bg-[color-mix(in_srgb,var(--status-danger)_12%,transparent)]'
                          : '';
                    const sign =
                      line.kind === 'insert' ? '+' : line.kind === 'delete' ? '-' : ' ';
                    const signColor =
                      line.kind === 'insert'
                        ? 'text-[var(--status-synced)]'
                        : line.kind === 'delete'
                          ? 'text-[var(--status-danger)]'
                          : 'text-[var(--text-muted)]';

                    return (
                      <tr key={idx} className={rowBg}>
                        <td className="w-10 px-2 text-right select-none tabular-nums text-[var(--text-muted)] border-r border-[var(--border-hairline)]">
                          {line.old_line ?? ''}
                        </td>
                        <td className="w-10 px-2 text-right select-none tabular-nums text-[var(--text-muted)] border-r border-[var(--border-hairline)]">
                          {line.new_line ?? ''}
                        </td>
                        <td className={`w-5 px-1.5 select-none text-center ${signColor}`}>
                          {sign}
                        </td>
                        <td className="px-2 whitespace-pre text-[var(--text-primary)]">
                          {line.content.replace(/\n$/, '')}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      ))}
    </div>
  );
};
