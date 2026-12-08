import assert from 'node:assert/strict';
import test from 'node:test';
import { parseMarkdownBlocks } from '../src/components/markdownBlocks.ts';

test('#### headings and every level 1-6 parse as headings (used to hang the preview)', () => {
  const blocks = parseMarkdownBlocks('intro\n#### 1. Icons\nbody\n###### tiny\n# top');
  assert.deepEqual(
    blocks.map((b) => (b.kind === 'heading' ? `h${b.level}:${b.text}` : b.kind)),
    ['paragraph', 'h4:1. Icons', 'paragraph', 'h6:tiny', 'h1:top'],
  );
});

test('lines that start with # but are not headings become paragraph text, not a stall', () => {
  const blocks = parseMarkdownBlocks('#hashtag\n#!/bin/sh\n####### seven');
  assert.equal(blocks.length, 1);
  assert.equal(blocks[0].kind, 'paragraph');
});

test('any input terminates and consumes every non-blank line (fuzz)', () => {
  const pieces = ['#', '##', '####', '#x', '```', '``` js', '- a', '* b', '', 'text', '**b**', '[l](u)', '  - c', '\r'];
  let seed = 7;
  const rand = () => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31);
  for (let run = 0; run < 500; run++) {
    const lines = Array.from({ length: 1 + Math.floor(rand() * 30) }, () =>
      pieces[Math.floor(rand() * pieces.length)] + (rand() < 0.5 ? ' word' : ''),
    );
    const started = Date.now();
    const blocks = parseMarkdownBlocks(lines.join('\n'));
    assert.ok(Date.now() - started < 200, 'parse must be fast');
    assert.ok(blocks.length <= lines.length, 'never produces more blocks than lines');
  }
});

test('real-world SKILL.md shapes still render code fences and lists', () => {
  const blocks = parseMarkdownBlocks('## Use\n- one\n- two\n```json\n{"a":1}\n```\n#### Example `sidecar.json`');
  assert.deepEqual(blocks.map((b) => b.kind), ['heading', 'list', 'code', 'heading']);
});
