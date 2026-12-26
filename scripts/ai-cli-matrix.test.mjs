// HS2-4PJNHM: the pure halves of the opt-in AI CLI matrix runner. Synthetic data only.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

import {
  SCHEMA,
  TOOLS,
  failures,
  finalize,
  mergeLive,
  parseArgs,
  redact,
  renderMarkdown,
  setupStatus,
  summarizeCatalog,
  summarizeInventory,
} from './ai-cli-matrix.mjs';

const inventory = [
  {
    tool: 'codex',
    launch_status: 'no_evidence',
    next_action: 'Installed codex 9.9.9 marks --config used by launch_effort as deprecated.',
    executables: [{ program: 'codex', path: '/synthetic/home/bin/codex', probe: 'observed', version: '9.9.9' }],
    declared_flags: [
      { capability: 'launch', status: 'documented' },
      { capability: 'launch_effort', status: 'deprecated', flagged: ['--config'] },
    ],
  },
  {
    tool: 'antigravity',
    launch_status: 'no_evidence',
    executables: [{ program: 'agy', path: '/synthetic/home/bin/agy', probe: 'observed', version: '1.0.0' }],
    declared_flags: [
      { capability: 'drive_resume', status: 'undocumented', flagged: ['--conversation'] },
      { capability: 'drive', status: 'help_unavailable' },
    ],
  },
  {
    tool: 'opencode',
    launch_status: 'version_unavailable',
    executables: [{ program: 'opencode', path: null, probe: 'missing' }],
    declared_flags: [],
  },
  {
    tool: 'claude',
    launch_status: 'version_unavailable',
    executables: [{ program: 'claude', path: '/x', probe: 'failed', exit_code: 3 }],
  },
];

test('hs2_4pjnhm parses tools, flags and formats and rejects unknown input', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseArgs([]).tools, TOOLS);
  const options = parseArgs([
    '--tool',
    'codex',
    '--tool',
    'codex',
    '--tool',
    'claude',
    '--live',
    '--format',
    'json',
    '--out',
    'r.json',
    '--skip-setup',
    '--python',
    'py',
    '--hotsheet-cli',
    'cli',
  ]);
  assert.deepEqual(options, {
    tools: ['codex', 'claude'],
    live: true,
    hotsheetCli: 'cli',
    python: 'py',
    skipSetup: true,
    format: 'json',
    out: 'r.json',
  });
  assert.equal(parseArgs([]).live, false, 'credential-dependent rows are opt-in');
  for (const bad of [['--tool', 'gemini'], ['--tool'], ['--format', 'xml'], ['--out', '--live'], ['--everything']]) {
    assert.throws(() => parseArgs(bad), Error, bad.join(' '));
  }
});

test('hs2_4pjnhm summarizes version and declared-flag rows', ROOT_TEST_OPTIONS, () => {
  const matrix = summarizeInventory(inventory);
  assert.deepEqual(matrix.codex.capabilities.version, { status: 'passed', launch_status: 'no_evidence' });
  assert.deepEqual(matrix.codex.capabilities.declared_flags, {
    status: 'warning',
    checked: ['launch', 'launch_effort'],
    flagged: [{ capability: 'launch_effort', status: 'deprecated', words: ['--config'] }],
  });
  assert.equal(matrix.antigravity.capabilities.declared_flags.status, 'failed');
  assert.deepEqual(
    matrix.antigravity.capabilities.declared_flags.flagged.map((flag) => flag.capability),
    ['drive_resume', 'drive'],
  );
  assert.deepEqual(matrix.opencode.capabilities, { version: { status: 'not_installed', probe: 'missing' } });
  assert.equal(matrix.opencode.nativePath, null);
  assert.deepEqual(matrix.claude.capabilities.version, { status: 'failed', probe: 'failed' });
  assert.equal(matrix.claude.version, null);
  assert.throws(() => summarizeInventory({}), /not an array/);
});

test('hs2_4pjnhm summarizes the catalog probe and setup exits', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(summarizeCatalog({ status: 'probes_disabled', tools: [] }), {});
  assert.deepEqual(
    summarizeCatalog({
      status: 'measured',
      tools: [
        { tool: 'codex', source: 'runtime', stages: [{ stage: 'launch', outcome: 'succeeded', elapsed_ms: 1 }] },
        {
          tool: 'opencode',
          source: 'manifest',
          stages: [{ stage: 'model_list', outcome: 'protocol_error', elapsed_ms: 2 }],
        },
      ],
    }),
    {
      codex: { status: 'passed', source: 'runtime' },
      opencode: { status: 'warning', source: 'manifest', stages: ['model_list:protocol_error'] },
    },
  );
  assert.deepEqual(setupStatus(0, { native_mcp_verified: true, unrelated: 'x' }), {
    status: 'passed',
    exit_code: 0,
    native_mcp_verified: true,
  });
  assert.deepEqual(setupStatus(3, null), {
    status: 'warning',
    exit_code: 3,
    reason: 'workspace MCP discovery unverified (HS2-S34DSE)',
  });
  assert.equal(setupStatus(1, { probe_error: 'OSError' }).probe_error, 'OSError');
  assert.equal(setupStatus(null, null).status, 'failed');
});

test(
  'hs2_4pjnhm merges live rows, keeps the offline setup row and fills unreached capabilities',
  ROOT_TEST_OPTIONS,
  () => {
    const matrix = summarizeInventory(inventory);
    matrix.codex.capabilities.setup = { status: 'passed', exit_code: 0 };
    mergeLive(matrix, {
      tools: [
        {
          tool: 'codex',
          status: 'ran',
          capabilities: {
            setup: { status: 'failed' },
            drive_native: { status: 'passed', turn: { elapsed_ms: 10 } },
            drive_plugin: { status: 'passed', plugin_served: true, turn: { elapsed_ms: 5 } },
          },
        },
        { tool: 'opencode', status: 'missing' },
        { tool: 'not-a-row', status: 'ran', capabilities: { drive_native: { status: 'failed' } } },
      ],
    });
    assert.equal(matrix.codex.capabilities.setup.status, 'passed');
    assert.equal(matrix.codex.capabilities.drive_plugin.plugin_served, true);
    assert.equal(matrix.opencode.capabilities.drive_native.status, 'not_installed');
    finalize(matrix, { live: true });
    assert.equal(matrix.codex.capabilities.drive_resume.reason, 'live run produced no row');
    assert.deepEqual(matrix.codex.capabilities.terminal_launch, { status: 'not_automated', ticket: 'HS2-M1Y5GV' });
    assert.equal(matrix.antigravity.capabilities.drive_native.reason, 'live run produced no row');
    assert.equal(matrix.opencode.capabilities.setup.status, 'not_installed');
    assert.ok(!('nativePath' in matrix.codex));
    assert.deepEqual(failures(matrix), ['antigravity.declared_flags', 'claude.version']);

    const offline = finalize(summarizeInventory(inventory), { live: false });
    assert.equal(offline.codex.capabilities.drive_native.reason, 'needs --live');
  },
);

test('hs2_4pjnhm redacts machine paths and drops path fields', ROOT_TEST_OPTIONS, () => {
  const redacted = redact(
    {
      path: '/synthetic-home/bin/x',
      note: 'failed in /synthetic-home/repo/a and /synthetic-home/b',
      list: ['/tmp/xyz/c', 3, null],
    },
    [
      ['/synthetic-home/repo', '<repo-root>'],
      ['/synthetic-home', '~'],
      ['/tmp/xyz', '<tmp>'],
      ['', 'ignored'],
    ],
  );
  assert.deepEqual(redacted, { note: 'failed in <repo-root>/a and ~/b', list: ['<tmp>/c', 3, null] });
});

test('hs2_4pjnhm renders one Markdown row per tool and capability', ROOT_TEST_OPTIONS, () => {
  const matrix = finalize(summarizeInventory(inventory.slice(0, 2)), { live: false });
  matrix.codex.capabilities.drive_native = { status: 'passed', turn: { elapsed_ms: 42 } };
  matrix.antigravity.capabilities.model_selection = {
    status: 'failed',
    turn: { outcome: 'failed', exit_code: 2, message: null },
  };
  matrix.antigravity.capabilities.drive_plugin = { status: 'not_routed', transport: 'spawn' };
  const text = renderMarkdown({
    schema: SCHEMA,
    recorded_at: '2026-01-01T00:00:00.000Z',
    host: { platform: 'darwin', arch: 'arm64' },
    live: true,
    tools: matrix,
  });
  const lines = text.trim().split('\n');
  assert.equal(lines[0], `AI CLI matrix (${SCHEMA}), 2026-01-01T00:00:00.000Z, darwin/arm64, live: yes`);
  assert.ok(lines.includes('| codex | 9.9.9 | declared_flags | warning | launch_effort deprecated --config |'), text);
  assert.ok(lines.includes('| codex | 9.9.9 | drive_native | passed | 42 ms |'), text);
  assert.ok(lines.includes('| antigravity | 1.0.0 | model_selection | failed | failed exit 2 |'), text);
  assert.ok(lines.includes('| codex | 9.9.9 | session_push | not_automated | HS2-M1Y5GV |'), text);
  assert.ok(lines.includes('| antigravity | 1.0.0 | drive_plugin | not_routed | transport spawn stays native |'), text);
  assert.equal(lines.filter((line) => line.startsWith('| codex |')).length, 10);
});
