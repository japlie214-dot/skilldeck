// Pure block parser for the read-only SKILL.md preview. Every branch consumes at least one
// line, so any input terminates (a `####` heading used to stall the paragraph loop forever).

export type MarkdownBlock =
  | { kind: 'heading'; level: number; text: string }
  | { kind: 'code'; lang: string; text: string }
  | { kind: 'list'; items: string[] }
  | { kind: 'paragraph'; text: string };

const HEADING = /^(#{1,6})\s+(.*)$/;
const LIST_ITEM = /^\s*[-*]\s+/;

export function parseMarkdownBlocks(markdown: string): MarkdownBlock[] {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (line.startsWith('```')) {
      const lang = line.slice(3).trim();
      const code: string[] = [];
      i++;
      while (i < lines.length && !lines[i].startsWith('```')) code.push(lines[i++]);
      i++; // closing fence (or end of file)
      blocks.push({ kind: 'code', lang, text: code.join('\n') });
      continue;
    }

    const heading = HEADING.exec(line);
    if (heading) {
      blocks.push({ kind: 'heading', level: heading[1].length, text: heading[2] });
      i++;
      continue;
    }

    if (LIST_ITEM.test(line)) {
      const items: string[] = [];
      while (i < lines.length && LIST_ITEM.test(lines[i])) items.push(lines[i++].replace(LIST_ITEM, ''));
      blocks.push({ kind: 'list', items });
      continue;
    }

    if (line.trim() === '') {
      i++;
      continue;
    }

    // Paragraph: always take the current line, then continue until a different block starts.
    const para: string[] = [line];
    i++;
    while (
      i < lines.length &&
      lines[i].trim() !== '' &&
      !HEADING.test(lines[i]) &&
      !lines[i].startsWith('```') &&
      !LIST_ITEM.test(lines[i])
    ) {
      para.push(lines[i++]);
    }
    blocks.push({ kind: 'paragraph', text: para.join(' ') });
  }

  return blocks;
}
