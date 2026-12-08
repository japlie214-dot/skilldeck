import assert from 'node:assert/strict';
import test from 'node:test';
import {
  agentCellsForRow,
  agentFolders,
  agentHomeTarget,
  agentIdOf,
  detectAgents,
} from '../src/api/capabilities.ts';
import { groupUnifiedRows, mcpToUnifiedRows, normalizeWorkbenchRows } from '../src/api/grouping.ts';
import type {
  IndependentSkillEntry,
  McpServerEntry,
  PluginSkillEntry,
  TargetInfo,
  WorkbenchSnapshot,
} from '../src/api/types.ts';

function target(id: string, harnesses: string[], detected: boolean, alsoReads: string[] = []): TargetInfo {
  return {
    def: {
      id,
      label: id,
      harnesses,
      global_dir: `~/${id}/skills`,
      project_dir: `.${id}/skills`,
      ignored_subdirs: [],
      also_reads_targets: alsoReads,
      supports_hot_reload: false,
      strict_folder_name: false,
      index_char_budget: null,
      secondary: false,
    },
    resolved_global_dir: `C:/home/${id}/skills`,
    resolved_global_norm: `c:/home/${id}/skills`,
    resolved_codex_config_path: null,
    detected,
    detection_source: 'test',
    budget: { target_id: id, used_chars: 0, budget_chars: 8000, over_budget: false },
  } as unknown as TargetInfo;
}

const TARGETS = [
  target('claude', ['claude-code', 'claude-desktop-code'], true),
  target('universal_agents', ['codex', 'cursor', 'gemini-cli', 'amp'], true),
  target('antigravity', ['antigravity-cli', 'antigravity-ide'], true),
  target('cursor', ['cursor'], false, ['universal_agents', 'claude']),
];

function local(o: Partial<IndependentSkillEntry>): IndependentSkillEntry {
  return {
    target_id: 'claude',
    target_label: 'Claude Code',
    slug: 'watch',
    display_name: 'watch',
    description: 'Watch a video',
    creator: 'You (Local)',
    declared_version: null,
    path: 'C:/home/.claude/skills/watch',
    content_hash: 'sha256:aaa',
    description_chars: 13,
    body_tokens_est: 100,
    risk_grade: 'clean',
    findings: [],
    modified_at: null,
    ...o,
  } as unknown as IndependentSkillEntry;
}

function plugin(o: Partial<PluginSkillEntry>): PluginSkillEntry {
  return {
    runtime: 'antigravity',
    plugin_id: 'watch',
    plugin_name: 'watch',
    plugin_version: '0.3.2',
    creator: 'You (Local)',
    enabled: true,
    skill_slug: 'watch',
    display_name: 'watch',
    description: 'Watch a video',
    description_chars: 13,
    body_tokens_est: 100,
    declared_version: '0.3.2',
    plugin_root: 'C:/agy/watch',
    skill_dir: 'C:/agy/watch/skills/watch',
    skill_md_path: 'C:/agy/watch/skills/watch/SKILL.md',
    content_hash: 'sha256:aaa',
    risk_grade: 'clean',
    findings_count: 0,
    findings: [],
    ...o,
  } as unknown as PluginSkillEntry;
}

function snapshot(independent: IndependentSkillEntry[], plugins: PluginSkillEntry[]): WorkbenchSnapshot {
  return {
    targets: TARGETS,
    independent: { skills: independent, skipped_invalid: [] },
    plugins: {
      skills: plugins,
      bundles: [],
      plugin_count: 0,
      enabled_skill_count: 0,
      total_description_chars: 0,
      scanned_sources: [],
      warnings: [],
    },
    groups: [],
    trigger_overlaps: [],
  } as unknown as WorkbenchSnapshot;
}

function mcp(o: Partial<McpServerEntry>): McpServerEntry {
  return {
    runtime: 'claude-desktop',
    runtime_label: 'Claude Desktop',
    scope: 'user',
    project_path: null,
    name: 'browser-use',
    transport: 'stdio',
    command: 'C:/bin/browser-use.exe',
    args: ['--cli-mcp'],
    url: null,
    env_keys: [],
    header_keys: [],
    enabled: true,
    command_found: null,
    version: null,
    source_file: 'claude_desktop_config.json',
    ...o,
  };
}

const servers = (list: McpServerEntry[]) => ({ servers: list, scanned_sources: [], warnings: [] });

test('maps harness and runtime ids onto agents', () => {
  assert.equal(agentIdOf('claude-desktop-code'), 'claude-code');
  assert.equal(agentIdOf('antigravity-cli'), 'antigravity');
  assert.equal(agentIdOf('claude-desktop'), 'claude-desktop');
});

test('a local skill shows its version label for every agent that reads its folder', () => {
  const [row] = normalizeWorkbenchRows(snapshot([local({ declared_version: '1.2.0' })], []));
  const cells = agentCellsForRow(row, TARGETS);
  assert.equal(cells['claude-code'].staticLabel, 'v1.2.0');
  assert.equal(cells['claude-code'].staticTone, 'local');
  // Cursor also reads ~/.claude/skills, so the copy is visible to it if Cursor is installed.
  assert.ok(cells.cursor);
});

test('agent columns come from an agent’s own folder or a real install, never a shared folder', () => {
  const rows = normalizeWorkbenchRows(snapshot([local({})], []));
  const agents = detectAgents(TARGETS, rows.map((r) => agentCellsForRow(r, TARGETS))).map((a) => a.id);
  assert.deepEqual(agents, ['claude-code', 'antigravity']);
  // Negative: ~/.agents/skills existing must not invent Codex, Cursor, Gemini CLI or Amp columns,
  // and a local copy readable by Cursor must not make Cursor appear.
  for (const absent of ['codex', 'cursor', 'gemini-cli', 'amp']) assert.ok(!agents.includes(absent));
  assert.equal(detectAgents(TARGETS, [], true).length, 9, 'showing all agents lists every known one');
});

test('disabled and built-in copies are labelled, and duplicates per agent are counted', () => {
  const [row] = normalizeWorkbenchRows(
    snapshot([], [plugin({ enabled: false }), plugin({ plugin_id: 'antigravity-builtin', plugin_name: 'antigravity-builtin' })]),
  );
  const cell = agentCellsForRow(row, TARGETS).antigravity;
  assert.equal(cell.staticLabel, 'built-in', 'an active copy wins the label over a disabled one');
  assert.equal(cell.count, 2);
});

test('MCP servers become one row per name, with launch differences flagged like a content diff', () => {
  const rows = mcpToUnifiedRows(
    servers([
      mcp({}),
      mcp({ runtime: 'antigravity-cli', runtime_label: 'Antigravity CLI', command: 'C:/py/Scripts/browser-use.exe' }),
      mcp({ name: 'powerpoint', runtime: 'claude-code', command: 'python', args: ['server.py'] }),
      mcp({ name: 'powerpoint', command: 'python', args: ['server.py'] }),
      mcp({ name: 'cua_repl', runtime: 'codex', enabled: false }),
    ]),
  );
  const bu = rows.find((r) => r.slug === 'browser-use')!;
  assert.equal(bu.kind, 'mcp');
  assert.equal(bu.originLabel, 'MCP server');
  assert.equal(bu.hasHashDivergence, true);
  assert.equal(bu.copyCount, 2);
  assert.deepEqual(Object.keys(agentCellsForRow(bu, TARGETS)).sort(), ['antigravity', 'claude-desktop']);
  assert.equal(rows.find((r) => r.slug === 'powerpoint')!.hasHashDivergence, false);
  assert.equal(agentCellsForRow(rows.find((r) => r.slug === 'cua_repl')!, TARGETS).codex.staticLabel, 'disabled');
});

test('MCP rows join grouping and custom groups; a skill and MCP server with one name stay separate', () => {
  const rows = [
    ...normalizeWorkbenchRows(snapshot([local({ slug: 'coom', display_name: 'coom' })], [])),
    ...mcpToUnifiedRows(servers([mcp({ name: 'coom' })]), [
      { item_key: 'mcp:coom', group_name: 'Coordination', color_key: null } as never,
    ]),
  ];
  assert.deepEqual(rows.filter((r) => r.slug === 'coom').map((r) => r.kind).sort(), ['local', 'mcp']);
  const byPlugin = groupUnifiedRows(rows, 'plugin').map((b) => b.label);
  assert.equal(byPlugin.at(-1), 'MCP servers', 'MCP servers get their own bucket, listed last');
  const mine = groupUnifiedRows(rows, 'custom');
  assert.ok(mine.find((b) => b.label === 'Coordination')?.rows.some((r) => r.kind === 'mcp'));
});

test('grouping by risk files MCP servers under "not scanned", never under a grade', () => {
  const rows = [
    ...normalizeWorkbenchRows(snapshot([local({})], [])),
    ...mcpToUnifiedRows(servers([mcp({})])),
  ];
  const buckets = groupUnifiedRows(rows, 'risk');
  assert.deepEqual(buckets.map((b) => b.label), ['clean', 'not scanned']);
  assert.ok(buckets[1].rows.every((r) => r.kind === 'mcp'));
  assert.ok(buckets[0].rows.every((r) => r.kind !== 'mcp'), 'no MCP row in the clean group');
});

test('column helpers: an agent’s own folder and every folder it reads', () => {
  assert.equal(agentHomeTarget(TARGETS, 'claude-code')?.def.id, 'claude');
  assert.equal(agentHomeTarget(TARGETS, 'codex'), null, 'Codex has no folder of its own');
  assert.deepEqual(agentFolders(TARGETS, 'cursor').sort(), ['~/claude/skills', '~/cursor/skills', '~/universal_agents/skills']);
});
