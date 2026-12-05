import React from 'react';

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

export const MarkdownPreview: React.FC<{ markdown: string }> = ({ markdown }) => {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const blocks: React.ReactNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (line.startsWith('```')) {
      const lang = line.slice(3).trim();
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i].startsWith('```')) {
        codeLines.push(lines[i]);
        i++;
      }
      i++;
      blocks.push(
        <div
          key={blocks.length}
          className="border border-[var(--border-hairline)] rounded-[8px] bg-[var(--bg-subtle)] overflow-hidden"
        >
          {lang && (
            <div className="px-3 py-1 border-b border-[var(--border-hairline)] font-mono text-[11px] text-[var(--text-muted)]">
              {lang}
            </div>
          )}
          <pre className="p-3 m-0 overflow-x-auto font-mono text-[12px] leading-[18px] text-[var(--text-primary)]">
            {codeLines.join('\n')}
          </pre>
        </div>,
      );
      continue;
    }

    if (line.startsWith('# ')) {
      blocks.push(
        <h2 key={blocks.length} className="text-[18px] font-medium leading-6 text-[var(--text-primary)] mt-2">
          {renderInline(line.slice(2))}
        </h2>,
      );
      i++;
      continue;
    }
    if (line.startsWith('## ')) {
      blocks.push(
        <h3 key={blocks.length} className="text-[15px] font-medium leading-5 text-[var(--text-primary)] mt-2">
          {renderInline(line.slice(3))}
        </h3>,
      );
      i++;
      continue;
    }
    if (line.startsWith('### ')) {
      blocks.push(
        <h4 key={blocks.length} className="text-[14px] font-medium leading-5 text-[var(--text-primary)] mt-1">
          {renderInline(line.slice(4))}
        </h4>,
      );
      i++;
      continue;
    }

    if (/^\s*[-*]\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*[-*]\s+/, ''));
        i++;
      }
      blocks.push(
        <ul key={blocks.length} className="list-disc pl-5 space-y-1 text-[13px] text-[var(--text-secondary)]">
          {items.map((it, idx) => (
            <li key={idx}>{renderInline(it)}</li>
          ))}
        </ul>,
      );
      continue;
    }

    if (line.trim() === '') {
      i++;
      continue;
    }

    const para: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() !== '' &&
      !lines[i].startsWith('#') &&
      !lines[i].startsWith('```') &&
      !/^\s*[-*]\s+/.test(lines[i])
    ) {
      para.push(lines[i]);
      i++;
    }
    blocks.push(
      <p key={blocks.length} className="text-[13px] leading-5 text-[var(--text-secondary)]">
        {renderInline(para.join(' '))}
      </p>,
    );
  }

  return <div className="flex flex-col gap-3">{blocks}</div>;
};
