// HS2-HAHX20: ranking, proposals, idempotent filing, and the CLI end to end against an isolated
// synthetic store. Every manifest, log and ticket here is synthetic; no customer content.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import {
  areaOf,
  attribute,
  changedFiles,
  failureKey,
  FAILING_COVERAGE_ARTIFACT,
  fetchRun,
  fetchRunCoverage,
  fileAll,
  MARKER,
  nextestFiles,
  parseArgs,
  parseInputs,
  parseLcov,
  rankFailure,
  rankingContext,
  resolvePath,
  rustModuleClosure,
  SIGNALS,
  storeConnection,
  TAG,
  validateManifest,
} from './ci-failure-attribution.mjs';
import { bisectBatch, outcomeFromRun, parseCheck } from './ci-bisect.mjs';
import { bisectVitestReport } from './ci-bisect-vitest-reporter.mjs';
import { greenPredecessor, main as ciFirstAttribution, rangeManifest } from './ci-first-attribution.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { parseLog } from './ci-failure-parse.mjs';
import { relabel } from './failing-test-coverage.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const fixtures = join(here, 'fixtures/ci-failure-attribution');
const SHA = (digit) => digit.repeat(40);

const SOURCES = {
  'crates/demo-core/Cargo.toml': '[package]\nname = "demo-core"\n',
  'crates/demo-core/src/lib.rs': 'mod lexer;\nmod parser;\n',
  'crates/demo-core/src/parser.rs': 'pub fn parse() {}\n',
  'crates/demo-core/src/lexer.rs': 'pub fn lex() {}\n',
  'crates/demo-cli/Cargo.toml':
    '[package]\nname = "demo-cli"\n\n[dependencies]\ndemo-core = { path = "../demo-core" }\n',
  'crates/demo-cli/src/main.rs': 'fn main() {}\n',
  'crates/demo-cli/tests/cli.rs': '#[test]\nfn retries_lock() {}\n',
  'clients/web/src/label.ts': "export const label = 'a';\n",
  'clients/web/src/widget.ts': "import { label } from './label';\nexport const widget = () => label;\n",
  'clients/web/src/widget.test.ts': "import { widget } from './widget';\n",
  'clients/web/src/board-card.tsx': 'export const BoardCard = () => \'<div class="board-card">card</div>\';\n',
  'clients/web/tests/board.spec.ts': [
    "import { test } from '@playwright/test';",
    '',
    "test.describe('board', () => {",
    "  test('opens a card', async ({ page }) => {",
    "    await page.locator('.board-card').click();",
    '  });',
    '});',
    '',
  ].join('\n'),
  'scripts/tool.mjs': 'export const format = (x) => x;\n',
  'scripts/tool.test.mjs': "import { format } from './tool.mjs';\n",
  'migrator/src/index.ts': 'export {};\n',
  'docs/readme.md': '# Demo\n',
};

const PROJECT = 'demo-1a2b3c4d5e6f';
const CONNECTION = 'c0ffee0123456789';
function manifestFor(tickets) {
  return {
    version: 1,
    batch_id: 'batch-0001',
    project_id: PROJECT,
    tickets: tickets.map(([slug, changes], index) => ({
      slug,
      ticket: { project_id: PROJECT, connection_id: CONNECTION, native_id: `01NATIVE${index}` },
      source_commits: [SHA(String(index + 1))],
      shipping_commits: [SHA(String(index + 4))],
      changed_files: changes,
    })),
  };
}
const A = ['TS-AAAAAA', ['clients/web/src/label.ts', 'crates/demo-core/src/parser.rs']];
const B = ['TS-BBBBBB', ['crates/demo-core/src/lexer.rs', 'clients/web/src/board-card.tsx', 'scripts/tool.test.mjs']];
const C = ['TS-CCCCCC', ['docs/readme.md']];

const memoryRepo = (sources = SOURCES) => ({
  files: new Set(Object.keys(sources)),
  read: (path) => sources[path] ?? null,
  exercise: (changes) => ({
    files: changes.includes('clients/web/src/board-card.tsx') ? ['tests/board.spec.ts'] : [],
    providerTitles: [],
    providerWhole: false,
    demoTitles: [],
    reasons: [],
  }),
});
const tickets = (...entries) =>
  validateManifest(manifestFor(entries)).tickets.map((entry) => ({
    ...entry,
    qualified: entry.ticket,
    changes: entry.changed_files,
  }));
const failure = (overrides) => ({
  kind: 'test',
  job: 'job',
  step: 'step',
  locations: [],
  projects: [],
  file: null,
  excerpt: 'x',
  ...overrides,
});
const summary = (ranking) => ranking.suspects.map(({ slug, signal, confidence }) => `${slug} ${signal} ${confidence}`);

test('HS2-Y2EAB2 a test-root-relative report matches saved Playwright text and its ranking', ROOT_TEST_OPTIONS, () => {
  const repo = memoryRepo();
  const inputs = {
    log: '  1) [chromium] › tests/board.spec.ts:6:3 › board › opens a card',
    report: JSON.stringify({
      config: { rootDir: '/worker/site/clients/web/tests' },
      suites: [{
        title: 'board.spec.ts',
        file: 'board.spec.ts',
        suites: [{
          title: 'board',
          specs: [
            { title: 'opens a card', file: 'board.spec.ts', tests: [{ status: 'unexpected', projectName: 'chromium' }] },
            { title: 'closes a card', file: 'board.spec.ts', tests: [{ status: 'flaky', projectName: 'webkit' }] },
          ],
        }],
      }],
    }),
  };
  const manifest = manifestFor([A, B, C]);
  const run = { id: '42' };
  const parse = (options) => parseInputs({ ...options, files: repo.files, readFile: (path) => inputs[path] });
  const proposals = (parsed) => attribute({ manifest, parsed, run, repo }).proposals;
  const [text] = proposals(parse({ log: 'log' }));
  const [json, flaky] = proposals(parse({ reports: ['report'], earlierLogs: ['log'] }));

  assert.equal(json.identity, text.identity);
  assert.deepEqual(json.files, ['clients/web/tests/board.spec.ts']);
  assert.deepEqual(json.files, text.files);
  assert.deepEqual(json.suspects, text.suspects);
  assert.equal(json.suspects[0].signal, 'exercised_by_spec');
  assert.equal(flaky.kind, 'flaky');
  assert.equal(flaky.identity, 'playwright:tests/board.spec.ts › board › closes a card');
  assert.equal(proposals(parse({ log: 'log', reports: ['report'] })).length, 2);
});

test('HS2-Y2EAB2 only a supported report root and a tracked spec path qualify a filename', ROOT_TEST_OPTIONS, () => {
  const files = new Set([
    'clients/web/tests/board.spec.ts',
    'clients/web/tests/nested/board.spec.ts',
    'spikes/kerf-webawesome/tests/board.spec.ts',
  ]);
  for (const [rootDir, file, expected] of [
    ['C:\\work\\demo\\clients\\web\\tests', 'nested\\board.spec.ts', 'tests/nested/board.spec.ts'],
    ['/worker/site/clients/web/tests', 'tests/board.spec.ts', 'tests/board.spec.ts'],
    ['/worker/site/clients/web/tests', 'clients/web/tests/board.spec.ts', 'clients/web/tests/board.spec.ts'],
    ['/worker/site/clients/web/tests', 'unknown/board.spec.ts', 'unknown/board.spec.ts'],
    ['/worker/site/clients/web/tests', '../tests/board.spec.ts', '../tests/board.spec.ts'],
    ['/worker/site/spikes/kerf-webawesome/tests', 'board.spec.ts', 'board.spec.ts'],
    [undefined, 'board.spec.ts', 'board.spec.ts'],
  ]) {
    const report = JSON.stringify({
      config: { rootDir },
      suites: [{ specs: [{ title: 'check', file, tests: [{ status: 'unexpected' }] }] }],
    });
    const parsed = parseInputs({ reports: ['report'], files, readFile: () => report });
    assert.equal(parsed.failures[0].file, expected);
    assert.equal(parsed.failures[0].test, `${expected} › check`);
  }
});

test('HS2-HAHX20 a single obvious culprit: the ticket that changed the failing test file ranks first', ROOT_TEST_OPTIONS, () => {
  const ranking = rankFailure(
    failure({ framework: 'nextest', test: 'demo-core parser::tests::parses_header', binary: 'demo-core' }),
    tickets(A, B, C),
    memoryRepo(),
  );
  assert.deepEqual(ranking.files, ['crates/demo-core/src/parser.rs']);
  assert.deepEqual(summary(ranking), ['TS-AAAAAA failure_file_changed 67', 'TS-BBBBBB same_crate 33']);
  assert.equal(ranking.suspects[0].level, 'high');
  assert.equal(ranking.suspects[1].level, 'medium');
  assert.match(ranking.reasoning, /^TS-AAAAAA changed crates\/demo-core\/src\/parser\.rs, which the failure names\.$/);
});

test('HS2-HAHX20 shared files: tickets tied on the strongest signal split confidence and keep batch order', ROOT_TEST_OPTIONS, () => {
  const both = ['TS-DDDDDD', ['clients/web/src/widget.test.ts']];
  const also = ['TS-EEEEEE', ['clients/web/src/widget.test.ts', 'docs/readme.md']];
  const ranking = rankFailure(
    failure({ framework: 'vitest', test: 'src/widget.test.ts > widget', file: 'src/widget.test.ts' }),
    tickets(both, also),
    memoryRepo(),
  );
  assert.deepEqual(summary(ranking), ['TS-DDDDDD failure_file_changed 50', 'TS-EEEEEE failure_file_changed 50']);
  assert.match(ranking.reasoning, /tied on failure_file_changed with TS-EEEEEE/);
});

test('HS2-HAHX20 no signal: every batch ticket is equally suspect at low confidence', ROOT_TEST_OPTIONS, () => {
  const ranking = rankFailure(
    failure({ framework: 'step', kind: 'step', job: 'Migrator tests', step: 'Run' }),
    tickets(A, B, C),
    memoryRepo(),
  );
  assert.deepEqual(summary(ranking), ['TS-AAAAAA no_signal 10', 'TS-BBBBBB no_signal 10', 'TS-CCCCCC no_signal 10']);
  assert.ok(ranking.suspects.every((suspect) => suspect.level === 'low'));
  assert.match(ranking.reasoning, /all 3 tickets are equally suspect/);
});

test('HS2-HAHX20 each weaker signal: imports, browser exercise, crate dependency and area ownership', ROOT_TEST_OPTIONS, () => {
  const repo = memoryRepo();
  const imports = rankFailure(
    failure({ framework: 'vitest', test: 'src/widget.test.ts > widget', file: 'src/widget.test.ts' }),
    tickets(A, C),
    repo,
  );
  assert.deepEqual(summary(imports), ['TS-AAAAAA imports_changed 60']);
  assert.match(imports.suspects[0].reason, /label\.ts, which clients\/web\/src\/widget\.test\.ts imports/);

  const exercised = rankFailure(
    failure({
      framework: 'playwright',
      test: 'tests/board.spec.ts › board › opens a card',
      file: 'tests/board.spec.ts',
    }),
    tickets(A, B),
    repo,
  );
  assert.deepEqual(summary(exercised), ['TS-BBBBBB exercised_by_spec 60', 'TS-AAAAAA area_owner 20']);

  const dependency = rankFailure(
    failure({ framework: 'nextest', test: 'demo-cli::cli retries_lock', binary: 'demo-cli::cli' }),
    tickets(A, C),
    repo,
  );
  assert.deepEqual(dependency.files, ['crates/demo-cli/tests/cli.rs']);
  assert.deepEqual(summary(dependency), ['TS-AAAAAA crate_dependency 30']);

  const area = rankFailure(
    failure({
      framework: 'step',
      kind: 'step',
      job: 'fmt · clippy · test',
      step: 'Web client lint, typecheck, unit tests, and production build',
    }),
    tickets(C, A),
    repo,
  );
  assert.deepEqual(summary(area), ['TS-AAAAAA area_owner 20']);
});

// HS2-73RY95: a crate whose modules use each other through `crate::` brace groups, `super::*` from a
// tests module, and the crate's own name from an integration test.
const MODULES = {
  ...SOURCES,
  'crates/demo-store/Cargo.toml': '[package]\nname = "demo-store"\n',
  'crates/demo-store/src/lib.rs': 'pub mod format;\npub mod index;\npub mod log;\npub mod util;\n',
  'crates/demo-store/src/index/mod.rs':
    'use crate::{format::encode, util};\n\npub fn rebuild() { encode(); util::trim(); }\n\n#[cfg(test)]\nmod tests;\n',
  'crates/demo-store/src/index/tests.rs': 'use super::*;\n\n#[test]\nfn rebuilds() { rebuild(); }\n',
  'crates/demo-store/src/format.rs': 'pub fn encode() {}\n\n#[cfg(test)]\n#[path = "format_tests.rs"]\nmod tests;\n',
  'crates/demo-store/src/format_tests.rs':
    'use super::*;\nuse crate::log::append;\n\n#[test]\nfn encodes() { encode(); append(); }\n',
  'crates/demo-store/src/util.rs': 'pub fn trim() {}\n',
  'crates/demo-store/src/log.rs': 'pub fn append() {}\n',
  'crates/demo-store/tests/store.rs': 'use demo_store::index::rebuild;\n\n#[test]\nfn finds() { rebuild(); }\n',
  'clients/web/src/render.test.ts': "test('renders', () => {});\n",
};

test('HS2-73RY95 Rust module uses rank a used sibling module above the rest of the crate', ROOT_TEST_OPTIONS, () => {
  const repo = memoryRepo(MODULES);
  assert.deepEqual([...rustModuleClosure('crates/demo-store/src/index/tests.rs', repo)].sort(), [
    'crates/demo-store/src/format.rs',
    'crates/demo-store/src/index/mod.rs',
    'crates/demo-store/src/util.rs',
  ]);
  // Uses are direct: the integration test names `index`, not what `index` uses in turn.
  assert.deepEqual(
    [...rustModuleClosure('crates/demo-store/tests/store.rs', repo)],
    ['crates/demo-store/src/index/mod.rs'],
  );
  // A `#[path]` sibling tests module: `super` is the module it tests, not the crate root.
  assert.deepEqual([...rustModuleClosure('crates/demo-store/src/format_tests.rs', repo)].sort(), [
    'crates/demo-store/src/format.rs',
    'crates/demo-store/src/log.rs',
  ]);
  const format = ['TS-FFFFFF', ['crates/demo-store/src/format.rs']];
  const log = ['TS-GGGGGG', ['crates/demo-store/src/log.rs']];
  const root = ['TS-HHHHHH', ['crates/demo-store/src/lib.rs']];
  const unit = rankFailure(
    failure({ framework: 'nextest', test: 'demo-store index::tests::rebuilds', binary: 'demo-store' }),
    tickets(log, root, format),
    repo,
  );
  assert.deepEqual(unit.files, ['crates/demo-store/src/index/tests.rs']);
  // The crate root is not a module use: lib.rs declares every module, so it stays with same_crate.
  assert.deepEqual(summary(unit), [
    'TS-FFFFFF module_uses_changed 36',
    'TS-GGGGGG same_crate 32',
    'TS-HHHHHH same_crate 32',
  ]);
  assert.match(unit.suspects[0].reason, /format\.rs, a module crates\/demo-store\/src\/index\/tests\.rs uses/);

  const index = ['TS-JJJJJJ', ['crates/demo-store/src/index/mod.rs']];
  const util = ['TS-KKKKKK', ['crates/demo-store/src/util.rs']];
  const integration = rankFailure(
    failure({ framework: 'nextest', test: 'demo-store::store finds', binary: 'demo-store::store' }),
    tickets(util, index),
    repo,
  );
  assert.deepEqual(summary(integration), ['TS-JJJJJJ module_uses_changed 50', 'TS-KKKKKK same_crate 45']);

  // A failing test in a `foo_tests.rs` sibling names both files; the module it tests stays the
  // strongest signal, and the tests module's own use of `log` ranks above the rest of the crate.
  const sibling = rankFailure(
    failure({ framework: 'nextest', test: 'demo-store format::tests::encodes', binary: 'demo-store' }),
    tickets(util, log, format),
    repo,
  );
  assert.deepEqual(sibling.files, ['crates/demo-store/src/format.rs', 'crates/demo-store/src/format_tests.rs']);
  assert.deepEqual(summary(sibling), [
    'TS-FFFFFF failure_file_changed 49',
    'TS-GGGGGG module_uses_changed 27',
    'TS-KKKKKK same_crate 24',
  ]);
});

test('HS2-73RY95 per-test coverage ranks covered changes; suite-level and zero-hit records do not', ROOT_TEST_OPTIONS, () => {
  const repo = memoryRepo(MODULES);
  const lcov = [
    'TN:src/render.test.ts',
    'SF:/home/runner/work/demo/demo/clients/web/src/board-card.tsx',
    'DA:1,4',
    'end_of_record',
    'TN:src/render.test.ts',
    'SF:clients/web/src/label.ts',
    'DA:1,0',
    'end_of_record',
    // Suite-level coverage names no test, so it says nothing about one failing test.
    'TN:',
    'SF:clients/web/src/label.ts',
    'DA:1,9',
    'end_of_record',
    'TN:index::tests::rebuilds',
    'SF:crates/demo-store/src/log.rs',
    'DA:1,1',
    'end_of_record',
    'TN:src/render.test.ts',
    'SF:not/in/the/repository.ts',
    'DA:1,1',
    'end_of_record',
    '',
  ].join('\n');
  const coverage = parseLcov(lcov, repo.files);
  assert.deepEqual(
    [...coverage].map(([key, files]) => [key, [...files]]),
    [
      ['clients/web/src/render.test.ts', ['clients/web/src/board-card.tsx']],
      ['index::tests::rebuilds', ['crates/demo-store/src/log.rs']],
    ],
  );
  const context = rankingContext(repo, { coverage });
  const web = rankFailure(
    failure({ framework: 'vitest', test: 'src/render.test.ts > renders', file: 'src/render.test.ts' }),
    tickets(A, B),
    repo,
    context,
  );
  assert.deepEqual(summary(web), ['TS-BBBBBB covers_changed 55', 'TS-AAAAAA area_owner 20']);
  assert.match(web.suspects[0].reason, /board-card\.tsx, which the failing test covers/);

  // Coverage keyed by the nextest test path outranks the module graph.
  const format = ['TS-FFFFFF', ['crates/demo-store/src/format.rs']];
  const log = ['TS-GGGGGG', ['crates/demo-store/src/log.rs']];
  const rust = rankFailure(
    failure({ framework: 'nextest', test: 'demo-store index::tests::rebuilds', binary: 'demo-store' }),
    tickets(format, log),
    repo,
    context,
  );
  assert.deepEqual(summary(rust), ['TS-GGGGGG covers_changed 52', 'TS-FFFFFF module_uses_changed 48']);

  // Without coverage the same failure falls back to the area.
  assert.deepEqual(
    summary(
      rankFailure(
        failure({ framework: 'vitest', test: 'src/render.test.ts > renders', file: 'src/render.test.ts' }),
        tickets(A, B),
        repo,
      ),
    ),
    ['TS-AAAAAA area_owner 20', 'TS-BBBBBB area_owner 20'],
  );
  assert.ok(SIGNALS.imports_changed > SIGNALS.covers_changed);
  assert.ok(SIGNALS.covers_changed > SIGNALS.module_uses_changed);
  assert.ok(SIGNALS.module_uses_changed > SIGNALS.same_crate);
});

test('HS2-HAHX20 unknown files are reported and fall back to the job area instead of failing', ROOT_TEST_OPTIONS, () => {
  const ranking = rankFailure(
    failure({
      framework: 'vitest',
      test: 'src/missing.test.ts',
      file: 'src/missing.test.ts',
      job: 'web',
      step: 'unit tests',
    }),
    tickets(A, C),
    memoryRepo(),
  );
  assert.deepEqual(ranking.files, []);
  assert.deepEqual(ranking.unknownFiles, ['src/missing.test.ts']);
  assert.deepEqual(summary(ranking), ['TS-AAAAAA area_owner 20']);
});

test('HS2-HAHX20 path resolution: package-relative, runner-absolute, nextest module and integration paths', ROOT_TEST_OPTIONS, () => {
  const files = new Set(Object.keys(SOURCES));
  assert.equal(resolvePath('src/widget.ts', files), 'clients/web/src/widget.ts');
  assert.equal(
    resolvePath('/home/runner/work/repo/repo/crates/demo-core/src/lexer.rs:4:9', files),
    'crates/demo-core/src/lexer.rs',
  );
  assert.equal(resolvePath('src/nowhere.ts', files), null);
  assert.deepEqual(nextestFiles('demo-core parser::tests::parses_header', files), ['crates/demo-core/src/parser.rs']);
  assert.deepEqual(nextestFiles('demo-core top_level_test', files), ['crates/demo-core/src/lib.rs']);
  assert.deepEqual(nextestFiles('demo-cli::cli retries_lock', files), ['crates/demo-cli/tests/cli.rs']);
  assert.deepEqual(nextestFiles('demo-cli::bin/demo-cli args::parses', files), ['crates/demo-cli/src/main.rs']);
  assert.equal(areaOf('crates/demo-core/src/lib.rs'), 'crates/demo-core');
  assert.equal(areaOf('clients/web/src/a.ts'), 'clients/web');
  assert.equal(areaOf('README.md'), '.');
});

test('HS2-HAHX20 attribute: one proposal per distinct failure with the marker, suspects and identifiers only', ROOT_TEST_OPTIONS, () => {
  const parsed = parseLog(readFileSync(join(fixtures, 'attempt-2.log'), 'utf8'));
  const result = attribute({
    manifest: manifestFor([A, B, C]),
    parsed,
    run: { id: '9001', url: 'https://ci.invalid/runs/9001', attempt: 2, headSha: SHA('f') },
    repo: memoryRepo(),
  });
  const failures = result.proposals.filter((proposal) => proposal.kind === 'failure');
  const flaky = result.proposals.filter((proposal) => proposal.kind === 'flaky');
  assert.equal(failures.length, 6);
  assert.equal(flaky.length, 2);
  assert.equal(new Set(result.proposals.map((proposal) => proposal.key)).size, result.proposals.length);
  const top = Object.fromEntries(
    failures.map((proposal) => [
      proposal.identity,
      proposal.suspects[0] && `${proposal.suspects[0].slug} ${proposal.suspects[0].signal}`,
    ]),
  );
  assert.deepEqual(top, {
    'rustc:fmt · clippy · test / Clippy': 'TS-BBBBBB failure_file_changed',
    'node-test:scripts/tool.test.mjs > tool formats output': 'TS-BBBBBB failure_file_changed',
    'vitest:src/widget.test.ts > widget > renders the label': 'TS-AAAAAA imports_changed',
    'nextest:demo-core parser::tests::parses_header': 'TS-AAAAAA failure_file_changed',
    'playwright:tests/board.spec.ts › board › opens a card': 'TS-BBBBBB exercised_by_spec',
    'step:Migrator tests + coverage / Run migrator tests': 'TS-AAAAAA no_signal',
  });
  for (const proposal of failures) {
    assert.ok(proposal.details.endsWith(`${MARKER} ${proposal.key}`));
    assert.match(proposal.details, /batch-0001/);
    assert.match(proposal.details, /\[9001\]\(https:\/\/ci\.invalid\/runs\/9001\), attempt 2/);
    assert.match(
      proposal.details,
      /\| 1 \| TS-[A-Z]{6} \(`@demo-1a2b3c4d5e6f\/c0ffee0123456789:01NATIVE\d`\) \| \d+% (high|medium|low) \|/,
    );
    assert.ok(proposal.title.length <= 140);
    // Only the identifier excerpt reaches the ticket, never the surrounding log lines.
    assert.doesNotMatch(proposal.details, /AssertionError|Segmentation fault|toBeVisible/);
  }
  assert.ok(flaky.every((proposal) => proposal.suspects.length === 0 && proposal.tags.includes('flaky-test')));
});

test('HS2-HAHX20 the manifest is validated and changed files come from the shipping commits when absent', ROOT_TEST_OPTIONS, () => {
  assert.throws(() => validateManifest({ version: 2 }), /version must be 1/);
  assert.throws(() => validateManifest({ version: 1, batch_id: 'b', tickets: [] }), /at least one ticket/);
  assert.throws(
    () => validateManifest({ version: 1, batch_id: 'b', tickets: [{ slug: 'X', ticket: { connection_id: 'c' } }] }),
    /qualified ticket/,
  );
  assert.throws(
    () =>
      validateManifest({
        ...manifestFor([A]),
        tickets: [{ ...manifestFor([A]).tickets[0], shipping_commits: ['abc'] }],
      }),
    /full shipping_commits/,
  );
  const entry = { ...manifestFor([A]).tickets[0], changed_files: undefined };
  const calls = [];
  const files = changedFiles(entry, {
    project: '/repo',
    run: (binary, args) => {
      calls.push([binary, ...args]);
      return { status: 0, stdout: 'b.ts\na.ts\n' };
    },
  });
  assert.deepEqual(files, ['a.ts', 'b.ts']);
  assert.deepEqual(calls, [['git', 'diff-tree', '--no-commit-id', '--name-only', '-r', '-m', '--root', SHA('4')]]);
});

test('HS2-HAHX20 arguments: run or saved logs, a run id for idempotency, and a store unless dry-run', ROOT_TEST_OPTIONS, () => {
  assert.throws(() => parseArgs([]), /--manifest is required/);
  assert.throws(() => parseArgs(['--manifest', 'm']), /give --run/);
  assert.throws(() => parseArgs(['--manifest', 'm', '--log', 'l']), /--run-id is required/);
  assert.throws(() => parseArgs(['--manifest', 'm', '--run', '1', '--log', 'l']), /do not combine/);
  assert.throws(() => parseArgs(['--manifest', 'm', '--run', '1']), /--store is required/);
  const options = parseArgs([
    '--manifest',
    'm',
    '--log',
    'l',
    '--earlier-log',
    'e1',
    '--earlier-log',
    'e2',
    '--run-id',
    '7',
    '--dry-run',
  ]);
  assert.deepEqual(options['earlier-log'], ['e1', 'e2']);
  assert.deepEqual(
    parseArgs(['--manifest', 'm', '--run', '1', '--dry-run', '--coverage', 'a.lcov', '--coverage', 'b.lcov']).coverage,
    ['a.lcov', 'b.lcov'],
  );
  assert.equal(options['dry-run'], true);
});

test('HS2-21E0KN the checked-in filing log yields permanent and recovered identities without a native CLI', ROOT_TEST_OPTIONS, () => {
  const result = attribute({
    manifest: manifestFor([A, B, C]),
    parsed: parseLog(readFileSync(join(fixtures, 'e2e.log'), 'utf8')),
    run: { id: '9001', url: 'https://ci.invalid/runs/9001', attempt: 2, headSha: SHA('f') },
    repo: memoryRepo(),
  });
  assert.deepEqual(result.proposals.filter((proposal) => proposal.kind === 'failure').map((proposal) => proposal.identity).sort(), [
    'nextest:demo-core parser::tests::parses_header',
    'playwright:tests/board.spec.ts › board › opens a card',
    'vitest:src/widget.test.ts > widget > renders the label',
  ]);
  assert.deepEqual(result.proposals.filter((proposal) => proposal.kind === 'flaky').map((proposal) => proposal.identity).sort(), [
    'nextest:demo-cli::cli retries_lock',
    'playwright:tests/menu.spec.ts › menu closes on escape',
  ]);
  assert.doesNotMatch(JSON.stringify(result), /SYNTHETIC_PRIVATE_DIAGNOSTIC/);
});

test('HS2-HAHX20 fetchRun reads every attempt through gh and refuses a run still in progress', ROOT_TEST_OPTIONS, () => {
  const logs = {
    1: readFileSync(join(fixtures, 'attempt-1.log'), 'utf8'),
    2: readFileSync(join(fixtures, 'attempt-2.log'), 'utf8'),
  };
  const gh = (info) => (binary, args) => {
    assert.equal(binary, 'gh');
    if (args.includes('--json')) return { status: 0, stdout: JSON.stringify(info) };
    return { status: 0, stdout: logs[args[args.indexOf('--attempt') + 1]] };
  };
  const red = fetchRun('9001', {
    run: gh({ databaseId: 9001, attempt: 2, conclusion: 'failure', status: 'completed', headSha: SHA('f'), url: 'u' }),
  });
  assert.equal(red.run.attempt, 2);
  assert.ok(red.parsed.flaky.some((entry) => entry.test === 'src/other.test.ts > other > settles in time'));
  const green = fetchRun('9002', {
    run: gh({ databaseId: 9002, attempt: 2, conclusion: 'success', status: 'completed' }),
  });
  assert.deepEqual(green.parsed.failures, []);
  assert.ok(green.parsed.flaky.length > 0);
  assert.throws(
    () => fetchRun('9003', { run: gh({ attempt: 1, status: 'in_progress' }) }),
    /attribute it after CI completes/,
  );
});

test("HS2-WJFE7P a red run's failing-test coverage artifact feeds ranking; a run without one adds none", ROOT_TEST_OPTIONS, () => {
  // What scripts/failing-test-coverage.mjs uploads: llvm-cov records labelled with the failing test.
  const uploaded = relabel(
    [
      'TN:',
      'SF:/home/runner/work/demo/demo/crates/demo-store/src/log.rs',
      'DA:3,2',
      'end_of_record',
      'TN:',
      'SF:/home/runner/.cargo/registry/src/index/dep-1.0.0/src/lib.rs',
      'DA:1,1',
      'end_of_record',
    ].join('\n'),
    'index::tests::rebuilds',
  );
  const downloads = [];
  const gh = (artifact) => (binary, args) => {
    assert.equal(binary, 'gh');
    if (args.includes('--json'))
      return {
        status: 0,
        stdout: JSON.stringify({ databaseId: 77, attempt: 1, conclusion: 'failure', status: 'completed' }),
      };
    if (args[1] === 'download') {
      downloads.push(args);
      if (!artifact) return { status: 1, stderr: 'no valid artifacts found to download' };
      writeFileSync(join(args.at(-1), 'failing-test-coverage.lcov'), artifact);
      return { status: 0 };
    }
    return { status: 0, stdout: '' };
  };
  const scratch = () => mkdtempSync(join(tmpdir(), 'hs2-wjfe7p-'));
  const red = fetchRun('77', { run: gh(uploaded), scratch });
  assert.deepEqual(downloads[0].slice(0, 5), ['run', 'download', '77', '--name', FAILING_COVERAGE_ARTIFACT]);
  assert.deepEqual(red.coverage, [uploaded]);
  const repo = memoryRepo(MODULES);
  const coverage = parseLcov(red.coverage[0], repo.files);
  assert.deepEqual(
    [...coverage].map(([key, files]) => [key, [...files]]),
    [['index::tests::rebuilds', ['crates/demo-store/src/log.rs']]],
  );
  const ranked = rankFailure(
    failure({ framework: 'nextest', test: 'demo-store index::tests::rebuilds', binary: 'demo-store' }),
    tickets(['TS-FFFFFF', ['crates/demo-store/src/format.rs']], ['TS-GGGGGG', ['crates/demo-store/src/log.rs']]),
    repo,
    rankingContext(repo, { coverage }),
  );
  assert.equal(summary(ranked)[0], 'TS-GGGGGG covers_changed 52');

  // An older or green run has no artifact: nothing is added and the scratch directory is gone.
  let made;
  assert.deepEqual(
    fetchRunCoverage('78', {
      run: gh(null),
      scratch: () => (made = scratch()),
    }),
    [],
  );
  assert.equal(existsSync(made), false);
  // A green run is not asked.
  const before = downloads.length;
  const green = fetchRun('79', {
    run: (binary, args) =>
      args.includes('--json')
        ? { status: 0, stdout: JSON.stringify({ attempt: 1, conclusion: 'success', status: 'completed' }) }
        : assert.fail(`unexpected gh ${args.join(' ')}`),
    scratch,
  });
  assert.deepEqual(green.coverage, []);
  assert.equal(downloads.length, before);
});

/** An in-memory stand-in for `hotsheet-cli` with the same command shapes the filer uses. */
function memoryStore(slugs) {
  const tickets = new Map(
    slugs.map((slug, index) => [slug, { id: `01NATIVE${index}`, slug, tags: [], body: '', notes: [], followUps: [] }]),
  );
  const calls = [];
  let next = 0;
  const find = (ref) => [...tickets.values()].find((ticket) => ticket.slug === ref || ticket.id === ref);
  const links = (ticket) =>
    ticket.followUps.length
      ? `\nfollow_ups:\n${ticket.followUps.map((ref) => `- native_id: ${ref.split(':').at(-1)}`).join('\n')}`
      : '';
  const show = (ticket) =>
    `---\nid: ${ticket.id}\nslug: ${ticket.slug}${links(ticket)}\n---\n\n<!-- hotsheet:body:begin -->\n${ticket.body}\n<!-- hotsheet:body:end -->\n\n<!-- hotsheet:notes:begin -->\n${ticket.notes.join('\n')}\n<!-- hotsheet:notes:end -->\n`;
  const run = (binary, args, _cwd, input) => {
    assert.equal(binary, 'hotsheet-cli');
    const [, , action, ...rest] = args;
    calls.push(action);
    const value = (flag) => rest[rest.indexOf(flag) + 1];
    if (action === 'show') return { status: 0, stdout: show(find(rest[0])) };
    if (action === 'ls') {
      const text = value('--text');
      const rows = [...tickets.values()].filter(
        (ticket) =>
          ticket.tags.includes(value('--tag')) &&
          (ticket.body.includes(text) || ticket.notes.some((note) => note.includes(text))),
      );
      return { status: 0, stdout: rows.map((ticket) => ` ● ${ticket.slug}    not_started  title`).join('\n') };
    }
    if (action === 'new') {
      next += 1;
      const ticket = {
        id: `01FOLLOWUP${next}`,
        slug: `TS-F${String(next).padStart(5, '0')}`,
        tags: [],
        body: value('--details'),
        notes: [],
        followUps: [],
      };
      rest.forEach((arg, index) => {
        if (arg === '--tag') ticket.tags.push(rest[index + 1]);
      });
      tickets.set(ticket.slug, ticket);
      return { status: 0, stdout: `Created ${ticket.slug} (tickets/${ticket.id}.md)\n` };
    }
    if (action === 'link-follow-up') {
      const source = find(rest[0]);
      if (!source.followUps.includes(rest[1])) source.followUps.push(rest[1]);
      return { status: 0, stdout: '' };
    }
    if (action === 'edit') {
      find(rest[0]).notes.push(input);
      return { status: 0, stdout: `Updated ${rest[0]}\n` };
    }
    return { status: 2, stderr: `unexpected ${action}` };
  };
  return { tickets, calls, run };
}

test('HS2-HAHX20 filing is idempotent per run and failure: re-runs reuse tickets, links and notes', ROOT_TEST_OPTIONS, () => {
  const store = mkdtempSync(join(tmpdir(), 'hs2-hahx20-unit-'));
  try {
    const connection = storeConnection(store);
    const manifest = manifestFor([A, B, C]);
    for (const entry of manifest.tickets) entry.ticket.connection_id = connection;
    const parsed = parseLog(readFileSync(join(fixtures, 'attempt-2.log'), 'utf8'));
    const result = attribute({ manifest, parsed, run: { id: '9001' }, repo: memoryRepo() });
    const memory = memoryStore(['TS-AAAAAA', 'TS-BBBBBB', 'TS-CCCCCC']);

    const first = fileAll(result, { store, projectId: PROJECT, run: memory.run, actor: { role: 'ai', id: 'test' } });
    assert.ok(first.every((outcome) => outcome.action === 'created'));
    const created = [...memory.tickets.values()].filter((ticket) => ticket.tags.includes(TAG));
    assert.equal(created.length, result.proposals.length);
    const suspectA = memory.tickets.get('TS-AAAAAA');
    const failuresNamingA = result.proposals.filter((proposal) =>
      proposal.suspects.some((suspect) => suspect.slug === 'TS-AAAAAA'),
    );
    assert.equal(suspectA.followUps.length, failuresNamingA.length);
    assert.equal(suspectA.notes.length, failuresNamingA.length);
    assert.ok(suspectA.followUps.every((ref) => ref.startsWith(`@${PROJECT}/${connection}:01FOLLOWUP`)));
    assert.match(suspectA.notes[0], /^## CI failure suspect/);

    const second = fileAll(result, { store, projectId: PROJECT, run: memory.run });
    assert.ok(second.every((outcome) => outcome.action === 'existing' && outcome.notes.length === 0));
    assert.equal([...memory.tickets.values()].filter((ticket) => ticket.tags.includes(TAG)).length, created.length);
    assert.equal(suspectA.followUps.length, failuresNamingA.length);
    assert.equal(suspectA.notes.length, failuresNamingA.length);
    assert.equal(memory.calls.filter((call) => call === 'new').length, created.length);

    // A later run is a new failure identity; a flaky test reuses its ticket and records the occurrence.
    const later = attribute({ manifest, parsed, run: { id: '9002' }, repo: memoryRepo() });
    const third = fileAll(later, { store, projectId: PROJECT, run: memory.run });
    assert.ok(third.filter((outcome) => outcome.kind === 'failure').every((outcome) => outcome.action === 'created'));
    const flaky = third.filter((outcome) => outcome.kind === 'flaky');
    assert.ok(flaky.length && flaky.every((outcome) => outcome.action === 'existing' && outcome.notes.length === 1));
  } finally {
    rmSync(store, { recursive: true, force: true });
  }
});

test('HS2-HAHX20 a suspect on another connection is reported as an unsupported link, never guessed', ROOT_TEST_OPTIONS, () => {
  const store = mkdtempSync(join(tmpdir(), 'hs2-hahx20-unit-'));
  try {
    const manifest = manifestFor([A]);
    const result = attribute({
      manifest,
      parsed: {
        failures: [
          failure({ framework: 'nextest', test: 'demo-core parser::tests::parses_header', binary: 'demo-core' }),
        ],
        flaky: [],
      },
      run: { id: '1' },
      repo: memoryRepo(),
    });
    const memory = memoryStore(['TS-AAAAAA']);
    const [outcome] = fileAll(result, { store, projectId: PROJECT, run: memory.run });
    assert.equal(outcome.action, 'created');
    assert.deepEqual(outcome.links, []);
    assert.equal(outcome.unsupported[0].slug, 'TS-AAAAAA');
    assert.match(outcome.unsupported[0].reason, /own connection c0ffee0123456789/);
    assert.equal(memory.tickets.get('TS-AAAAAA').notes.length, 0);
  } finally {
    rmSync(store, { recursive: true, force: true });
  }
});

// End to end: the real CLI process, the real hotsheet-cli, an isolated home and synthetic store, a
// synthetic Git checkout, and the recorded synthetic log fixture.
const cliBinary = process.env.HS2_HOTSHEET_CLI ?? join(root, 'target/debug/hotsheet-cli');

function firstRun(headSha, databaseId, fields = {}) {
  return { databaseId, headSha, attempt: 1, workflowName: 'CI', headBranch: 'main', event: 'workflow_dispatch',
    status: 'completed', conclusion: 'success', createdAt: '2026-01-01T00:00:00Z', ...fields };
}

test('HS2-H21PJS chooses the nearest full green first-parent run', ROOT_TEST_OPTIONS, () => {
  const red = SHA('a');
  const nearest = SHA('b');
  const earlier = SHA('c');
  const history = [red, nearest, earlier];
  const candidates = [
    firstRun(SHA('d'), 9004, { createdAt: '2026-01-05T00:00:00Z' }),
    firstRun(earlier, 9002, { createdAt: '2026-01-03T00:00:00Z' }),
    firstRun(nearest, 9003, { workflowName: 'CI quick', createdAt: '2026-01-04T00:00:00Z' }),
    firstRun(nearest, 9001),
  ];
  assert.equal(greenPredecessor(history, candidates).databaseId, 9001);
  assert.equal(greenPredecessor(history, candidates.slice(0, 3)).databaseId, 9002);
  assert.throws(() => greenPredecessor(history, [firstRun(red, 9005)]), /no new shipping range/);
  assert.throws(() => greenPredecessor(history, [firstRun(nearest, 9006, { event: 'pull_request' })]), /No green full CI run/);
});

test('HS2-H21PJS groups ordered shipping commits and exposes unqualified records', ROOT_TEST_OPTIONS, () => {
  const lookups = [];
  const result = rangeManifest({
    green: firstRun(SHA('1'), 9000), red: firstRun(SHA('5'), 9001), projectId: 'fixture-checkout', connection: 'fixture-connection',
    commits: [
      { sha: SHA('2'), subject: 'TS-AAA000 Implement the behavior' },
      { sha: SHA('3'), subject: 'Unowned maintenance mentions TS-AAA000 later' },
      { sha: SHA('4'), subject: 'TS-AAA000 Add evidence' },
      { sha: SHA('5'), subject: 'TS-AAA001 Missing source record' },
    ],
    resolveTicket(slug) { lookups.push(slug); return slug === 'TS-AAA000' ? { id: 'fixture-native' } : null; },
  });
  assert.deepEqual(lookups, ['TS-AAA000', 'TS-AAA001']);
  assert.deepEqual(result.manifest.tickets, [{
    slug: 'TS-AAA000', ticket: { project_id: 'fixture-checkout', connection_id: 'fixture-connection', native_id: 'fixture-native' },
    shipping_commits: [SHA('2'), SHA('4')], source_commits: [],
  }]);
  assert.deepEqual(result.skipped, [
    { sha: SHA('3'), reason: 'no-slug-first-subject' },
    { sha: SHA('5'), slug: 'TS-AAA001', reason: 'ticket-not-found-in-linked-store' },
  ]);
});

test('HS2-H21PJS attributes a synthetic red main range and records one real report',
  { ...ROOT_TEST_OPTIONS, skip: existsSync(cliBinary) ? false : `no hotsheet-cli at ${cliBinary}` },
  (t) => {
    const root = mkdtempSync(join(tmpdir(), 'hs2-h21pjs-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const project = join(root, 'project');
    const store = join(root, 'store');
    const home = join(root, 'home');
    for (const directory of [project, store, home]) mkdirSync(directory);
    const env = withoutGitRepositoryEnv({
      PATH: process.env.PATH, HOTSHEET_HOME: home, HOTSHEET_NATIVE_SECRETS: 'deny',
      GIT_AUTHOR_NAME: 'Synthetic Fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
      GIT_COMMITTER_NAME: 'Synthetic Fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
      GIT_CONFIG_GLOBAL: join(home, 'gitconfig'), GIT_CONFIG_NOSYSTEM: '1',
    });
    const local = (file, args, cwd = project, input) => spawnSync(file, args, { cwd, encoding: 'utf8', env, input });
    const checked = (file, args) => {
      const result = local(file, args);
      assert.equal(result.status, 0, result.stderr || result.stdout);
      return result.stdout.trimEnd();
    };
    const hs = (...args) => checked(cliBinary, ['-C', store, ...args]);
    const git = (...args) => checked('git', args);
    const commit = (subject, file, contents) => {
      mkdirSync(dirname(join(project, file)), { recursive: true });
      writeFileSync(join(project, file), contents);
      git('add', '--', file);
      git('commit', '-qm', subject);
      return git('rev-parse', 'HEAD');
    };
    hs('init', '--prefix', 'TS');
    git('init', '-qb', 'main');
    git('remote', 'add', 'origin', 'git@github.com:synthetic/attribution.git');
    const checkout = JSON.parse(hs('checkout', 'register', project, '--store', store));
    hs('coordination', '--project', project, 'development-strategy-set', '--preset', 'ci-first');
    const newTicket = (title) => /Created (\S+)/.exec(hs('new', '--title', title, '--category', 'feature'))[1];
    const suspect = newTicket('Synthetic suspect');
    const reporter = newTicket('Synthetic maintainers report');
    const path = 'crates/demo-core/src/parser.rs';
    const green = commit('Synthetic starting tree', path, 'pub fn parse() -> bool { true }\n');
    const first = commit(`${suspect} Add the first shipping change`, path, 'pub fn parse() -> bool { false }\n');
    const skipped = commit('Synthetic unowned metadata', 'README.md', 'Synthetic data.\n');
    const red = commit(`${suspect} Add the second shipping change`, path, 'pub fn parse() -> bool { false /* synthetic */ }\n');
    const future = commit('Synthetic later change', path, 'pub fn parse() -> bool { true /* later */ }\n');
    git('update-ref', 'refs/remotes/origin/main', future);
    const originalIndex = readFileSync(join(project, '.git/index'));
    const redRecord = firstRun(red, 9001, { conclusion: 'failure', createdAt: '2026-01-02T00:00:00Z' });
    const gitHub = (drift, workflowName = 'CI') => {
      let reviewedReads = 0;
      return (file, args, cwd, input) => {
        if (file !== 'gh') {
          if (file === 'git' && args.includes('ls-files')) {
            assert.notEqual(cwd, project);
            assert.match(readFileSync(join(cwd, path), 'utf8'), /false \/\* synthetic \*\//);
          }
          return local(file, args, cwd, input);
        }
        assert.deepEqual(args.slice(-2), ['--repo', 'synthetic/attribution']);
        if (args[1] === 'download') return { status: 1, stdout: '', stderr: '' };
        if (args[1] === 'list') return { status: 0, stdout: JSON.stringify([
          firstRun(future, 9002, { createdAt: '2026-01-03T00:00:00Z' }), firstRun(green, 9000),
        ]) };
        assert.equal(args[1], 'view');
        if (args[2] === '9000') return { status: 0, stdout: JSON.stringify(firstRun(green, 9000)) };
        assert.equal(args[2], '9001');
        if (args.includes('--log-failed')) return { status: 0, stdout: [
          'Tests\tRun\t2026-01-02T00:00:00Z         FAIL [   0.120s] demo-core parser::tests::parses_header',
          'Tests\tRun\t2026-01-02T00:00:01Z ##[error]Process completed with exit code 100.',
        ].join('\n') };
        if (args[args.indexOf('--json') + 1].includes('workflowName')) reviewedReads += 1;
        return { status: 0, stdout: JSON.stringify({ ...redRecord, workflowName, attempt: drift && reviewedReads > 1 ? 2 : 1 }) };
      };
    };
    const args = ['--project', project, '--store', store, '--cli', cliBinary, '--run', '9001', '--actor-role', 'ai', '--actor-id', 'synthetic-h21pjs'];
    const run = (extra, drift = false) => ciFirstAttribution([...args, ...extra], { run: gitHub(drift), log() {} });
    const dry = run(['--dry-run']);
    assert.equal(dry.range.green, green);
    assert.equal(dry.range.red, red);
    assert.deepEqual(dry.skipped, [{ sha: skipped, reason: 'no-slug-first-subject' }]);
    assert.deepEqual(dry.manifest.tickets[0].shipping_commits, [first, red]);
    assert.equal(dry.manifest.tickets[0].ticket.project_id, checkout.id);
    assert.equal(dry.proposals[0].identity, 'nextest:demo-core parser::tests::parses_header');
    const explicit = run(['--dry-run', '--report-to', reporter, '--green-run', '9000']);
    assert.equal(explicit.range.green, green);
    assert.equal(explicit.reportNote, undefined);
    assert.doesNotMatch(hs('ls', '--tag', TAG), /TS-/);
    assert.throws(() => ciFirstAttribution([...args, '--report-to', reporter], { run: gitHub(false, 'CI quick'), log() {} }), /completed red full CI/);
    assert.throws(() => run(['--report-to', reporter], true), /changed before recording/);
    assert.doesNotMatch(hs('ls', '--tag', TAG), /TS-/);
    const firstResult = run(['--report-to', reporter]);
    assert.equal(firstResult.filed[0].action, 'created');
    assert.equal(firstResult.reportNote, 'recorded');
    const repeat = run(['--report-to', reporter]);
    assert.equal(repeat.filed[0].action, 'existing');
    assert.equal(repeat.reportNote, 'existing');
    const marker = `ci-first-attribution: 9001:1:${red}`;
    assert.equal(hs('show', reporter).split('\n').filter((line) => line === marker).length, 1);
    assert.equal(git('rev-parse', 'HEAD'), future);
    assert.deepEqual(readFileSync(join(project, '.git/index')), originalIndex);
  },
);

function bisectFixture(t) {
  const base = mkdtempSync(join(tmpdir(), 'hs2-9phhhs-'));
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const project = join(base, 'project');
  const store = join(base, 'store');
  const home = join(base, 'home');
  for (const path of [project, store, home]) mkdirSync(path);
  const env = withoutGitRepositoryEnv({
    PATH: process.env.PATH,
    HOME: home,
    TMPDIR: join(base, 'scratch'),
    HOTSHEET_HOME: home,
    HOTSHEET_ACTOR_ROLE: 'ai',
    HOTSHEET_ACTOR_ID: 'synthetic-ci-bisect',
    HOTSHEET_NATIVE_SECRETS: 'deny',
    GIT_AUTHOR_NAME: 'Synthetic Fixture',
    GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
    GIT_COMMITTER_NAME: 'Synthetic Fixture',
    GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
    GIT_CONFIG_GLOBAL: join(home, 'gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
  });
  mkdirSync(env.TMPDIR);
  const git = (...args) => execFileSync('git', args, { cwd: project, env, encoding: 'utf8' }).trimEnd();
  const commit = (message) => {
    git('commit', '-qm', message);
    return git('rev-parse', 'HEAD');
  };
  const file = 'case.test.mjs';
  const name = 'a named local scenario';
  const writeCase = (winner) => writeFileSync(join(project, file), [
    'import test from "node:test";',
    'import assert from "node:assert/strict";',
    `test(${JSON.stringify(name)}, () => { assert.equal(process.env.HOTSHEET_SERVER, undefined); assert.equal(${winner}, true); });`,
    'test("unrelated case must stay filtered", () => { throw new Error("synthetic unwanted case"); });',
  ].join('\n'));
  git('init', '-qb', 'main');
  writeCase(true);
  git('add', '--', file);
  const good = commit('Synthetic baseline');
  writeFileSync(join(project, 'README.md'), 'Synthetic independent change\n');
  git('add', '--', 'README.md');
  const prior = commit('Synthetic unrelated shipping change');
  writeCase(false);
  git('add', '--', file);
  const bad = commit('Synthetic case starts failing');
  writeFileSync(join(project, 'README.md'), 'Synthetic last change\n');
  git('add', '--', 'README.md');
  const head = commit('Synthetic shipping head');
  writeFileSync(join(project, 'README.md'), 'Synthetic unrelated staged work\n');
  git('add', '--', 'README.md');
  const index = readFileSync(join(project, '.git/index'));
  const manifest = {
    version: 1, batch_id: 'synthetic-batch', project_id: 'synthetic-project', shipping_sha: head,
    tickets: [prior, bad, head].map((sha, index) => ({
      slug: `TS-AAA00${index}`, ticket: { connection_id: 'synthetic-connection', native_id: `synthetic-ticket-${index}` },
      source_commits: [sha], shipping_commits: [sha],
    })),
  };
  const path = join(base, 'manifest.json');
  const writeManifest = (value) => writeFileSync(path, JSON.stringify(value));
  writeManifest(manifest);
  const check = `node-test:${file} > ${name}`;
  const run = (extra = [], identity = check) => spawnSync(process.execPath, [
    join(here, 'ci-bisect.mjs'), '--manifest', path, '--project', project, '--check', identity, ...extra,
  ], { cwd: base, env: { ...env, HOTSHEET_SERVER: 'synthetic-live-locator-must-be-cleared' }, encoding: 'utf8', timeout: 45_000 });
  return { base, project, store, env, git, index, check, good, prior, bad, head, manifest, writeManifest, run };
}

test('HS2-9PHHHS replays one real Node case in a disposable linear batch checkout', ROOT_TEST_OPTIONS, (t) => {
  const fixture = bisectFixture(t);
  const ran = fixture.run();
  assert.equal(ran.status, 0, ran.stderr || ran.stdout);
  const result = JSON.parse(ran.stdout);
  assert.equal(result.status, 'first-bad');
  assert.equal(result.sha, fixture.bad);
  assert.equal(result.previous, fixture.prior);
  assert.equal(result.ticket, 'TS-AAA001');
  assert.equal(result.recorded, null);
  assert.deepEqual(result.checked.map(({ sha, outcome }) => [sha, outcome]), [
    [fixture.good, 'pass'], [fixture.head, 'fail'], [fixture.prior, 'pass'], [fixture.bad, 'fail'],
  ]);
  assert.equal(fixture.git('rev-parse', 'HEAD'), fixture.head);
  assert.deepEqual(readFileSync(join(fixture.project, '.git/index')), fixture.index);
  assert.equal(fixture.git('for-each-ref', '--format=%(refname)'), 'refs/heads/main');
  assert.equal(fixture.git('remote'), '');
});

test('HS2-9PHHHS rejects a manifest gap and reports an absent named test as inconclusive', ROOT_TEST_OPTIONS, (t) => {
  const fixture = bisectFixture(t);
  const absent = fixture.run([], 'node-test:case.test.mjs > missing synthetic case');
  assert.equal(absent.status, 2, absent.stderr);
  assert.equal(JSON.parse(absent.stdout).checked[0].outcome, 'unknown');
  fixture.writeManifest({ ...fixture.manifest, tickets: fixture.manifest.tickets.filter((_, index) => index !== 1) });
  const gap = fixture.run();
  assert.equal(gap.status, 1, gap.stderr);
  assert.match(gap.stderr, /contiguous, merge-free range/);
  assert.throws(() => parseCheck('node-test:../outside.test.mjs > claim'), /portable path/);
  assert.throws(() => parseCheck('nextest:demo::target ) | all()'), /portable path/);
  const reported = 'node-test:/synthetic/ci/checkout/case.test.mjs > a named local scenario';
  assert.equal(parseCheck(reported, 'case.test.mjs').test, reported.slice('node-test:'.length));
  assert.throws(() => parseCheck(reported, 'different.test.mjs'), /portable path/);
});

test('HS2-9PHHHS an interrupted runner does not establish a failing boundary', ROOT_TEST_OPTIONS, (t) => {
  const fixture = bisectFixture(t);
  const result = fixture.run(['--timeout-ms', '5']);
  assert.equal(result.status, 2, result.stderr);
  assert.match(JSON.parse(result.stdout).checked[0].reason, /runner was interrupted/);
  assert.equal(fixture.git('rev-parse', 'HEAD'), fixture.head);
});

test('HS2-9PHHHS a retry-assisted pass stays inconclusive', ROOT_TEST_OPTIONS, (t) => {
  const directory = mkdtempSync(join(tmpdir(), 'hs2-9phhhs-attempts-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const report = join(directory, 'case.json');
  const run = { status: 0 };
  const module = { type: 'module', moduleId: join(directory, 'case.test.js') };
  const suite = { type: 'suite', name: 'suite', parent: module };
  const vitest = parseCheck('vitest:case.test.js > suite mapped test');
  const fixture = {
    ...module,
    children: { allTests: () => [{
      name: 'mapped test', parent: suite, result: () => ({ state: 'passed' }),
      diagnostic: () => ({ retryCount: 1, repeatCount: 0 }),
    }] },
  };
  writeFileSync(report, JSON.stringify(bisectVitestReport([fixture], [], 'passed')));
  assert.match(outcomeFromRun(vitest, run, directory, report).reason, /one finished attempt/);

  const playwright = parseCheck('playwright:case.spec.js › mapped test');
  writeFileSync(report, JSON.stringify({ suites: [{ specs: [{
    file: 'case.spec.js', line: 10, title: 'mapped test', tests: [{
      status: 'flaky', expectedStatus: 'passed', results: [{ status: 'failed' }, { status: 'passed' }],
    }],
  }] }] }));
  assert.match(outcomeFromRun(playwright, run, directory, report).reason, /one finished attempt/);
});

test('HS2-9PHHHS stops on an unknown intermediate result', ROOT_TEST_OPTIONS, async () => {
  const result = await bisectBatch({ base: 'base', head: 'head', commits: [
    { sha: 'middle', ticket: 'TS-A' }, { sha: 'head', ticket: 'TS-B' },
  ] }, async (sha) => ({ outcome: { base: 'pass', head: 'fail', middle: 'unknown' }[sha] }));
  assert.equal(result.status, 'inconclusive');
  assert.equal(result.checked.at(-1).sha, 'middle');
});

test('HS2-9PHHHS records one idempotent finding on the matching real attribution follow-up',
  { ...ROOT_TEST_OPTIONS, skip: existsSync(cliBinary) ? false : `no hotsheet-cli at ${cliBinary}` },
  (t) => {
    const fixture = bisectFixture(t);
    const hs = (...args) => execFileSync(cliBinary, ['-C', fixture.store, ...args], {
      cwd: fixture.base, env: fixture.env, encoding: 'utf8', stdio: 'pipe',
    });
    hs('init', '--prefix', 'TS');
    const key = failureKey('9001', { framework: 'node-test', kind: 'test', test: fixture.check.slice('node-test:'.length) });
    const created = hs('new', '--title', 'Synthetic attributed case', '--category', 'bug', '--details', [
      'Synthetic failure for the on-demand replay test.', '',
      `- **Batch:** \`${fixture.manifest.batch_id}\``, '', `${MARKER} ${key}`,
    ].join('\n'));
    const slug = /Created (\S+)/.exec(created)[1];
    const args = ['--follow-up', slug, '--store', fixture.store, '--cli', cliBinary, '--run-id', '9001'];
    const first = fixture.run(args);
    assert.equal(first.status, 0, first.stderr || first.stdout);
    assert.equal(JSON.parse(first.stdout).recorded, 'recorded');
    const again = fixture.run(args);
    assert.equal(again.status, 0, again.stderr || again.stdout);
    assert.equal(JSON.parse(again.stdout).recorded, 'existing');
    const wrong = fixture.run([...args.slice(0, -1), '9002']);
    assert.equal(wrong.status, 1, wrong.stderr);
    assert.match(wrong.stderr, /follow-up does not match/);
    const ticket = hs('show', slug);
    assert.equal(ticket.match(/^ci-bisect: /gm)?.length, 1);
    assert.match(ticket, new RegExp(fixture.bad));
  },
);

test(
  'HS2-HAHX20 end to end: files follow-ups once, links suspects, and a re-run changes nothing',
  { ...ROOT_TEST_OPTIONS, skip: existsSync(cliBinary) ? false : `no hotsheet-cli at ${cliBinary}; build it or set HS2_HOTSHEET_CLI` },
  () => {
    const base = mkdtempSync(join(tmpdir(), 'hs2-hahx20-e2e-'));
    try {
      const home = join(base, 'home');
      const store = join(base, 'store');
      const project = join(base, 'project');
      for (const dir of [home, store, project]) mkdirSync(dir, { recursive: true });
      const env = withoutGitRepositoryEnv({
        PATH: process.env.PATH,
        HOME: home,
        HOTSHEET_HOME: home,
        HOTSHEET_ACTOR_ROLE: 'ai',
        HOTSHEET_ACTOR_ID: 'hs2-hahx20-test',
        GIT_AUTHOR_NAME: 'Hot Sheet Test',
        GIT_AUTHOR_EMAIL: 'test@invalid.example',
        GIT_COMMITTER_NAME: 'Hot Sheet Test',
        GIT_COMMITTER_EMAIL: 'test@invalid.example',
        GIT_CONFIG_GLOBAL: join(home, 'gitconfig'),
        GIT_CONFIG_NOSYSTEM: '1',
      });
      const hs = (...args) =>
        execFileSync(cliBinary, ['-C', store, ...args], {
          cwd: base,
          env,
          encoding: 'utf8',
          stdio: ['pipe', 'pipe', 'pipe'],
        });
      hs('init', '--prefix', 'TS');
      for (const [path, text] of Object.entries(SOURCES)) {
        mkdirSync(dirname(join(project, path)), { recursive: true });
        writeFileSync(join(project, path), text);
      }
      execFileSync('git', ['init', '-q', '-b', 'main'], { cwd: project, env });
      execFileSync('git', ['add', '.'], { cwd: project, env });
      const projectId = JSON.parse(hs('checkout', 'register', project, '--store', store)).id;
      const suspects = ['Synthetic suspect A', 'Synthetic suspect B', 'Synthetic suspect C'].map((title) => {
        const slug = /Created (\S+)/.exec(hs('new', '--title', title, '--category', 'feature'))[1];
        return { slug, id: /^id: (\S+)$/m.exec(hs('show', slug))[1] };
      });
      const connection = storeConnection(store);
      const manifest = manifestFor([A, B, C]);
      manifest.project_id = projectId;
      manifest.tickets.forEach((entry, index) => {
        entry.slug = suspects[index].slug;
        entry.ticket = { project_id: projectId, connection_id: connection, native_id: suspects[index].id };
      });
      writeFileSync(join(base, 'manifest.json'), JSON.stringify(manifest));
      const attribute = (...extra) => {
        const result = spawnSync(
          process.execPath,
          [
            join(here, 'ci-failure-attribution.mjs'),
            '--manifest',
            join(base, 'manifest.json'),
            '--project',
            project,
            '--store',
            store,
            '--cli',
            cliBinary,
            '--log',
            join(fixtures, 'e2e.log'),
            '--earlier-log',
            join(fixtures, 'attempt-1.log'),
            '--run-id',
            '9001',
            '--run-url',
            'https://ci.invalid/runs/9001',
            ...extra,
          ],
          { cwd: base, env, encoding: 'utf8' },
        );
        assert.equal(result.status, 0, result.stderr);
        return JSON.parse(result.stdout);
      };

      const dry = attribute('--dry-run');
      assert.equal(dry.dryRun, true);
      assert.equal(dry.filed, undefined);
      assert.doesNotMatch(hs('ls', '--tag', TAG), /TS-/);

      const first = attribute();
      const failures = first.proposals.filter((proposal) => proposal.kind === 'failure');
      assert.deepEqual(failures.map((proposal) => proposal.identity).sort(), [
        'nextest:demo-core parser::tests::parses_header',
        'playwright:tests/board.spec.ts › board › opens a card',
        'vitest:src/widget.test.ts > widget > renders the label',
      ]);
      assert.equal(first.proposals.filter((proposal) => proposal.kind === 'flaky').length, 3);
      // HS2-VQTY1N: the real command preserves an unwrapped project label's file/import signal.
      const vitest = failures.find((proposal) => proposal.identity.startsWith('vitest:'));
      assert.equal(vitest.suspects[0].slug, suspects[0].slug);
      assert.equal(vitest.suspects[0].signal, 'imports_changed');
      assert.doesNotMatch(vitest.details, /SYNTHETIC_PRIVATE_DIAGNOSTIC/);
      // The real exercise index ties the browser failure to the ticket that changed its component.
      const browser = failures.find((proposal) => proposal.identity.startsWith('playwright:'));
      assert.equal(browser.suspects[0].slug, suspects[1].slug);
      assert.equal(browser.suspects[0].signal, 'exercised_by_spec');
      assert.ok(first.filed.every((outcome) => outcome.action === 'created' && outcome.unsupported.length === 0));
      const listed = hs('ls', '--tag', TAG).match(/TS-[A-Z0-9]{6}/g);
      assert.equal(listed.length, first.proposals.length);

      const followUp = hs('show', first.filed[0].slug);
      assert.match(followUp, /^category: bug$/m);
      assert.match(followUp, /^priority: high$/m);
      assert.match(followUp, new RegExp(`${MARKER} ${first.filed[0].key}`));
      const suspectB = hs('show', suspects[1].slug);
      const namingB = first.filed.filter((outcome) => outcome.links.includes(suspects[1].slug));
      assert.equal(namingB.length, 3);
      for (const outcome of namingB) assert.match(suspectB, new RegExp(`${MARKER} ${outcome.key}`));
      assert.equal((suspectB.match(/^ {2}connection_id: /gm) ?? []).length, namingB.length);

      const second = attribute();
      assert.ok(second.filed.every((outcome) => outcome.action === 'existing' && outcome.notes.length === 0));
      assert.equal(hs('ls', '--tag', TAG).match(/TS-[A-Z0-9]{6}/g).length, listed.length);
      assert.equal(hs('show', suspects[1].slug), suspectB);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  },
);
