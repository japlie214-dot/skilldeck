import assert from 'node:assert/strict';
import test from 'node:test';
import {
  groupUnifiedRows,
  normalizeWorkbenchRows,
} from '../src/api/grouping.ts';
import type {
  MatrixSkillRow,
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
    skill_dir: 'C:/plugins/antigravity/kanban',
    skill_md_path: 'C:/plugins/antigravity/kanban/SKILL.md',
    content_hash: 'sha256:aaaa1111',
    risk_grade: 'clean',
    findings_count: 0,
    findings: [],
    already_in_vault: false,
    vault_matches_hash: false,
    ...overrides,
  };
}

function makeSnapshot(opts: {
  vaultRows?: MatrixSkillRow[];
  pluginSkills?: PluginSkillEntry[];
  groups?: SkillGroupRecord[];
}): WorkbenchSnapshot {
  return {
    health: {
      version: '0.5.2',
      home: 'C:\\Users\\test\\.skilldeck',
      db_status: 'ok',
      quarantine_count: 0,
      skills_count: opts.vaultRows?.length ?? 0,
      bound_port: 3847,
    },
    matrix: {
      scope: 'global',
      project_id: null,
      targets: [],
      rows: opts.vaultRows ?? [],
      pending_count: 0,
      conflict_count: 0,
      trigger_overlaps: [],
    },
    adopt_scan: {
      ready: [],
      conflicts: [],
      total_unmanaged_instances: 0,
    },
    quarantine: [],
    plugins: {
      scanned_at: '2026-12-05T11:00:00Z',
      runtimes: [],
      skills: opts.pluginSkills ?? [],
    },
    projects: [],
    profiles: [],
    activity: [],
    groups: opts.groups ?? [],
    cached_at: '2026-12-05T11:00:00Z',
    refreshing: false,
    from_cache: true,
  };
}

test('merges multi-runtime plugins sharing both slug and creator while preserving target cells and divergence', () => {
  const snapshot = makeSnapshot({
    pluginSkills: [
      makePlugin({
        runtime: 'antigravity',
        plugin_id: 'kanban-board',
        creator: 'kanbanBoard',
        skill_slug: 'kanban',
        content_hash: 'sha256:71b13ef4',
        risk_grade: 'low',
        skill_dir: 'C:/agy/kanban',
      }),
      makePlugin({
        runtime: 'claude-desktop',
        plugin_id: 'kanban-board@My Uploads',
        creator: 'kanbanBoard',
        skill_slug: 'kanban',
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
        content_hash: 'sha256:ff5a15a0',
      }),
      makePlugin({
        runtime: 'claude-desktop',
        plugin_id: 'kanban-board@My Uploads',
        creator: 'kanbanBoard',
        skill_slug: 'project-identity',
        content_hash: 'sha256:ff5a15a0',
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

  // kanban (antigravity + claude-desktop) -> 1 row
  // project-identity (antigravity + claude-desktop) -> 1 row (same creator, different slug!)
  assert.equal(rows.length, 2);

  const kanban = rows.find((r) => r.slug === 'kanban');
  const identity = rows.find((r) => r.slug === 'project-identity');
  assert.ok(kanban, 'expected merged kanban row');
  assert.ok(identity, 'expected separate project-identity row');

  assert.equal(kanban.copyCount, 2);
  assert.equal(kanban.hasHashDivergence, true);
  assert.equal(kanban.riskGrade, 'medium');
  assert.equal(kanban.findings.length, 1);
  assert.equal(kanban.runtimeLabel, 'Antigravity, Claude Desktop');
  assert.equal(kanban.targetCells.antigravity?.staticLabel, 'plugin');
  assert.equal(kanban.targetCells.claude?.staticLabel, 'plugin');
  assert.equal(kanban.pluginEntries.length, 2);
  assert.equal(kanban.customGroup, 'Workflows');
  assert.equal(kanban.customColorHex, '#10b981');

  assert.equal(identity.copyCount, 2);
  assert.equal(identity.hasHashDivergence, false);
});

test('keeps rows with same slug but different creator separate (negative collision test)', () => {
  const vaultWatch: MatrixSkillRow = {
    skill: {
      slug: 'watch',
      display_name: 'watch',
      description: 'Watch a video',
      description_chars: 13,
      body_tokens_est: 900,
      frontmatter_json: '{}',
      has_scripts: true,
      has_openai_yaml: false,
      source_type: 'local',
      source_locator: null,
      source_url: null,
      source_ref: null,
      source_commit: null,
      source_skill_path: null,
      vault_hash: 'sha256:8e91122f',
      lint_status: 'clean',
      risk_grade: 'high',
      created_at: '2026-12-05T10:00:00Z',
      updated_at: '2026-12-05T10:00:00Z',
    },
    creator: 'You (Local)',
    projections: {
      antigravity: {
        id: 'p1',
        skill_slug: 'watch',
        target_id: 'antigravity',
        scope: 'global',
        project_id: null,
        enabled: true,
        sync_mode: 'copy',
        git_exclude: false,
        last_synced_hash: 'sha256:8e91122f',
        live_hash: 'sha256:8e91122f',
        drift_state: 'synced',
        last_synced_at: '2026-12-05T10:00:00Z',
      },
    },
    overlap_warnings: [],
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
      vaultRows: [vaultWatch],
      pluginSkills: [pluginWatch],
    }),
  );

  assert.equal(rows.length, 2);
  assert.deepEqual(
    rows.map((r) => ({ slug: r.slug, creator: r.creator, kind: r.kind })),
    [
      { slug: 'watch', creator: 'You (Local)', kind: 'vault' },
      { slug: 'watch', creator: 'Bradley Bonanno', kind: 'plugin' },
    ],
  );
});

test('merges Vault + Plugin when both slug and normalized creator match and preserves interactive cells', () => {
  const vaultDeck: MatrixSkillRow = {
    skill: {
      slug: 'deck',
      display_name: 'deck',
      description: 'Slide deck builder',
      description_chars: 18,
      body_tokens_est: 400,
      frontmatter_json: '{}',
      has_scripts: false,
      has_openai_yaml: false,
      source_type: 'local',
      source_locator: null,
      source_url: null,
      source_ref: null,
      source_commit: null,
      source_skill_path: null,
      vault_hash: 'sha256:11112222',
      lint_status: 'clean',
      risk_grade: 'clean',
      created_at: '2026-12-05T10:00:00Z',
      updated_at: '2026-12-05T10:00:00Z',
    },
    creator: 'Alice',
    projections: {
      claude: {
        id: 'p-claude',
        skill_slug: 'deck',
        target_id: 'claude',
        scope: 'global',
        project_id: null,
        enabled: true,
        sync_mode: 'copy',
        git_exclude: false,
        last_synced_hash: 'sha256:11112222',
        live_hash: 'sha256:11112222',
        drift_state: 'synced',
        last_synced_at: '2026-12-05T10:00:00Z',
      },
    },
    overlap_warnings: [],
  };

  const pluginDeck = makePlugin({
    runtime: 'claude-desktop',
    plugin_id: 'deckanim',
    creator: ' alice ',
    skill_slug: 'deck',
    content_hash: 'sha256:11112222',
    vault_matches_hash: true,
    already_in_vault: true,
  });

  const rows = normalizeWorkbenchRows(
    makeSnapshot({
      vaultRows: [vaultDeck],
      pluginSkills: [pluginDeck],
    }),
  );

  assert.equal(rows.length, 1);
  const [merged] = rows;
  assert.equal(merged.itemKey, 'vault:deck');
  assert.equal(merged.originLabel, 'In Vault + Plugin');
  assert.equal(merged.targetCells.claude.interactive, true);
  assert.equal(merged.targetCells.claude.coLocatedLabel, 'plugin');
  assert.equal(merged.copyCount, 2);
  assert.equal(merged.hasHashDivergence, false);

  const buckets = groupUnifiedRows(rows, 'runtime');
  assert.equal(buckets[0]?.label, 'Managed Vault, Claude Desktop');
});
