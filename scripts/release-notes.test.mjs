import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { draftReleaseNotes, releaseChangelog } from './release-notes.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-7MGYJQ stable changelog preserves curated content and older history', ROOT_TEST_OPTIONS, () => {
  const source = '# Changelog\n\n## [Unreleased]\n\n- HS2-EXAMPLE Curated change\n\n## [1.0.0] - 2026-01-01\n\nOlder text.\n';
  const next = releaseChangelog(source, '2.0.0', '## Highlights\n\nReviewed details.', '2026-12-15');
  assert.match(next, /## \[Unreleased\]\n\n## \[2.0.0\] - 2026-12-15/);
  assert.match(next, /Curated change\n\n## Highlights\n\nReviewed details/);
  assert.ok(next.endsWith('## [1.0.0] - 2026-01-01\n\nOlder text.\n'));
  assert.throws(() => releaseChangelog(next, '2.0.0', 'Again', '2026-12-15'), /already contains/);
});

test('HS2-7MGYJQ first release and identical reviewed draft retain one copy', ROOT_TEST_OPTIONS, () => {
  const source = '# Changelog\n\n## [Unreleased]\n\n- Curated\n';
  const next = releaseChangelog(source, '2.0.0', '- Curated', '2026-12-15');
  assert.equal(next.match(/- Curated/g).length, 1);
  assert.throws(() => releaseChangelog(source, '2.0.0-beta.1', 'Notes', '2026-12-15'));
  assert.throws(() => releaseChangelog(source, '2.0.0', '  ', '2026-12-15'));
  assert.throws(() => releaseChangelog('Missing heading', '2.0.0', 'Notes', '2026-12-15'));
});

test('HS2-7MGYJQ missing notes provider falls back to Git without retaining diagnostics', ROOT_TEST_OPTIONS, (t) => {
  const root = mkdtempSync(join(tmpdir(), 'hs2-release-notes-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const calls = [];
  const notes = draftReleaseNotes(root, 'v1.0.0', { command: (program, args) => {
    calls.push([program, args]);
    return '- HS2-EXAMPLE Repair synthetic behavior (abcdef0)';
  } });
  assert.deepEqual(calls, [['git', ['log', '--format=- %s (%h)', 'v1.0.0..HEAD']]]);
  assert.match(notes, /Repair synthetic behavior/);
  assert.match(notes, /Review this deterministic draft/);
});

test('HS2-7MGYJQ deterministic gitgist fallback omits the AI-only template flag', ROOT_TEST_OPTIONS, (t) => {
  const root = mkdtempSync(join(tmpdir(), 'hs2-release-notes-provider-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, 'node_modules/gitgist'), { recursive: true });
  writeFileSync(join(root, 'node_modules/gitgist/package.json'), JSON.stringify({ bin: 'synthetic-cli.mjs' }));
  const calls = [];
  const notes = draftReleaseNotes(root, '', { command: (program, args) => {
    calls.push(args);
    if (!args.includes('--no-ai')) throw new Error('Synthetic provider diagnostic must not enter notes');
    assert.ok(!args.includes('--template'));
    return 'Deterministic synthetic notes';
  } });
  assert.equal(notes, 'Deterministic synthetic notes');
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[0].slice(1), ['HEAD', '--template', 'docs/release-notes-template.md']);
  assert.deepEqual(calls[1].slice(1), ['HEAD', '--no-ai']);
});
