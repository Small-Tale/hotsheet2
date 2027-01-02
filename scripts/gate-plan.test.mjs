// HS2-FCCRCK: the shadow gate planner. Synthetic Git repositories only; nothing here runs the real gate.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  classifyPath,
  collect,
  execute,
  main,
  narrowedToolingCommand,
  parseCheckScript,
  plan,
  ROOT_POLICY_TESTS,
  ROOT_TEST_FIXTURES,
  ROOT_TOOLING_TESTS,
  rootTestReadStage,
  stageGroup,
  WEB_SPEC_POLICY_TESTS,
  webPolicyTestStage,
  walksSourceTree,
  rustSourcePolicyStage,
  rustWorkspacePolicyStage,
  webTestReads,
} from './gate-plan.mjs';
import { selectBudget, staticCheckStage } from './gate-budget.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const realCheck = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'check-full.sh'), 'utf8');
const stages = parseCheckScript(realCheck);
// Package edges alone; HS2-WC74CR covers the recorded root-test fixtures separately.
const noFixtures = { directories: {}, fixtures: {} };
const selectedGroups = (changes, fixtures = noFixtures) => {
  const result = plan({ stages, changes, fixtures });
  return {
    mode: result.mode,
    groups: [...new Set(result.stages.filter((s) => s.selected).map((s) => s.group))].sort(),
  };
};

test('HS2-FCCRCK reads every stage of the real scripts/check.sh and classifies each one', ROOT_TEST_OPTIONS, () => {
  assert.equal(stages.length, 21); // HS2-140YMZ adds the early route/OpenAPI check after HS2-PQVRR1 coverage.
  assert.deepEqual(
    stages.filter((stage) => stageGroup(stage) === undefined),
    [],
    'a new or renamed gate stage must be classified before the planner can omit anything',
  );
  assert.deepEqual([...new Set(stages.map(stageGroup))].sort(), [
    'always',
    'migrator',
    'rust',
    'spike',
    'tooling',
    'web',
    'web_lint',
  ]);
});

test('HS2-FCCRCK an unclassified gate stage forces the full gate', ROOT_TEST_OPTIONS, () => {
  const extended = parseCheckScript(`${realCheck}\ncargo deny check\n`);
  const result = plan({ stages: extended, changes: ['clients/web/src/app.ts'] });
  assert.equal(result.mode, 'full');
  assert.match(result.fallback.join('\n'), /unclassified gate stage: \. cargo deny check/);
  assert.throws(() => parseCheckScript('(\n  cd clients/web\n  npm test\n)\n'), /Unrecognized gate subshell/);
  assert.throws(() => parseCheckScript(`${realCheck}\npython3 unexpected.py\n`), /Unrecognized gate statement/);
});

test('HS2-FCCRCK selects each package and its dependents from source-derived edges', ROOT_TEST_OPTIONS, () => {
  const always = ['always'];
  assert.deepEqual(selectedGroups(['clients/web/src/app.ts']), {
    mode: 'selected',
    groups: [...always, 'web', 'web_lint'].sort(),
  });
  assert.deepEqual(selectedGroups(['docs/06-clients.md']), { mode: 'selected', groups: ['always', 'web'] });
  assert.deepEqual(selectedGroups(['crates/hotsheet-cli/src/lib.rs']), {
    mode: 'selected',
    groups: ['always', 'migrator', 'rust', 'web'],
  });
  assert.deepEqual(selectedGroups(['spikes/kerf-webawesome/src/main.ts']), {
    mode: 'selected',
    groups: ['always', 'spike', 'web'],
  });
  assert.deepEqual(selectedGroups(['migrator/src/export.mjs']), {
    mode: 'selected',
    groups: ['always', 'migrator', 'rust', 'web'],
  });
  // Cross-package edges the path prefix alone would miss.
  assert.deepEqual(selectedGroups(['clients/web/public/favicon-32.png']).groups, ['always', 'rust', 'web', 'web_lint']);
  assert.deepEqual(selectedGroups(['plugins/shared/visual-qa.md']).groups, ['always', 'rust']);
  assert.deepEqual(selectedGroups(['.claude/skills/hotsheet/SKILL.md']).groups, ['always', 'rust']);
  assert.deepEqual(selectedGroups(['docs/contracts/api.json']).groups, ['always', 'web']);
  assert.deepEqual(selectedGroups(['docs/ux-components.md']).groups, ['always', 'web', 'web_lint']);
});

test('HS2-TSP3J8 classifies the exact developer guide and preserves its declared readers', ROOT_TEST_OPTIONS, () => {
  const entry = 'src/README.md';
  const webGuide = 'clients/web/src/README.md';
  assert.deepEqual(selectedGroups([entry]), { mode: 'selected', groups: ['always'] });
  assert.deepEqual(selectedGroups([entry, webGuide], ROOT_TEST_FIXTURES), {
    mode: 'selected',
    groups: ['always', 'tooling', 'web', 'web_lint'],
  });

  const fixtures = { directories: {}, fixtures: { [entry]: ['local-gate'] } };
  assert.deepEqual(selectedGroups([entry], fixtures), { mode: 'selected', groups: ['always', 'tooling'] });
  const readerCheck = rootTestReadStage([entry], fixtures);
  assert.equal(readerCheck?.force, true);
  assert.equal(
    readerCheck?.command,
    'node --test --import ./scripts/root-test-reads-preload.mjs scripts/local-gate.test.mjs',
  );

  const unknown = plan({ stages, changes: ['src/runner.ts'] });
  assert.equal(unknown.mode, 'full');
  assert.deepEqual(unknown.fallback, ['src/runner.ts: unclassified path']);
});

test(
  'HS2-21E0KN narrows only exact attribution input changes and keeps their real readers mandatory',
  ROOT_TEST_OPTIONS,
  () => {
    const parser = 'scripts/ci-failure-parse.mjs';
    const attribution = 'scripts/ci-failure-attribution.mjs';
    const e2eLog = 'scripts/fixtures/ci-failure-attribution/e2e.log';
    const preload = 'node --test --import ./scripts/root-test-reads-preload.mjs';
    for (const [path, tests] of [
      [parser, ['ci-failure-parse', 'ci-failure-attribution', 'platform-failure-report']],
      [attribution, ['ci-failure-attribution']],
      // HS2-MQ5MMQ: the cleanup policy scans both test source files.
      ['scripts/ci-failure-parse.test.mjs', ['ci-failure-parse', 'script-test-temp-cleanup']],
      ['scripts/ci-failure-attribution.test.mjs', ['ci-failure-attribution', 'script-test-temp-cleanup']],
      [e2eLog, ['ci-failure-attribution']],
      ['scripts/fixtures/ci-failure-attribution/attempt-1.log', ['ci-failure-parse', 'ci-failure-attribution']],
      ['scripts/fixtures/ci-failure-attribution/attempt-2.log', ['ci-failure-parse', 'ci-failure-attribution']],
    ]) {
      assert.deepEqual(selectedGroups([path], ROOT_TEST_FIXTURES), { mode: 'selected', groups: ['always', 'tooling'] });
      const floor = rootTestReadStage([path]);
      assert.ok(staticCheckStage(floor), path);
      const command = `${preload} ${tests.map((name) => `scripts/${name}.test.mjs`).join(' ')}`;
      assert.equal(floor.command, command, path);
      const selected = plan({ stages, changes: [path] });
      assert.equal(selected.stages.find((stage) => stage.group === 'tooling').command, command, path);
      assert.ok(
        selected.stages.filter((stage) => stage.group === 'always').every((stage) => stage.selected),
        path,
      );
    }
    for (const unrelated of [
      'scripts/ci-first-attribution.mjs',
      'scripts/ci-bisect.mjs',
      'scripts/root-test-fixtures.json',
      'scripts/fixtures/ci-failure-attribution/new.log',
      '.github/workflows/ci.yml',
    ])
      assert.equal(plan({ stages, changes: [parser, unrelated] }).mode, 'full', unrelated);
    assert.equal(plan({ stages, changes: [parser], fixtures: noFixtures }).mode, 'full');
    const unknownReader = { directories: {}, fixtures: { [parser]: ['missing-root-test'] } };
    assert.equal(plan({ stages, changes: [parser], fixtures: unknownReader }).mode, 'full');
    assert.equal(plan({ stages, changes: [parser], fallback: ['explicit full local gate'] }).mode, 'full');
    assert.deepEqual(selectedGroups([parser, 'docs/TEST-COVERAGE.md'], ROOT_TEST_FIXTURES), {
      mode: 'selected',
      groups: ['always', 'tooling', 'web'],
    });
  },
);

test(
  'HS2-FCCRCK falls back to the full gate for gate, config, lock, toolchain, guidance and unknown paths',
  ROOT_TEST_OPTIONS,
  () => {
    for (const path of [
      'scripts/check.sh',
      'scripts/gate-plan.mjs',
      'scripts/gate-budget.json',
      '.githooks/pre-push',
      '.github/workflows/ci.yml',
      'Cargo.lock',
      'Cargo.toml',
      'rust-toolchain.toml',
      '.cargo/config.toml',
      'clients/web/package.json',
      'clients/web/package-lock.json',
      'migrator/package-lock.json',
      'package.json',
      'AGENTS.md',
      '.rulesync/rules/project-local.md',
      'guidance/ai-playbook.lock.json',
      'clients/web/src-tauri/src/main.rs',
      'clients/web/scripts/format-sources.mjs',
      '.gitignore',
      'Makefile',
    ]) {
      const { groups, reason } = classifyPath(path);
      assert.equal(groups, 'full', path);
      const result = plan({ stages, changes: ['clients/web/src/app.ts', path] });
      assert.equal(result.mode, 'full', path);
      assert.ok(
        result.stages.every((stage) => stage.selected),
        path,
      );
      assert.ok(
        result.fallback.some((line) => line.startsWith(`${path}: ${reason}`)),
        path,
      );
    }
    assert.equal(plan({ stages, changes: [] }).mode, 'full', 'no changes cannot justify omitting anything');
    assert.equal(plan({ stages, changes: ['crates/x.rs'], fallback: ['base cannot be resolved'] }).mode, 'full');
  },
);

test('HS2-FCCRCK lists every omitted stage with its reason and keeps repository-wide checks', ROOT_TEST_OPTIONS, () => {
  const result = plan({ stages, changes: ['clients/web/src/app.ts'], fixtures: noFixtures });
  const omitted = result.stages.filter((stage) => !stage.selected);
  assert.deepEqual(
    omitted.map((stage) => stage.command),
    [
      'cargo lint',
      'node scripts/windows-cfg-check.mjs',
      'cargo nextest run --all-features --status-level leak',
      'node --test --import ./scripts/root-test-reads-preload.mjs scripts/test-quiet.test.mjs scripts/test-profile.test.mjs scripts/gate-timings.test.mjs scripts/gate-review.test.mjs scripts/playwright-retries.test.mjs scripts/ci-gate.test.mjs scripts/ci-cadence.test.mjs scripts/ci-completion-proposal.test.mjs scripts/verified-worktree-cleanup.test.mjs scripts/ci-failure-parse.test.mjs scripts/ci-failure-attribution.test.mjs scripts/failing-test-coverage.test.mjs scripts/integration-record.test.mjs scripts/gate-plan.test.mjs scripts/gate-edge-plan.test.mjs scripts/gate-budget.test.mjs scripts/gate-test-plan.test.mjs scripts/gate-case-rerun.test.mjs scripts/gate-ticket-profile.test.mjs scripts/local-gate.test.mjs scripts/stage-lifetime.test.mjs scripts/job-progress.test.mjs scripts/installed-dependencies.test.mjs scripts/git-hooks.test.mjs scripts/windows-crt-directives.test.mjs scripts/windows-crt-link-correlation.test.mjs scripts/throughput-baseline.test.mjs scripts/main-integration-options.test.mjs scripts/main-integration-authority.test.mjs scripts/main-integration-window.test.mjs scripts/integration-batch.test.mjs scripts/macos-dev-signing.test.mjs scripts/platform-failure-report.test.mjs scripts/platform-matrix.test.mjs scripts/browser-engines.test.mjs scripts/root-test-reads.test.mjs scripts/rust-workspace-policies.test.mjs scripts/windows-cfg-check.test.mjs scripts/script-test-temp-cleanup.test.mjs scripts/release.test.mjs scripts/release-version.test.mjs scripts/release-notes.test.mjs scripts/release-platform-gate.test.mjs scripts/release-artifact-manifest.test.mjs scripts/release-native.test.mjs scripts/release-artifacts.test.mjs scripts/release-licenses.test.mjs scripts/release-assemble.test.mjs scripts/release-notarize.test.mjs scripts/release-workflow.test.mjs scripts/ai-cli-matrix.test.mjs',
      'npm run lint',
      'npm run test:coverage',
      'npm run lint',
      'npm run typecheck',
      'npm run build',
    ],
  );
  assert.ok(omitted.every((stage) => /^no changed path reaches the \w+ group$/.test(stage.reasons[0])));
  for (const command of [
    'cargo fmt --all --check',
    'node --test scripts/verify-playwright-shards.test.mjs',
    'node scripts/check-test-coverage.mjs',
    'npm run format:sources:check',
    'npm run lint:web',
  ])
    assert.ok(result.stages.some((stage) => stage.command === command && stage.selected));
});

test('HS2-3ZJBRM scopes web lint and script-local tests by declared inputs', ROOT_TEST_OPTIONS, () => {
  const selected = (paths, command) => {
    const result = plan({ stages, changes: paths, fixtures: noFixtures });
    return { mode: result.mode, stage: result.stages.find((stage) => stage.command === command) };
  };
  const webLint = 'npm run lint:web';
  const tooling = stages.find((stage) => stageGroup(stage) === 'tooling')?.command;
  assert.ok(tooling);
  for (const path of [
    'clients/web/src/app.ts',
    'clients/web/ai/component-catalog-extension.json',
    'clients/web/public/favicon-32.png',
    'docs/ux-components.md',
  ]) {
    assert.equal(selected([path], webLint).stage.selected, true, path);
    assert.equal(selected([path], tooling).stage.selected, false, path);
  }
  for (const path of ['crates/hotsheet-cli/src/lib.rs', 'docs/06-clients.md', 'migrator/src/export.mjs']) {
    assert.equal(selected([path], webLint).stage.selected, false, path);
    assert.equal(selected([path], tooling).stage.selected, false, path);
    assert.equal(selected([path], 'npm run format:sources:check').stage.selected, true, path);
  }
  for (const path of [
    'scripts/gate-plan.mjs',
    'clients/web/package.json',
    'clients/web/scripts/format-sources.mjs',
    '.prettierrc.json',
    'unknown/input.txt',
  ]) {
    assert.equal(selected([path], webLint).mode, 'full', path);
    assert.equal(selected([path], webLint).stage.selected, true, path);
    assert.equal(selected([path], tooling).stage.selected, true, path);
  }
  const changedTest = realCheck.replace('scripts/test-quiet.test.mjs', 'scripts/new-root-test.test.mjs');
  const drift = plan({ stages: parseCheckScript(changedTest), changes: ['docs/06-clients.md'] });
  assert.equal(drift.mode, 'full', 'an unreviewed root-test input must fail closed');
});

// HS2-WC74CR: gate-edge-plan.test.mjs reads crates/hotsheet-cli/src/broken_pipe.rs as a live fixture, and a
// change to that file selected the Rust, web and migrator groups but not the root tooling tests (HS2-3RTF0G).
test(
  'HS2-WC74CR selects the root tooling tests for a repository file they read as a fixture',
  ROOT_TEST_OPTIONS,
  () => {
    const tooling = stages.find((stage) => stageGroup(stage) === 'tooling');
    assert.ok(tooling);
    assert.match(tooling.command, /^node --test --import \.\/scripts\/root-test-reads-preload\.mjs /);
    assert.ok(
      (ROOT_TEST_FIXTURES.fixtures['crates/hotsheet-cli/src/broken_pipe.rs'] ?? []).includes('gate-edge-plan'),
      'the recorded manifest names the fixture gate-edge-plan.test.mjs reads',
    );
    const real = plan({ stages, changes: ['crates/hotsheet-cli/src/broken_pipe.rs'] });
    assert.equal(real.mode, 'selected');
    const stage = real.stages.find((entry) => entry.group === 'tooling' && entry.command.includes('--import'));
    assert.equal(stage.selected, true);
    // Only the test files that read the changed fixture run.
    const readers = ROOT_TEST_FIXTURES.fixtures['crates/hotsheet-cli/src/broken_pipe.rs'];
    assert.equal(
      stage.command,
      `node --test --import ./scripts/root-test-reads-preload.mjs ${ROOT_TOOLING_TESTS.filter((name) =>
        readers.includes(name),
      )
        .map((name) => `scripts/${name}.test.mjs`)
        .join(' ')}`,
    );
    assert.match(
      stage.reasons.join('\n'),
      /gate-edge-plan\.test\.mjs[^\n]* read it \(scripts\/root-test-fixtures\.json\)/,
    );
    assert.deepEqual(selectedGroups(['crates/hotsheet-cli/src/broken_pipe.rs'], ROOT_TEST_FIXTURES).groups, [
      'always',
      'migrator',
      'rust',
      'tooling',
      'web',
    ]);

    // A change with other tooling readers adds their files; one that reaches the whole group keeps the stage.
    const two = plan({
      stages,
      changes: ['crates/hotsheet-cli/src/broken_pipe.rs', 'clients/web/playwright.config.ts'],
    }).stages.find((entry) => entry.group === 'tooling' && entry.selected);
    assert.match(two.command, /scripts\/gate-edge-plan\.test\.mjs/);
    assert.match(two.command, /scripts\/browser-engines\.test\.mjs/);
    assert.doesNotMatch(two.command, /scripts\/test-quiet\.test\.mjs/);
    const whole = plan({ stages, changes: ['crates/hotsheet-cli/src/broken_pipe.rs', 'scripts/gate-plan.mjs'] });
    assert.equal(whole.mode, 'full');
    assert.ok(whole.stages.some((entry) => entry.command === tooling.command && entry.selected));
    assert.equal(narrowedToolingCommand(new Set(['not-a-root-test'])), null);

    const fixtures = {
      directories: { 'docs/indexed/': ['browser-engines'] },
      fixtures: { 'docs/synthetic.md': ['local-gate'], 'scripts/x.mjs': ['local-gate'] },
    };
    assert.deepEqual(classifyPath('docs/synthetic.md', fixtures).groups, ['web', 'tooling']);
    assert.deepEqual(classifyPath('docs/other.md', fixtures).groups, ['web'], 'an unread file keeps its package edges');
    assert.equal(classifyPath('scripts/x.mjs', fixtures).groups, 'full', 'a full-fallback path stays full');
    assert.equal(
      classifyPath('unknown/input.txt', { fixtures: { 'unknown/input.txt': ['local-gate'] } }).groups,
      'full',
    );
    // A declared directory covers a file added after the manifest was recorded.
    assert.deepEqual(classifyPath('docs/indexed/new.md', fixtures).readers, ['browser-engines']);
    const added = plan({ stages, changes: ['clients/web/src/new-module-hs2-wc74cr.ts'] }).stages.find(
      (entry) => entry.group === 'tooling' && entry.selected,
    );
    assert.equal(
      added?.command,
      'node --test --import ./scripts/root-test-reads-preload.mjs scripts/local-gate.test.mjs',
    );
  },
);

function repository(t) {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-fccrck-plan-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync('git', ['-C', repo, ...args], { env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' }).trim();
  git('init', '--quiet', '-b', 'main');
  git('config', 'user.email', 'synthetic@example.invalid');
  git('config', 'user.name', 'Synthetic');
  const write = (path, text) => {
    mkdirSync(dirname(join(repo, path)), { recursive: true });
    writeFileSync(join(repo, path), text);
  };
  write('scripts/check.sh', realCheck);
  write('scripts/check-full.sh', realCheck);
  write('clients/web/src/app.ts', 'export const app = 1;\n');
  write('crates/hotsheet-cli/src/lib.rs', 'pub fn cli() {}\n');
  git('add', '.');
  git('commit', '--quiet', '-m', 'base');
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  return { repo, git, write };
}

test(
  'HS2-FCCRCK collects committed, staged, unstaged, deleted and untracked changes and marks a dirty tree',
  ROOT_TEST_OPTIONS,
  (t) => {
    const { repo, git, write } = repository(t);
    write('clients/web/src/app.ts', 'export const app = 2;\n');
    git('commit', '--quiet', '-am', 'committed web change');
    const clean = collect(repo);
    assert.deepEqual(clean.changes, ['clients/web/src/app.ts']);
    assert.equal(clean.dirty, false);
    write('docs/new.md', 'untracked\n');
    git('rm', '--quiet', 'crates/hotsheet-cli/src/lib.rs');
    const dirty = collect(repo);
    assert.deepEqual(dirty.changes, ['clients/web/src/app.ts', 'crates/hotsheet-cli/src/lib.rs', 'docs/new.md']);
    assert.equal(dirty.dirty, true);
    const logs = [];
    main(['--json'], { repo, log: (line) => logs.push(line) });
    const report = JSON.parse(logs.join('\n'));
    assert.equal(report.verifiedTree, null, 'a dirty plan is never labelled as the verified HEAD tree');
    assert.ok(
      report.stages.find((stage) => stage.command === 'cargo lint').selected,
      'the deleted Rust file selects Rust',
    );
  },
);

test('HS2-21E0KN keeps renamed and deleted attribution inputs on full fallback', ROOT_TEST_OPTIONS, (t) => {
  const { repo, git, write } = repository(t);
  const parser = 'scripts/ci-failure-parse.mjs';
  const moved = 'scripts/parser-moved.mjs';
  write(parser, 'export const original = 1;\n');
  git('add', parser);
  git('commit', '--quiet', '-m', 'add known attribution input');
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  write(parser, 'export const original = 2;\n');
  const existing = collect(repo);
  assert.deepEqual(existing.changes, [parser]);
  assert.equal(plan({ stages, ...existing }).mode, 'selected');
  git('mv', parser, moved);
  const renamed = collect(repo);
  assert.deepEqual(renamed.changes, [parser, moved]);
  assert.equal(plan({ stages, ...renamed }).mode, 'full');
  git('rm', '--quiet', '-f', moved);
  const deleted = collect(repo);
  assert.deepEqual(deleted.changes, [parser]);
  assert.equal(plan({ stages, ...deleted }).mode, 'full');
  assert.ok(
    deleted.fallback.some((reason) => reason.startsWith(`${parser}:`)),
    'the missing known input fails closed',
  );
});

test(
  'HS2-FCCRCK uses the merge base, and an unknown or unrelated base forces the full gate',
  ROOT_TEST_OPTIONS,
  (t) => {
    const { repo, git, write } = repository(t);
    const base = git('rev-parse', 'HEAD');
    git('checkout', '--quiet', '-b', 'feature');
    write('clients/web/src/app.ts', 'export const app = 3;\n');
    git('commit', '--quiet', '-am', 'feature change');
    git('checkout', '--quiet', 'main');
    write('crates/hotsheet-cli/src/lib.rs', 'pub fn moved() {}\n');
    git('commit', '--quiet', '-am', 'main moved on');
    git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    git('checkout', '--quiet', 'feature');
    const state = collect(repo);
    assert.equal(state.base, base, 'the plan is relative to the merge base, not the moved main');
    assert.deepEqual(state.changes, ['clients/web/src/app.ts']);
    const missing = collect(repo, 'refs/remotes/origin/absent');
    assert.equal(missing.base, null);
    assert.equal(plan({ stages, changes: missing.changes, fallback: missing.fallback }).mode, 'full');
    const verified = [];
    main(['--json'], { repo, log: (line) => verified.push(line) });
    assert.equal(JSON.parse(verified.join('\n')).verifiedTree, git('rev-parse', 'HEAD^{tree}'));
  },
);

test(
  'HS2-FCCRCK execution runs selected stages in order and propagates the first failure or signal',
  ROOT_TEST_OPTIONS,
  () => {
    const selected = [
      { cwd: '.', command: 'first' },
      { cwd: '.', command: 'second' },
      { cwd: '.', command: 'third' },
    ];
    const seen = [];
    const failing = execute(selected, {
      runner: (stage) => {
        seen.push(stage.command);
        return { status: stage.command === 'second' ? 3 : 0 };
      },
    });
    assert.equal(failing.status, 3);
    assert.deepEqual(seen, ['first', 'second'], 'no stage runs after a failure');
    const interrupted = execute(selected, { runner: () => ({ status: null, signal: 'SIGINT' }) });
    assert.equal(interrupted.status, 128);
    assert.equal(interrupted.results.length, 1);
    assert.equal(execute(selected, { runner: () => ({ status: 0 }) }).status, 0);
  },
);

test('HS2-6PH6EV shadow execution reports only the executable and launch error code', ROOT_TEST_OPTIONS, (t) => {
  const { repo } = repository(t);
  const executable = join(repo, 'synthetic-missing-stage-shell');
  const outcome = spawnSync(executable, ['synthetic-private-arg'], {
    env: { SYNTHETIC_PROOF: 'synthetic-private-env' },
  });
  assert.equal(outcome.status, null);
  assert.equal(outcome.error.code, 'ENOENT');

  const stages = [{ cwd: '.', command: 'synthetic stage' }];
  const run = execute(stages, { repo, runner: () => outcome });
  const expected = 'Could not launch synthetic-missing-stage-shell (ENOENT).';
  assert.equal(run.status, 1);
  assert.equal(run.results[0].launchDiagnostic, expected);
  const lines = [];
  assert.equal(main(['--execute'], { repo, runner: () => outcome, log: (line) => lines.push(line) }), 1);
  assert.equal(lines.filter((line) => line === expected).length, 1);

  const observed = [JSON.stringify(run), ...lines].join('\n');
  for (const privateValue of [repo, 'synthetic-private-arg', 'synthetic-private-env', 'spawnargs'])
    assert.ok(!observed.includes(privateValue));

  const malformed = execute(stages, {
    repo,
    runner: () => ({ status: null, error: { path: '/synthetic/invalid shell', code: 'not/a/code' } }),
  });
  assert.equal(malformed.results[0].launchDiagnostic, 'Could not launch stage executable (unknown error).');

  const interrupted = execute(stages, {
    repo,
    runner: () => ({ ...outcome, signal: 'SIGTERM' }),
  });
  assert.equal(interrupted.status, 128);
  assert.equal(interrupted.results[0].launchDiagnostic, undefined);
});

test('HS2-FCCRCK execute mode never touches the root-gate tree cache', ROOT_TEST_OPTIONS, (t) => {
  const { repo, git, write } = repository(t);
  write('clients/web/src/app.ts', 'export const app = 4;\n');
  git('commit', '--quiet', '-am', 'web change');
  const commands = [];
  const status = main(['--execute'], {
    repo,
    log: () => {},
    runner: (stage) => (commands.push(stage.command), { status: 0 }),
  });
  assert.equal(status, 0);
  assert.ok(!commands.includes('cargo lint'));
  assert.throws(() => git('rev-parse', '--verify', '--quiet', 'refs/hotsheet-root-gate'));
  const cache = execFileSync('git', ['-C', repo, 'rev-parse', '--git-path', 'hotsheet-root-gate'], {
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
  }).trim();
  assert.throws(() => readFileSync(join(repo, cache, git('rev-parse', 'HEAD^{tree}'))));
});

// HS2-E6NFF6: CI hand-lists root `node --test` files; a file missing there (main-integration-window,
// HS2-Z8189B) stayed green in CI while the local gate failed it.
test('HS2-E6NFF6 CI runs every root policy and tooling test the local gate runs', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(
    join(dirname(fileURLToPath(import.meta.url)), '..', '.github/workflows/ci.yml'),
    'utf8',
  );
  const ciTests = new Set();
  for (const line of workflow.split('\n'))
    if (/node --test /.test(line))
      for (const match of line.matchAll(/scripts\/([\w-]+)\.test\.mjs/g)) ciTests.add(match[1]);
  const missing = [...ROOT_POLICY_TESTS, ...ROOT_TOOLING_TESTS].filter((name) => !ciTests.has(name));
  assert.deepEqual(
    missing,
    [],
    `root tests the local gate runs but .github/workflows/ci.yml does not: ${missing.join(', ')}`,
  );
  const unknown = [...ciTests].filter(
    (name) =>
      !ROOT_POLICY_TESTS.includes(name) && !ROOT_TOOLING_TESTS.includes(name) && name !== 'verify-playwright-shards',
  );
  assert.deepEqual(unknown, [], `root tests CI runs that no local gate list classifies: ${unknown.join(', ')}`);
});

// HS2-H03GBF: a changed root tooling test, or one a changed fixture reaches, runs under the read-tracking
// preload as a static floor stage, so the CI First budget never defers its undeclared-read check.
test(
  'HS2-H03GBF a changed root test or fixture runs its tests under the preload as an undeferrable floor',
  ROOT_TEST_OPTIONS,
  () => {
    const fixtures = {
      directories: { 'clients/web/src/': ['local-gate'] },
      fixtures: { 'docs/13-drive-transport-interface.md': ['platform-matrix'] },
    };
    const preload = 'node --test --import ./scripts/root-test-reads-preload.mjs';
    // The 2026-12-10 escape: only the test changed.
    const changedTest = rootTestReadStage(['scripts/platform-matrix.test.mjs'], fixtures);
    assert.equal(changedTest.command, `${preload} scripts/platform-matrix.test.mjs`);
    assert.equal(changedTest.group, 'always');
    assert.equal(changedTest.force, true);
    assert.ok(staticCheckStage(changedTest), 'it runs with the static checks, before any suite');
    // A declared file and a declared directory reach their readers, in gate order.
    assert.equal(
      rootTestReadStage(['clients/web/src/app.ts', 'docs/13-drive-transport-interface.md'], fixtures).command,
      `${preload} scripts/local-gate.test.mjs scripts/platform-matrix.test.mjs`,
    );
    // Policy tests run in the always stage already; other scripts and unrelated paths reach no test.
    for (const changes of [
      ['scripts/instruction-policy.test.mjs'],
      ['scripts/gate-plan.mjs'],
      ['crates/hotsheet-cli/src/lib.rs'],
      ['scripts/not-a-root-tooling.test.mjs'],
      [],
    ])
      assert.equal(rootTestReadStage(changes, fixtures), null, changes.join(', '));

    // Under CI First the full fallback a scripts/ change selects keeps the stage as a mandatory floor,
    // ordered ahead of the whole tooling stage and every suite.
    const result = plan({ stages, changes: ['scripts/platform-matrix.test.mjs'], fixtures });
    assert.equal(result.mode, 'full');
    const budgeted = selectBudget({
      stages: [changedTest, ...result.stages],
      changes: ['scripts/platform-matrix.test.mjs'],
      history: { stages: {} },
      budgetMs: 60_000,
      tier: 'T1',
      full: true,
      bestEffort: true,
    });
    const order = budgeted.stages.map((stage) => stage.command);
    const floor = budgeted.stages.find((stage) => stage.command === changedTest.command);
    assert.equal(floor.selected, true);
    assert.ok(staticCheckStage(floor));
    const tooling = order.findIndex((command) => command.startsWith(`${preload} scripts/test-quiet.test.mjs`));
    const nextest = order.indexOf('cargo nextest run --all-features --status-level leak');
    assert.ok(order.indexOf(changedTest.command) < tooling, 'before the whole tooling stage');
    assert.ok(order.indexOf(changedTest.command) < nextest, 'before the Rust suite');
  },
);

test('HS2-WGY9E1 runs the browser shard policy before budgeted suites', ROOT_TEST_OPTIONS, () => {
  const command = 'node --test scripts/verify-playwright-shards.test.mjs';
  for (const path of ['.github/workflows/ci.yml', 'scripts/verify-playwright-shards.test.mjs']) {
    const changes = [path];
    const result = plan({ stages, changes });
    const budget = selectBudget({
      stages: result.stages,
      changes,
      history: { stages: {} },
      budgetMs: 1,
      tier: 'T0',
      full: result.mode === 'full',
      bestEffort: true,
    });
    const guard = budget.stages.find((stage) => stage.command === command);
    assert.ok(guard?.selected && guard.floor, path);
    assert.ok(staticCheckStage(guard), path);
    const nextest = budget.stages.findIndex((stage) => stage.command.startsWith('cargo nextest '));
    assert.ok(nextest > budget.stages.indexOf(guard), path);
  }
});

// HS2-FR24AC: the web counterpart of HS2-H03GBF. A changed spec, or a web file a policy test reads,
// selects those cheap Vitest files as an always-run floor stage the CI First clock never defers.
test(
  'HS2-FR24AC a changed spec or a file a web test reads selects its policy tests as an undeferrable floor',
  ROOT_TEST_OPTIONS,
  () => {
    const tests = [
      { path: 'src/playwright-config.test.ts', source: "readdirSync(new URL('../tests/', import.meta.url))" },
      {
        path: 'src/eslint-policy.test.ts',
        source: "readFileSync(new URL('../tests/ticket-groups.spec.ts', import.meta.url))",
      },
      {
        path: 'src/components/app-shell-components.test.ts',
        source: "readFileSync(new URL('./app-shell.css', import.meta.url))",
      },
      {
        path: 'src/components/ticket-row.test.ts',
        source: "readFileSync(resolve(import.meta.dirname, 'ticket-row.css'))",
      },
      { path: 'src/components/menu.dom.test.ts', source: "readFileSync(new URL('./app-shell.css', import.meta.url))" },
      { path: 'src/components/app-shell.test.ts', source: "import { AppShell } from './app-shell';" },
      {
        path: 'src/server-integration.test.ts',
        source: "readFileSync(new URL('./components/app-shell.css', import.meta.url))",
      },
    ];
    const binary = ['src/server-integration.test.ts'];

    const spec = webPolicyTestStage(['clients/web/tests/milestones.spec.ts'], tests, binary);
    assert.deepEqual(WEB_SPEC_POLICY_TESTS, ['src/playwright-config.test.ts', 'src/eslint-policy.test.ts']);
    assert.equal(spec.cwd, 'clients/web');
    assert.equal(spec.group, 'always');
    assert.ok(staticCheckStage(spec), 'the CI First clock never defers it');
    assert.equal(
      spec.command,
      'npx vitest run --project eslint-policy --project unit src/eslint-policy.test.ts src/playwright-config.test.ts',
    );
    assert.match(spec.reasons[0], /HS2-FR24AC: .*a Playwright spec changed/);

    // A source a policy test reads, by a relative URL or by name; a dom test joins its own project. An
    // import names the module without its extension and selects nothing; a binary suite never runs here.
    const css = webPolicyTestStage(['clients/web/src/components/app-shell.css'], tests, binary);
    assert.equal(
      css.command,
      'npx vitest run --project dom-pilot --project unit src/components/app-shell-components.test.ts src/components/menu.dom.test.ts',
    );
    assert.equal(webPolicyTestStage(['clients/web/src/components/app-shell.tsx'], tests, binary), null);
    assert.equal(
      webPolicyTestStage(['clients/web/src/components/ticket-row.css'], tests, binary).command,
      'npx vitest run --project unit src/components/ticket-row.test.ts',
    );
    // A changed test that reads files runs itself; changes outside the web client reach nothing.
    assert.equal(
      webPolicyTestStage(['clients/web/src/playwright-config.test.ts'], tests, binary).command,
      'npx vitest run --project unit src/playwright-config.test.ts',
    );
    assert.equal(webPolicyTestStage(['docs/README.md', 'crates/hotsheet-cli/src/lib.rs'], tests, binary), null);
    assert.equal(webPolicyTestStage([], tests, binary), null);

    assert.ok(webTestReads("new URL('../tests/', import.meta.url)", 'tests/a.spec.ts'));
    assert.ok(!webTestReads("new URL('../tests/', import.meta.url)", 'src/a.ts'));
    assert.ok(webTestReads("'src/a.ts'", 'src/a.ts'));
    assert.ok(!webTestReads("'./a-b.css'", 'src/b.css'), 'a longer name that ends the same is another file');
  },
);

// HS2-768QX4: a policy test that walks the source tree names no file, so a new Checkbox action in a
// component reached no policy test and turned main CI 49989980140 red. Any production web source change
// now selects every source-walking scanner; spec walkers, binary suites and non-source changes do not.
test(
  'HS2-768QX4 a production web source change selects the source-tree scanners that name no file',
  ROOT_TEST_OPTIONS,
  () => {
    const tests = [
      {
        path: 'src/components/instant-apply-switch-policy.test.ts',
        source:
          "const SRC = resolve(__dirname, '..');\nfor (const entry of readdirSync(dir, { withFileTypes: true })) {}",
      },
      { path: 'src/signal-reset-policy.test.ts', source: 'readdirSync(directory, { withFileTypes: true })' },
      {
        path: 'src/playwright-config.test.ts',
        source: "readdirSync(tests, { recursive: true, encoding: 'utf8' }); readdirSync(tests)",
      },
      { path: 'src/local-host.test.ts', source: 'readdirSync(resolve(home, LOCAL_HOST_SNAPSHOTS_DIR))' },
      {
        path: 'src/components/guidance-settings.test.ts',
        source: "import { GuidanceSettings } from './guidance-settings';",
      },
    ];
    const binary = ['src/local-host.test.ts'];
    const stage = webPolicyTestStage(['clients/web/src/components/guidance-settings.tsx'], tests, binary);
    assert.equal(
      stage.command,
      'npx vitest run --project unit src/components/instant-apply-switch-policy.test.ts src/signal-reset-policy.test.ts',
    );
    assert.match(stage.reasons[0], /HS2-768QX4: a production web source changed/);
    assert.ok(staticCheckStage(stage), 'the CI First clock never defers it');
    // A plain module and a stylesheet are production sources too.
    for (const changed of ['clients/web/src/api.ts', 'clients/web/src/components/app-shell.css']) {
      assert.match(webPolicyTestStage([changed], tests, binary).command, /instant-apply-switch-policy/, changed);
    }
    // Tests, specs, docs and other packages reach no source scanner.
    for (const changed of [
      'clients/web/src/components/guidance-settings.test.ts',
      'clients/web/tests/guidance.spec.ts',
      'docs/README.md',
      'crates/hotsheet-cli/src/lib.rs',
    ]) {
      assert.ok(
        !(webPolicyTestStage([changed], tests, binary)?.command ?? '').includes('signal-reset-policy'),
        changed,
      );
    }
    assert.ok(walksSourceTree('readdirSync(dir, { withFileTypes: true })'));
    assert.ok(!walksSourceTree('readdirSync(tests, { recursive: true }); readdirSync(tests)'));
    assert.ok(!walksSourceTree("readFileSync(new URL('./a.css', import.meta.url))"));
  },
);

test('HS2-VDYCMQ source inventories match new, moved and unrelated inputs', ROOT_TEST_OPTIONS, () => {
  const jsx = { path: 'src/each-collection-policy.test.ts', source: 'readFileSync(readdirSync(sourceRoot)[0]);' };
  const names = ['clients/web/src/old-row.tsx', 'clients/web/src/new/renamed-row.tsx'];
  assert.match(webPolicyTestStage(names, [jsx]).command, /each-collection-policy/);
  assert.equal(webPolicyTestStage(names, [jsx], [jsx.path]), null, 'binary suites stay out of the web floor');
  for (const unrelated of [
    'clients/web/src/row.spec.tsx',
    'clients/web/src/row.test.tsx',
    'clients/web/tests/row.tsx',
  ]) {
    assert.equal(webPolicyTestStage([unrelated], [jsx])?.command.includes(jsx.path) ?? false, false, unrelated);
  }

  const spelling = 'node scripts/rust-source-policy.mjs one-path-spelling workspace-bin-snapshot';
  const git = `${spelling} ticketing-git-execution`;
  assert.equal(rustSourcePolicyStage(['crates/hotsheet-sync/src/path.rs']).command, spelling);
  assert.equal(
    rustSourcePolicyStage(['crates/hotsheet-ticketing/src/old.rs', 'crates/hotsheet-sync/src/new/renamed.rs']).command,
    git,
    'the old path still reaches the ticketing inventory',
  );
  for (const unrelated of [
    'crates/hotsheet-ticketing/src/git.rs',
    'crates/hotsheet-ticketing/src/child/tests.rs',
    'crates/hotsheet-ticketing/src/child/parser_tests.rs',
    'crates/hotsheet-ticketing/tests/fixture.rs',
  ]) {
    assert.equal(rustSourcePolicyStage([unrelated]).command, spelling, unrelated);
  }
  assert.equal(rustSourcePolicyStage(['docs/sample.rs', 'crates/target/example.rs']), null);
});

test('HS2-ZC8BNC runs every whole-workspace source scan when any Rust source changes', ROOT_TEST_OPTIONS, () => {
  for (const path of [
    'crates/hotsheet-extsync/src/github_pulls.rs',
    'crates/hotsheet-cli/tests/coordination_pr_review.rs',
    'crates/hotsheet-sync/tests/secret_debug_policy.rs',
    'crates/hotsheet-server/src/.cache/fixture.rs',
  ]) {
    const stage = rustWorkspacePolicyStage(['docs/README.md', path]);
    assert.equal(stage?.command, 'node scripts/rust-source-policy.mjs --workspace-scans', path);
    assert.equal(stage.group, 'always');
    assert.equal(stage.force, true);
  }
  for (const unrelated of [[], ['docs/sample.rs'], ['crates/target/example.rs'], ['crates/hotsheet-cli/Cargo.toml']]) {
    assert.equal(rustWorkspacePolicyStage(unrelated), null, unrelated.join(','));
  }
});

test('HS2-1KB0SX keeps the launch source policy mandatory for the actual scanned roots', ROOT_TEST_OPTIONS, () => {
  const spelling = 'node scripts/rust-source-policy.mjs one-path-spelling workspace-bin-snapshot';
  const launch = `${spelling} scrubbed-process-launch`;
  for (const path of [
    'crates/hotsheet-aitools/src/lib.rs',
    'crates/hotsheet-cli/src/root_help.rs',
    'crates/hotsheet-server/src/routes/terminals/attach.rs',
    'crates/hotsheet-terminals/src/broker.rs',
    'crates/hotsheet-terminals/src/bin/fake_agent.rs',
  ]) {
    assert.equal(rustSourcePolicyStage([path]).command, launch, path);
  }
  assert.equal(
    rustSourcePolicyStage(['crates/hotsheet-ticketing/tests/no_bare_git_spawn.rs']).command,
    `${spelling} ticketing-git-execution scrubbed-process-launch`,
  );
  for (const path of ['crates/hotsheet-cli/tests/cli.rs', 'crates/hotsheet-notify/src/lib.rs']) {
    assert.equal(rustSourcePolicyStage([path]).command, spelling, path);
  }
  for (const path of ['docs/29-affected-local-verification.md', 'crates/hotsheet-cli/src/target/generated.rs']) {
    assert.equal(rustSourcePolicyStage([path]), null, path);
  }

  const changes = ['crates/hotsheet-cli/src/root_help.rs'];
  const scoped = rustSourcePolicyStage(changes);
  assert.ok(staticCheckStage(scoped));
  const budgeted = selectBudget({
    stages: [scoped],
    changes,
    history: { stages: { [`.: ${launch}`]: [{ ms: 100, host: 'local' }] } },
    bestEffort: true,
    budgetMs: 1,
  });
  assert.equal(budgeted.selected[0]?.command, launch);
  assert.equal(budgeted.selected[0]?.budgetReason, 'mandatory floor');
  assert.equal(budgeted.floorOverBudget, true);
});

test('HS2-RVDN7V selects the stable snapshot policy for its scanned inputs only', ROOT_TEST_OPTIONS, () => {
  const command = 'node scripts/rust-source-policy.mjs one-path-spelling workspace-bin-snapshot';
  for (const path of [
    'crates/hotsheet-server/tests/opencode_v2_terminal.rs',
    'crates/hotsheet-cli/tests/workspace_bin_policy/stable_snapshot.rs',
    'crates/test-support/workspace_bin.rs',
  ]) {
    const stage = rustSourcePolicyStage([path]);
    assert.equal(stage.command, command, path);
    assert.ok(staticCheckStage(stage));
  }
  assert.equal(
    rustSourcePolicyStage(['crates/hotsheet-cli/src/.cache/fixture.rs']).command,
    'node scripts/rust-source-policy.mjs workspace-bin-snapshot',
  );
  assert.equal(
    rustSourcePolicyStage(['crates/sample.rs']).command,
    'node scripts/rust-source-policy.mjs one-path-spelling',
  );
  for (const path of ['docs/sample.rs', 'crates/hotsheet-server/target/debug/generated.rs']) {
    assert.equal(rustSourcePolicyStage([path]), null, path);
  }
});

test('HS2-1KB0SX moving a source out of a launching crate keeps the policy selected', ROOT_TEST_OPTIONS, (t) => {
  const { repo, git } = repository(t);
  mkdirSync(join(repo, 'docs'));
  git('mv', 'crates/hotsheet-cli/src/lib.rs', 'docs/displaced.rs');
  const { changes } = collect(repo);
  assert.deepEqual(changes, ['crates/hotsheet-cli/src/lib.rs', 'docs/displaced.rs']);
  assert.match(rustSourcePolicyStage(changes).command, /workspace-bin-snapshot scrubbed-process-launch$/);
});
