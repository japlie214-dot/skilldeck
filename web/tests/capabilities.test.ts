import assert from 'node:assert/strict';
import test from 'node:test';
import { agentIdOf, buildCapabilities, needsAttention } from '../src/api/capabilities.ts';
import type {
  IndependentSkillEntry,
  McpDiscoveryResult,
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

const mcpResult = (servers: McpServerEntry[]): McpDiscoveryResult => ({
  servers,
  scanned_sources: [],
  warnings: [],
});

test('maps harness and runtime ids onto agents', () => {
  assert.equal(agentIdOf('claude-desktop-code'), 'claude-code');
  assert.equal(agentIdOf('antigravity-cli'), 'antigravity');
  assert.equal(agentIdOf('claude-desktop'), 'claude-desktop');
});

test('a local skill is usable by the agents that read its folder; undetected agents get no column', () => {
  const m = buildCapabilities(snapshot([local({})], []), null);
  const row = m.rows.find((r) => r.name === 'watch')!;
  assert.deepEqual(row.cells, { 'claude-code': 'yes' });
  const ids = m.agents.map((a) => a.id);
  assert.ok(ids.includes('claude-code') && ids.includes('antigravity'));
  // Negative: the shared ~/.agents folder alone must not invent Cursor / Gemini CLI / Amp columns,
  // and Cursor (which also reads ~/.claude/skills) is not detected, so it gets no cell.
  for (const absent of ['cursor', 'gemini-cli', 'amp', 'codex', 'claude-desktop']) {
    assert.ok(!ids.includes(absent), `${absent} should not be a column`);
  }
  assert.equal(row.status, 'ok');
  assert.equal(needsAttention(row), false);
});

test('same skill across agents with different content is one row marked as differing', () => {
  const m = buildCapabilities(
    snapshot([local({})], [plugin({ content_hash: 'sha256:bbb' })]),
    null,
  );
  const rows = m.rows.filter((r) => r.kind === 'skill' && r.name === 'watch');
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0].cells, { 'claude-code': 'differs', antigravity: 'differs' });
  assert.equal(rows[0].status, 'drift');
});

test('a disabled plugin copy shows as off, and high risk is flagged', () => {
  const m = buildCapabilities(
    snapshot([], [plugin({ enabled: false, risk_grade: 'high', findings: [{ message: 'pipes curl into sh' }] as never })]),
    null,
  );
  const row = m.rows.find((r) => r.name === 'watch')!;
  assert.deepEqual(row.cells, { antigravity: 'off' });
  assert.equal(row.status, 'risk');
  assert.match(row.attention ?? '', /pipes curl into sh/);
});

test('MCP servers group by name across agents; different launch commands are flagged', () => {
  const m = buildCapabilities(
    snapshot([], []),
    mcpResult([
      mcp({}),
      mcp({ runtime: 'antigravity-cli', command: 'C:/py/Scripts/browser-use.exe' }),
      mcp({ name: 'powerpoint', runtime: 'claude-code', command: 'python', args: ['server.py'] }),
      mcp({ name: 'powerpoint', command: 'python', args: ['server.py'] }),
      mcp({ name: 'cua_repl', runtime: 'codex', enabled: false, command: 'x.exe', args: [] }),
    ]),
  );
  const bu = m.rows.find((r) => r.name === 'browser-use')!;
  assert.equal(bu.kind, 'mcp');
  assert.deepEqual(bu.cells, { 'claude-desktop': 'differs', antigravity: 'differs' });
  assert.equal(bu.status, 'drift');
  const pp = m.rows.find((r) => r.name === 'powerpoint')!;
  assert.deepEqual(pp.cells, { 'claude-code': 'yes', 'claude-desktop': 'yes' });
  assert.equal(pp.status, 'ok');
  const cua = m.rows.find((r) => r.name === 'cua_repl')!;
  assert.deepEqual(cua.cells, { codex: 'off' });
  // Agents seen only through MCP registrations still get a column.
  const ids = m.agents.map((a) => a.id);
  assert.ok(ids.includes('claude-desktop') && ids.includes('codex'));
});

test('an MCP server whose binary is gone is broken; a skill and MCP server with one name stay separate', () => {
  const m = buildCapabilities(
    snapshot([local({ slug: 'coom', display_name: 'coom' })], []),
    mcpResult([mcp({ name: 'coom', command_found: false })]),
  );
  const coom = m.rows.filter((r) => r.name === 'coom');
  assert.deepEqual(coom.map((r) => r.kind).sort(), ['mcp', 'skill']);
  assert.equal(coom.find((r) => r.kind === 'mcp')!.status, 'broken');
});
