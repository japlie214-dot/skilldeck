import React from 'react';
import { parseMarkdownBlocks } from './markdownBlocks';

function renderInline(text: string): React.ReactNode[] {
  const tokens: React.ReactNode[] = [];
  let rest = text;
  let key = 0;

  while (rest.length > 0) {
    const codeMatch = rest.match(/`([^`]+)`/);
    const linkMatch = rest.match(/\[([^\]]+)\]\(([^)]+)\)/);
    const boldMatch = rest.match(/\*\*([^*]+)\*\*/);

    const candidates = [
      codeMatch ? { kind: 'code', idx: codeMatch.index ?? 0, m: codeMatch } : null,
      linkMatch ? { kind: 'link', idx: linkMatch.index ?? 0, m: linkMatch } : null,
      boldMatch ? { kind: 'bold', idx: boldMatch.index ?? 0, m: boldMatch } : null,
    ].filter((c): c is NonNullable<typeof c> => c !== null);

    if (candidates.length === 0) {
      tokens.push(rest);
      break;
    }

    candidates.sort((a, b) => a.idx - b.idx);
    const first = candidates[0];
    if (first.idx > 0) {
      tokens.push(rest.slice(0, first.idx));
    }

    if (first.kind === 'code') {
      tokens.push(
        <code
          key={key++}
          className="px-1.5 py-0.5 rounded-[4px] bg-[var(--bg-subtle)] font-mono text-[12px] text-[var(--text-primary)]"
        >
          {first.m[1]}
        </code>,
      );
    } else if (first.kind === 'link') {
      tokens.push(
        <span key={key++} className="underline decoration-[var(--border-strong)] underline-offset-2">
          {first.m[1]} <span className="font-mono text-[11px] text-[var(--text-muted)]">({first.m[2]})</span>
        </span>,
      );
    } else if (first.kind === 'bold') {
      tokens.push(
        <strong key={key++} className="font-semibold text-[var(--text-primary)]">
          {first.m[1]}
        </strong>,
      );
    }

    rest = rest.slice(first.idx + first.m[0].length);
  }

  return tokens;
}

const HEADING_CLASS: Record<number, string> = {
  1: 'text-[18px] font-medium leading-6 text-[var(--text-primary)] mt-2',
  2: 'text-[15px] font-medium leading-5 text-[var(--text-primary)] mt-2',
  3: 'text-[14px] font-medium leading-5 text-[var(--text-primary)] mt-1',
};

export const MarkdownPreview: React.FC<{ markdown: string }> = ({ markdown }) => {
  const blocks = parseMarkdownBlocks(markdown).map((b, key) => {
    if (b.kind === 'code') {
      return (
        <div key={key} className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-subtle)] overflow-hidden">
          {b.lang && (
            <div className="px-3 py-1 border-b border-[var(--border-hairline)] font-mono text-[11px] text-[var(--text-muted)]">
              {b.lang}
            </div>
          )}
          <pre className="p-3 m-0 overflow-x-auto font-mono text-[12px] leading-[18px] text-[var(--text-primary)]">{b.text}</pre>
        </div>
      );
    }
    if (b.kind === 'heading') {
      const Tag = (['h2', 'h3', 'h4', 'h5', 'h6', 'h6'] as const)[b.level - 1];
      return (
        <Tag key={key} className={HEADING_CLASS[b.level] ?? 'text-[13px] font-semibold leading-5 text-[var(--text-primary)] mt-1'}>
          {renderInline(b.text)}
        </Tag>
      );
    }
    if (b.kind === 'list') {
      return (
        <ul key={key} className="list-disc pl-5 space-y-1 text-[13px] text-[var(--text-secondary)]">
          {b.items.map((it, idx) => (
            <li key={idx}>{renderInline(it)}</li>
          ))}
        </ul>
      );
    }
    return (
      <p key={key} className="text-[13px] leading-5 text-[var(--text-secondary)]">
        {renderInline(b.text)}
      </p>
    );
  });

  return <div className="flex flex-col gap-3">{blocks}</div>;
};
