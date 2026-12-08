import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DESKTOP_CODE_TAB,
  agentCellsForRow,
  agentFolders,
  agentHomeTarget,
  agentIdOf,
  detectAgents,
  withMcpStatus,
} from '../src/api/capabilities.ts';
import { groupUnifiedRows, mcpToUnifiedRows, normalizeWorkbenchRows } from '../src/api/grouping.ts';
import {
  checkedAgo,
  marketplaceAddSupport,
  marketplaceSummary,
  planMarketplaceUpdate,
  rowUpdates,
  updateCommandText,
  updateReach,
} from '../src/api/marketplaceUpdates.ts';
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
  target('universal_agents', ['codex', 'cursor', 'amp'], true),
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
  assert.equal(detectAgents(TARGETS, [], true).length, 8, 'showing all agents lists every known one');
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

const unslop = (o: Partial<PluginSkillEntry> = {}) =>
  plugin({
    runtime: 'claude-code',
    plugin_id: 'unslop@heydamir',
    plugin_name: 'unslop',
    marketplace: 'heydamir',
    skill_slug: 'unslop',
    display_name: 'unslop',
    plugin_version: '620163eedb35',
    declared_version: null,
    creator: 'heydamir',
    ...o,
  });

test('grouping by marketplace: real marketplaces first, then plugins without one, built-in, independent, MCP', () => {
  const rows = [
    ...normalizeWorkbenchRows(
      snapshot(
        [local({ slug: 'mine', display_name: 'mine' })],
        [unslop(), plugin({ plugin_id: 'antigravity-builtin', plugin_name: 'antigravity-builtin', skill_slug: 'agy', display_name: 'agy' }),
         plugin({ plugin_id: 'loose', plugin_name: 'loose', skill_slug: 'loose', display_name: 'loose', runtime: 'codex' })],
      ),
    ),
    ...mcpToUnifiedRows(servers([mcp({})])),
  ];
  const labels = groupUnifiedRows(rows, 'marketplace').map((b) => b.label);
  assert.deepEqual(labels, ['heydamir', 'Plugins without a marketplace', 'Built-in', 'Independent Skills', 'MCP servers']);
  assert.equal(rows.find((r) => r.slug === 'unslop')!.marketplace, 'heydamir');
  assert.equal(rows.find((r) => r.slug === 'mine')!.marketplace, null, 'a local skill has no marketplace');
});

test('a row picks up its plugin update only from the matching agent and marketplace', () => {
  const [row] = normalizeWorkbenchRows(snapshot([], [unslop()]));
  const status = (harness: string, name: string, available: boolean | null) => ({
    marketplaces: [{
      harness_id: harness, name, source_url: 'https://github.com/heydamir/unslop.git', source_kind: 'git',
      catalog_behind: false, note: null, update_available: !!available,
      plugins: [{ plugin_id: 'unslop@heydamir', scope: 'user', installed_version: '620163eedb35',
        latest_version: '8091f22aaaaa', update_available: available, note: null }],
    }],
    remote_checked_at: null, remote_checked_now: false, warnings: [],
  });
  const ups = rowUpdates(row, status('claude-code', 'heydamir', true));
  assert.equal(ups.length, 1);
  assert.equal(ups[0].plugin.update_available, true);
  // Negative: the same marketplace name under another agent, or another name, never matches.
  assert.equal(rowUpdates(row, status('codex', 'heydamir', true)).length, 0);
  assert.equal(rowUpdates(row, status('claude-code', 'other', true)).length, 0);
  assert.equal(rowUpdates(row, null).length, 0);
});

test('checkedAgo reads as a short age', () => {
  const now = Date.parse('2026-12-08T12:00:00Z');
  assert.equal(checkedAgo('2026-12-08T11:59:40Z', now), 'just now');
  assert.equal(checkedAgo('2026-12-08T09:00:00Z', now), '3h ago');
  assert.equal(checkedAgo(null, now), null);
});

test('a marketplace reads "Up to date" only when the catalog and every plugin were confirmed', () => {
  const m = (o: object) => ({
    harness_id: 'claude-code', name: 'mp', source_url: '', source_kind: 'git', catalog_behind: false,
    note: null, update_available: false,
    plugins: [{ plugin_id: 'a@mp', scope: 'user', installed_version: '1', latest_version: '1', update_available: false, note: null }],
    ...o,
  });
  assert.deepEqual(marketplaceSummary(m({})), { text: 'Up to date', tone: 'ok' });
  // Negatives: an unchecked remote, an unknown plugin, or no evidence at all never read as up to date.
  assert.equal(marketplaceSummary(m({ catalog_behind: null })).tone, 'unknown');
  assert.equal(marketplaceSummary(m({ catalog_behind: null, note: 'Not compared with its remote yet. Use Check now.' })).text,
    'Not compared with its remote yet. Use Check now.');
  const unknownPlugin = m({ plugins: [{ plugin_id: 'b@mp', scope: 'user', installed_version: null, latest_version: null,
    update_available: null, note: "The installed commit isn't in the catalog clone; update the catalog to compare." }] });
  assert.equal(marketplaceSummary(unknownPlugin).tone, 'unknown');
  assert.match(marketplaceSummary(unknownPlugin).text, /isn't in the catalog clone/);
  assert.equal(marketplaceSummary(m({ catalog_behind: true })).text, 'Catalog has new commits');
  assert.equal(marketplaceSummary(m({ source_kind: 'directory', catalog_behind: null, note: 'Local folder; it is always current.' })).tone, 'ok');
});

test("Claude Desktop shows what its Code tab gets from ~/.claude, without proving Desktop is installed", () => {
  const rows = normalizeWorkbenchRows(snapshot([], [unslop()]));
  const cells = agentCellsForRow(rows[0], TARGETS);
  assert.equal(cells['claude-code'].staticLabel, 'v620163eedb35');
  assert.equal(cells['claude-desktop'].staticLabel, 'v620163eedb35');
  assert.equal(cells['claude-desktop'].via, DESKTOP_CODE_TAB);
  assert.equal(cells['claude-code'].via, undefined, 'Claude Code has its own install');
  // A local skill in ~/.claude/skills reaches the Code tab as well.
  const [loc] = normalizeWorkbenchRows(snapshot([local({})], []));
  assert.equal(agentCellsForRow(loc, TARGETS)['claude-desktop'].via, DESKTOP_CODE_TAB);
  // Negative: Code-tab cells alone never add a Claude Desktop column.
  const TARGETS_CODE_TAB = [target('claude', ['claude-code', 'claude-desktop-code'], true)];
  const agents = detectAgents(TARGETS_CODE_TAB, rows.map((r) => agentCellsForRow(r, TARGETS_CODE_TAB))).map((a) => a.id);
  assert.deepEqual(agents, ['claude-code']);
  // Desktop's own copy wins over the Code tab view.
  const both = normalizeWorkbenchRows(snapshot([], [unslop(), unslop({ runtime: 'claude-desktop', plugin_id: 'unslop@up' })]));
  const d = agentCellsForRow(both[0], TARGETS)['claude-desktop'];
  assert.equal(d.via, undefined);
  assert.equal(d.count, 1, "the Code-tab view is not a second Desktop copy");
  // Negative: two Claude Code copies don't show as x2 on Desktop; the duplicate shows under Claude Code.
  const twoCc = normalizeWorkbenchRows(snapshot([local({ slug: 'unslop', display_name: 'unslop', creator: 'heydamir' })], [unslop()]));
  const cc2 = agentCellsForRow(twoCc[0], TARGETS);
  assert.equal(cc2['claude-code'].count, 2);
  assert.equal(cc2['claude-desktop'].count, 1);
  assert.equal(cc2['claude-desktop'].via, DESKTOP_CODE_TAB);
});

test('an update says which agents it reaches and which copies it leaves alone', () => {
  const [row] = normalizeWorkbenchRows(
    snapshot([local({ slug: 'unslop', display_name: 'unslop', target_id: 'antigravity', target_label: 'Antigravity', creator: 'heydamir' })], [unslop()]),
  );
  const m = {
    harness_id: 'claude-code', name: 'heydamir', source_url: '', source_kind: 'git', catalog_behind: false, note: null,
    update_available: true,
    plugins: [{ plugin_id: 'unslop@heydamir', scope: 'user', installed_version: '620163eedb35', latest_version: '8091f22aaf30', update_available: true, note: null }],
  };
  const [u] = rowUpdates(row, { marketplaces: [m], remote_checked_at: null, remote_checked_now: false, warnings: [] });
  const reach = updateReach(row, u);
  assert.deepEqual(reach.reaches, ['Claude Code', "Claude Desktop's Code tab"]);
  assert.equal(reach.untouched.length, 1, 'the Antigravity copy is separate');
  assert.deepEqual(reach.untouched, ['Antigravity']);
  // Another Claude Code plugin with the same skill is named as that plugin, never as "Claude Code".
  const [row2] = normalizeWorkbenchRows(snapshot([], [unslop(), unslop({ plugin_id: 'unslop@fork', marketplace: 'fork' })]));
  const [u2] = rowUpdates(row2, { marketplaces: [m], remote_checked_at: null, remote_checked_now: false, warnings: [] });
  assert.deepEqual(updateReach(row2, u2).untouched, ['the unslop@fork plugin']);
});

const mpStatus = (o: object) => ({
  harness_id: 'claude-code', name: 'mp', source_url: '', source_kind: 'git', catalog_behind: false, note: null,
  update_available: false, plugins: [] as never[], ...o,
});
const plug = (id: string, available: boolean | null) => ({
  plugin_id: id, scope: 'user', installed_version: '1', latest_version: '2', update_available: available, note: null,
});

test('updating a marketplace runs each plugin with an update, or just the catalog, through the right CLI', () => {
  assert.deepEqual(planMarketplaceUpdate(mpStatus({ plugins: [plug('a@mp', true), plug('b@mp', false)] })), [
    { harness_id: 'claude-code', marketplace: 'mp', plugin: 'a@mp', scope: 'user' },
  ]);
  assert.deepEqual(planMarketplaceUpdate(mpStatus({ harness_id: 'codex' })), [
    { harness_id: 'codex', marketplace: 'mp', plugin: null, scope: 'user' },
  ]);
  // Antigravity refreshes its built-in catalogs itself: only plugin steps, with its CLI's harness id.
  assert.deepEqual(planMarketplaceUpdate(mpStatus({ harness_id: 'antigravity' })), []);
  assert.equal(planMarketplaceUpdate(mpStatus({ harness_id: 'antigravity', plugins: [plug('x@official', true)] }))[0].harness_id, 'antigravity-cli');
  assert.match(updateCommandText('codex', 'pony', 'pony@pony'), /codex plugin marketplace upgrade pony, then codex plugin add pony@pony/);
  // Negative: nothing to refresh for local folders or catalogs that ship with the agent.
  assert.deepEqual(planMarketplaceUpdate(mpStatus({ source_kind: 'directory', catalog_behind: null })), []);
  assert.deepEqual(planMarketplaceUpdate(mpStatus({ harness_id: 'codex', source_kind: 'local', catalog_behind: null })), []);
});

test('only agents with a verified command can add a marketplace; the rest say why', () => {
  assert.ok(marketplaceAddSupport('claude-code').ok);
  assert.ok(marketplaceAddSupport('codex').ok);
  for (const h of ['antigravity-cli', 'github-copilot', 'gemini-cli']) {
    const r = marketplaceAddSupport(h);
    assert.equal(r.ok, false, h);
    assert.ok(r.reason && r.reason.length > 10, h);
  }
});

test('Antigravity plugins (no recorded marketplace) match their catalog by name; Codex rows need their own marketplace', () => {
  const [agy] = normalizeWorkbenchRows(snapshot([], [plugin({ plugin_id: 'kanban', plugin_name: 'kanban', skill_slug: 'kb', display_name: 'kb', marketplace: null })]));
  const res = { marketplaces: [mpStatus({ harness_id: 'antigravity', name: 'official', plugins: [plug('kanban@official', true)] })],
    remote_checked_at: null, remote_checked_now: false, warnings: [] };
  assert.equal(rowUpdates(agy, res).length, 1);
  const [cx] = normalizeWorkbenchRows(snapshot([], [plugin({ runtime: 'codex', plugin_id: 'pony@pony', plugin_name: 'pony', marketplace: 'pony', skill_slug: 'p', display_name: 'p' })]));
  assert.equal(rowUpdates(cx, { ...res, marketplaces: [mpStatus({ harness_id: 'codex', name: 'pony', plugins: [plug('pony@pony', true)] })] }).length, 1);
  // Negative: a Codex row never matches another marketplace by name alone.
  assert.equal(rowUpdates(cx, { ...res, marketplaces: [mpStatus({ harness_id: 'codex', name: 'other', plugins: [plug('pony@other', true)] })] }).length, 0);
});

test('a scanned source is described by what it is, and MCP add is offered only where verified', async () => {
  const { describeScannedSource, mcpAddSupport } = await import('../src/api/marketplaceUpdates.ts');
  const lines = describeScannedSource({
    kinds: ['marketplace', 'mcp_server', 'skills'],
    marketplace_name: 'heydamir',
    marketplace_plugins: ['unslop'],
    skills: ['skills/a', 'skills/b'],
    mcp: { name: 'browser-use', command: 'uvx', args: ['browser-use', '--cli-mcp'], remote_url: null, blocked: null },
  });
  assert.deepEqual(
    lines.map((l) => `${l.label}: ${l.detail}`),
    ['Marketplace: heydamir · 1 plugin', 'MCP server: browser-use → uvx browser-use --cli-mcp', 'Skills: 2 skills'],
  );
  // A blocked server says why instead of showing a command.
  const blocked = describeScannedSource({
    kinds: ['mcp_server'], marketplace_name: null, marketplace_plugins: [], skills: [],
    mcp: { name: 'x', command: null, args: [], remote_url: null, blocked: 'server.json needs an argument you have to fill in.' },
  });
  assert.equal(blocked[0].detail, 'server.json needs an argument you have to fill in.');
  // Nothing recognisable → nothing offered.
  assert.deepEqual(describeScannedSource({ kinds: [], marketplace_name: null, marketplace_plugins: [], skills: [], mcp: null }), []);
  assert.equal(mcpAddSupport('claude-code').ok, true);
  assert.equal(mcpAddSupport('codex').ok, true);
  assert.equal(mcpAddSupport('antigravity-cli').ok, false);
  assert.equal(mcpAddSupport('cursor').ok, false);
});

test("MCP cells show the installed version, won't start, or latest for uvx/npx", () => {
  const base = {
    runtime_label: 'x', scope: 'user', project_path: null, transport: 'stdio', url: null,
    env_keys: [], header_keys: [], enabled: true, command_found: true, version: null, source_file: 'c.json',
  };
  const mcp = {
    servers: [
      { ...base, runtime: 'claude-code', name: 'browser-use', command: 'C:/py/Scripts/browser-use.exe', args: ['--cli-mcp'] },
      { ...base, runtime: 'claude-desktop', name: 'browser-use', command: 'C:/u/.local/bin/browser-use.exe', args: ['--cli-mcp'] },
      { ...base, runtime: 'codex', name: 'browser-use', command: 'C:/old/Scripts/browser-use.exe', args: ['--cli-mcp'] },
      { ...base, runtime: 'claude-code', name: 'fetch', command: 'uvx', args: ['mcp-server-fetch'] },
      { ...base, runtime: 'codex', name: 'calc', command: 'node', args: ['server.mjs'] },
    ],
    scanned_sources: [],
    warnings: [],
  };
  const st = (runtime: string, name: string, over: Record<string, unknown>) => ({
    runtime, name, scope: 'user', installer: 'pip', package: null, installed_version: null, latest_version: null,
    update_available: null, health: 'not_checked', health_detail: null, upgrade_command: null, note: null, ...over,
  });
  const updates = {
    servers: [
      st('claude-code', 'browser-use', { installed_version: '1.0.9', latest_version: '1.1.0', update_available: true, health: 'starts', upgrade_command: 'python -m pip install --upgrade browser-use' }),
      st('claude-desktop', 'browser-use', { installer: 'orphan', note: 'browser-use.exe is in a tool folder, but no uv tool lists it any more.' }),
      st('codex', 'browser-use', { installed_version: '0.8', health: 'fails', health_detail: "ModuleNotFoundError: No module named 'pkg_resources'" }),
      st('claude-code', 'fetch', { installer: 'uvx', update_available: false }),
      st('codex', 'calc', { installer: 'script', note: "Runs server.mjs with node; there's no package to check." }),
    ],
    checked_at: null, checked_now: true, warnings: [],
  };
  const rows = mcpToUnifiedRows(withMcpStatus(mcp, updates));
  const bu = rows.find((r) => r.slug === 'browser-use')!;
  const cells = agentCellsForRow(bu, []);
  assert.equal(cells['claude-code'].staticLabel, 'v1.0.9');
  assert.equal(cells['claude-code'].note, '1.1.0 is out.');
  assert.equal(cells['claude-desktop'].staticLabel, 'orphaned');
  assert.equal(cells['claude-desktop'].staticTone, 'broken');
  assert.match(cells['claude-desktop'].note ?? '', /no uv tool lists it/);
  assert.equal(cells['codex'].staticLabel, "won't start");
  assert.equal(cells['codex'].staticTone, 'broken');
  assert.match(cells['codex'].note ?? '', /pkg_resources/);
  assert.equal(bu.hasHashDivergence, true, 'different binaries still show Launch differs');
  assert.equal(agentCellsForRow(rows.find((r) => r.slug === 'fetch')!, [])['claude-code'].staticLabel, 'latest');
  const calc = agentCellsForRow(rows.find((r) => r.slug === 'calc')!, [])['codex'];
  assert.equal(calc.staticLabel, 'stdio', 'no version is invented for a script');
  // Without an update check, nothing changes.
  assert.equal(withMcpStatus(mcp, null), mcp);
});
