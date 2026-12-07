import assert from 'node:assert/strict';
import test from 'node:test';
import {
  groupUnifiedRows,
  normalizeWorkbenchRows,
} from '../src/api/grouping.ts';
import type {
  IndependentSkillEntry,
  PluginBundleEntry,
  PluginSkillEntry,
  SkillGroupRecord,
  WorkbenchSnapshot,
} from '../src/api/types.ts';

function makePlugin(overrides: Partial<PluginSkillEntry>): PluginSkillEntry {
  return {
    runtime: 'antigravity',
    plugin_id: 'kanban-board',
    plugin_name: 'kanban-board',
    plugin_version: '1.0.0',
    creator: 'kanbanBoard',
    enabled: true,
    skill_slug: 'kanban',
    display_name: 'Kanban',
    description: 'Central Kanban workflow',
    description_chars: 24,
    body_tokens_est: 200,
    declared_version: '1.0.0',
    plugin_root: 'C:/plugins/antigravity/kanban-board',
    skill_dir: 'C:/plugins/antigravity/kanban-board/skills/kanban',
    skill_md_path: 'C:/plugins/antigravity/kanban-board/skills/kanban/SKILL.md',
    content_hash: 'sha256:aaaa1111',
    risk_grade: 'clean',
    findings_count: 0,
    findings: [],
    ...overrides,
  };
}

function makeSnapshot(opts: {
  independentSkills?: IndependentSkillEntry[];
  pluginSkills?: PluginSkillEntry[];
  bundles?: PluginBundleEntry[];
  groups?: SkillGroupRecord[];
}): WorkbenchSnapshot {
  return {
    health: {
      version: '0.6.0',
      home: 'C:\\Users\\test\\.skilldeck',
      db_status: 'ok',
      quarantine_count: 0,
      legacy_vault_present: false,
      bound_port: 3847,
    },
    scope: 'global',
    project_id: null,
    targets: [],
    independent: {
      skills: opts.independentSkills ?? [],
      skipped_invalid: [],
    },
    quarantine: [],
    plugins: {
      skills: opts.pluginSkills ?? [],
      bundles: opts.bundles ?? [],
      plugin_count: opts.bundles?.length ?? 0,
      enabled_skill_count: opts.pluginSkills?.filter((p) => p.enabled).length ?? 0,
      total_description_chars: 0,
      scanned_sources: [],
      warnings: [],
    },
    projects: [],
    groups: opts.groups ?? [],
    trigger_overlaps: [],
    scan_runs: [],
    tool_versions: [],
    llm_config: {
      mode: 'off',
      cli_harness: 'cc',
      api_provider: 'openai_compatible',
      model: null,
      reasoning_effort: 'medium',
    },
    cached_at: '2026-12-05T11:00:00Z',
    refreshing: false,
    from_cache: true,
    refresh_error: null,
  };
}

test('merges multi-runtime plugins sharing both slug and creator while classifying Version Drift vs Content Diff', () => {
  const bundles: PluginBundleEntry[] = [
    {
      key: 'antigravity:kanban-board',
      runtime: 'antigravity',
      plugin_id: 'kanban-board',
      plugin_name: 'kanban-board',
      version: '1.0.3',
      creator: 'kanbanBoard',
      marketplace: 'local',
      repository: null,
      license: 'MIT',
      compatibility: null,
      enabled: true,
      root_path: 'C:/agy/kanban-board',
      content_hash: 'sha256:bundle1',
      component_counts: { skills: 2, hooks: 1, mcp_servers: 1, agents: 1, scripts: 0 },
      assets: ['skills/kanban/SKILL.md', 'hooks/hooks.json', '.mcp.json'],
      modified_at: null,
    },
  ];

  const snapshot = makeSnapshot({
    bundles,
    pluginSkills: [
      makePlugin({
        runtime: 'antigravity',
        plugin_id: 'kanban-board',
        creator: 'kanbanBoard',
        skill_slug: 'kanban',
        declared_version: '1.0.3',
        plugin_version: '1.0.3',
        content_hash: 'sha256:71b13ef4',
        risk_grade: 'low',
        skill_dir: 'C:/agy/kanban',
      }),
      makePlugin({
        runtime: 'claude-desktop',
        plugin_id: 'kanban-board@My Uploads',
        creator: 'kanbanBoard',
        skill_slug: 'kanban',
        declared_version: '1.0.1',
        plugin_version: '1.0.1',
        content_hash: 'sha256:95eca8f2',
        risk_grade: 'medium',
        findings_count: 1,
        findings: [
          {
            rule_id: 'SHELL_HINT',
            scope: 'prose',
            severity: 'medium',
            rel_path: 'SKILL.md',
            line: 12,
            snippet: 'curl',
            message: 'HTTP mention',
            fingerprint: 'fp1',
            suppressed: false,
            suppression_reason: null,
          },
        ],
        skill_dir: 'C:/claude/kanban',
      }),
      makePlugin({
        runtime: 'antigravity',
        plugin_id: 'kanban-board',
        creator: 'kanbanBoard',
        skill_slug: 'project-identity',
        declared_version: '1.0.3',
        content_hash: 'sha256:aaaabbbb',
      }),
      makePlugin({
        runtime: 'claude-desktop',
        plugin_id: 'kanban-board@My Uploads',
        creator: 'kanbanBoard',
        skill_slug: 'project-identity',
        declared_version: '1.0.3',
        content_hash: 'sha256:ccccdddd',
      }),
    ],
    groups: [
      {
        item_key: 'plugin:antigravity:kanban-board:kanban',
        group_name: 'Workflows',
        color_key: '#10b981',
        updated_at: '2026-12-05T11:00:00Z',
      },
    ],
  });

  const rows = normalizeWorkbenchRows(snapshot);
  assert.equal(rows.length, 2);

  const kanban = rows.find((r) => r.slug === 'kanban');
  const identity = rows.find((r) => r.slug === 'project-identity');
  assert.ok(kanban);
  assert.ok(identity);

  assert.equal(kanban.copyCount, 2);
  assert.equal(kanban.hasVersionDrift, true);
  assert.equal(kanban.hasHashDivergence, false); // different declared version classifies as Version Drift
  assert.equal(kanban.riskGrade, 'medium');
  assert.equal(kanban.runtimeLabel, 'Antigravity, Claude Desktop');
  assert.equal(kanban.targetCells.antigravity?.staticLabel, 'v1.0.3');
  assert.equal(kanban.targetCells.claude?.staticLabel, 'v1.0.1');
  assert.equal(kanban.customGroup, 'Workflows');

  // Same declared version (1.0.3), different SHA-256 -> Content Diff
  assert.equal(identity.copyCount, 2);
  assert.equal(identity.hasVersionDrift, false);
  assert.equal(identity.hasHashDivergence, true);

  // Group by Plugin mode carries pluginBundle metadata on bucket
  const pluginBuckets = groupUnifiedRows(rows, 'plugin');
  assert.equal(pluginBuckets.length, 1);
  assert.equal(pluginBuckets[0]?.label, 'kanban-board');
  assert.equal(pluginBuckets[0]?.pluginBundle?.component_counts.mcp_servers, 1);
});

test('keeps rows with same slug but different creator separate (negative collision test)', () => {
  const localWatch: IndependentSkillEntry = {
    target_id: 'antigravity',
    target_label: 'Antigravity',
    harnesses: ['antigravity-cli'],
    scope: 'global',
    project_id: null,
    folder_name: 'watch',
    slug: 'watch',
    display_name: 'watch',
    description: 'Watch a video',
    description_chars: 13,
    body_tokens_est: 900,
    creator: 'You (Local)',
    declared_version: '0.3.2',
    modified_at: null,
    path: 'C:/agy/skills/watch',
    content_hash: 'sha256:8e91122f',
    risk_grade: 'high',
    findings_count: 0,
    findings: [],
    warnings: [],
  };

  const pluginWatch = makePlugin({
    runtime: 'claude-code',
    plugin_id: 'watch@claude-video',
    plugin_name: 'watch',
    creator: 'Bradley Bonanno',
    skill_slug: 'watch',
    content_hash: 'sha256:746eae9a',
  });

  const rows = normalizeWorkbenchRows(
    makeSnapshot({
      independentSkills: [localWatch],
      pluginSkills: [pluginWatch],
    }),
  );

  assert.equal(rows.length, 2);
  assert.deepEqual(
    rows.map((r) => ({ slug: r.slug, creator: r.creator, kind: r.kind })),
    [
      { slug: 'watch', creator: 'Bradley Bonanno', kind: 'plugin' },
      { slug: 'watch', creator: 'You (Local)', kind: 'local' },
    ],
  );
});

test('sorts rows and group buckets alphabetically (case-insensitive) across modes', () => {
  const rows = normalizeWorkbenchRows(
    makeSnapshot({
      pluginSkills: [
        makePlugin({ plugin_id: 'zebra', plugin_name: 'zebra', skill_slug: 'z-skill', creator: 'Zed' }),
        makePlugin({ plugin_id: 'alpha', plugin_name: 'alpha', skill_slug: 'Alpha-skill', creator: 'Amy' }),
        makePlugin({ plugin_id: 'alpha', plugin_name: 'alpha', skill_slug: 'beta-skill', creator: 'Amy' }),
      ],
    }),
  );

  assert.deepEqual(
    rows.map((r) => r.slug),
    ['Alpha-skill', 'beta-skill', 'z-skill'],
  );

  const byPlugin = groupUnifiedRows(rows, 'plugin');
  assert.deepEqual(
    byPlugin.map((b) => b.label),
    ['alpha', 'zebra'],
  );
  assert.deepEqual(
    byPlugin[0].rows.map((r) => r.slug),
    ['Alpha-skill', 'beta-skill'],
  );
});
