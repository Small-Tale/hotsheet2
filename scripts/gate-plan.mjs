#!/usr/bin/env node
// HS2-FCCRCK, HS2-RS0FFT: dependency plan for the local gate. Read-only by default: it reads the stages of
// scripts/check-full.sh, maps the changed paths since the last gated base to the stages they can
// affect, and lists every stage as selected or omitted with its reason. Anything it cannot classify
// selects the full gate. It never changes, replaces or caches the required gate.
//
//   node scripts/gate-plan.mjs [--base <ref>] [--json]       # plan only
//   node scripts/gate-plan.mjs [--base <ref>] --execute      # shadow-run only the selected stages
//
// The default base is the merge base of HEAD and origin/main, the last tree the full gate guarded.
import { spawnSync } from 'node:child_process';
import { lstatSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { fixtureReaders, isolatedAttributionInput, readManifest } from './root-test-reads.mjs';

const root = resolve(fileURLToPath(new URL('..', import.meta.url)));

/** Stage groups, keyed by `<cwd>::<command>` exactly as scripts/check.sh runs them. */
export const STAGE_GROUPS = {
  '.::cargo fmt --all --check': 'always',
  '.::cargo lint': 'rust',
  // HS2-V3R4JR: clippy for the Windows target, so Windows-only cfg errors fail before push.
  '.::node scripts/windows-cfg-check.mjs': 'rust',
  '.::cargo nextest run --all-features --status-level leak': 'rust',
  // HS2-WGY9E1: check workflow and shard-plan consistency before budgeted suites.
  '.::node --test scripts/verify-playwright-shards.test.mjs': 'always',
  '.::node scripts/check-test-coverage.mjs': 'always',
  'clients/web::node scripts/check-openapi-routes.mjs': 'always',
  '.::node scripts/check-test-quarantine.mjs': 'always',
  '.::node scripts/sync-role-skills.mjs --check': 'always',
  'clients/web::npm run format:sources:check': 'always',
  'clients/web::npm run lint:web': 'web_lint',
  'clients/web::npm run typecheck': 'web',
  'clients/web::npm run test:unit': 'web',
  'clients/web::npm run build': 'web',
  'migrator::npm run lint': 'migrator',
  'migrator::npm run test:coverage': 'migrator',
  'spikes/kerf-webawesome::npm run lint': 'spike',
  'spikes/kerf-webawesome::npm run typecheck': 'spike',
  'spikes/kerf-webawesome::npm run build': 'spike',
};
// HS2-3ZJBRM: exact lists keep a new or moved root test unclassified until its
// read inputs are reviewed. Policy tests read other packages or generated guidance and always run.
// Tooling tests read scripts/ and full-fallback inputs, plus the repository files that
// scripts/root-test-fixtures.json records for them (HS2-WC74CR).
export const ROOT_POLICY_TESTS = [
  'instruction-policy',
  'sync-ai-playbook',
  'check-test-coverage',
  'check-test-quarantine',
  'gitgist-tooling',
  'check-rulesync-generation',
  'repository-env-isolation',
  'windows-line-endings',
];
export const ROOT_TOOLING_TESTS = [
  'test-quiet',
  'test-profile',
  'gate-timings',
  'gate-review',
  'playwright-retries',
  'ci-gate',
  'ci-cadence',
  'ci-completion-proposal',
  'verified-worktree-cleanup',
  'ci-failure-parse',
  'ci-failure-attribution',
  'failing-test-coverage',
  'integration-record',
  'gate-plan',
  'gate-edge-plan',
  'gate-budget',
  'gate-test-plan',
  'gate-case-rerun',
  'gate-ticket-profile',
  'local-gate',
  'stage-lifetime',
  'job-progress',
  'installed-dependencies',
  'git-hooks',
  'windows-crt-directives',
  'windows-crt-link-correlation',
  'throughput-baseline',
  'main-integration-options',
  'main-integration-authority',
  'main-integration-window',
  'integration-batch',
  'macos-dev-signing',
  'platform-failure-report',
  'platform-matrix',
  'browser-engines',
  'root-test-reads',
  'rust-workspace-policies',
  'windows-cfg-check',
  'script-test-temp-cleanup',
  'release',
  'release-version',
  'release-notes',
  'release-platform-gate',
  'release-artifact-manifest',
  'release-native',
  'release-artifacts',
  'release-licenses',
  'release-assemble',
  'release-notarize',
  'release-workflow',
  'ai-cli-matrix',
];
/** HS2-WC74CR: the tooling stage records what its tests read and fails on an undeclared fixture. */
export const ROOT_TEST_READS_PRELOAD = './scripts/root-test-reads-preload.mjs';
const rootTestCommand = (names, preload) =>
  `node --test ${preload ? `--import ${preload} ` : ''}${names.map((name) => `scripts/${name}.test.mjs`).join(' ')}`;
/** Declared repository inputs that root tooling tests read (HS2-WC74CR, HS2-21E0KN). */
export const ROOT_TEST_FIXTURES = readManifest(root);

/** Why the cross-cutting floor runs even when a changed path does not select its package group. */
const ALWAYS_REASON =
  'always runs: repository-wide formatting, cross-package policy, route/OpenAPI completeness, coverage-matrix and quarantine checks';

/**
 * Path rules, first match wins. `full` forces the whole gate. Edges come from source (HS2-FCCRCK):
 * Rust embeds or reads plugins/, the .claude and .agents skills, migrator/src, clients/web/public and
 * the CI workflow; web tests spawn the Rust binaries and read docs, crates, migrator and the spike;
 * migrator tests spawn the Rust binaries.
 */
export const PATH_RULES = [
  [/^scripts\//, 'full', 'root scripts include the gate, its tooling and shared test helpers'],
  [/^\.githooks\//, 'full', 'git hooks run the gate'],
  [/^\.github\//, 'full', 'CI configuration; Rust tests also read the workflow'],
  [/(^|\/)package(-lock)?\.json$/, 'full', 'package manifest or lockfile'],
  [
    /^(Cargo\.(toml|lock)|rust-toolchain\.toml|clippy\.toml|rustfmt\.toml|\.cargo\/)/,
    'full',
    'Rust workspace, lockfile or toolchain',
  ],
  [/^(AGENTS\.md|CLAUDE\.md|\.rulesync\/|guidance\/)/, 'full', 'shared guidance and its generators'],
  [/^clients\/web\/src-tauri\//, 'full', 'desktop shell outside the Cargo workspace; not classified'],
  [/^clients\/macos-screensaver\//, [], 'native screen saver hosting is selected separately on macOS'],
  [/^clients\/web\/scripts\/format-sources\.mjs$/, 'full', 'shared formatter and gate input'],
  [/^crates\//, ['rust', 'web', 'migrator'], 'Rust source; web and migrator tests spawn the built binaries'],
  [/^(plugins|\.claude|\.agents)\//, ['rust'], 'embedded in or read by the Rust build and tests'],
  [/^clients\/web\/public\//, ['rust', 'web', 'web_lint'], 'web assets; Rust tests read clients/web/public'],
  [/^clients\/web\//, ['web', 'web_lint'], 'web client source, tests or configuration'],
  [/^migrator\//, ['migrator', 'rust', 'web'], 'migrator; the Rust CLI runs migrator/src and web tests read it'],
  [/^spikes\/kerf-webawesome\//, ['spike', 'web'], 'Kerf/Web Awesome spike; web tests read it'],
  [/^src\/README\.md$/, [], 'developer entry guide uses the repository-wide documentation checks'],
  [/^docs\/ux-components\.md$/, ['web', 'web_lint'], 'web component catalog links this documentation'],
  [/^docs\//, ['web'], 'documentation; web tests read docs/contracts and other docs'],
];

export function classifyPath(path, fixtures = ROOT_TEST_FIXTURES) {
  const readers = fixtureReaders(fixtures, path);
  if (isolatedAttributionInput(path) && readers.length && readers.every((name) => ROOT_TOOLING_TESTS.includes(name))) {
    return {
      groups: ['tooling'],
      reason: `reviewed attribution input; ${readers.map((name) => `scripts/${name}.test.mjs`).join(', ')} read it (scripts/root-test-fixtures.json)`,
      readers,
    };
  }
  const rule = PATH_RULES.find(([pattern]) => pattern.test(path));
  const match = rule ? { groups: rule[1], reason: rule[2] } : { groups: 'full', reason: 'unclassified path' };
  // HS2-WC74CR: a root tooling test reads this file as a fixture, so a change to it reaches that test.
  if (!readers.length || match.groups === 'full' || match.groups.includes('tooling')) return match;
  return {
    groups: [...match.groups, 'tooling'],
    reason: `${match.reason}; ${readers.map((name) => `scripts/${name}.test.mjs`).join(', ')} read it (scripts/root-test-fixtures.json)`,
    readers,
  };
}

/** The tooling stage narrowed to the test files that read a changed fixture, in gate order (HS2-WC74CR). */
export function narrowedToolingCommand(readers) {
  const names = ROOT_TOOLING_TESTS.filter((name) => readers.has(name));
  return names.length ? rootTestCommand(names, ROOT_TEST_READS_PRELOAD) : null;
}

/** The gate stages, read from scripts/check.sh so the plan can never drift from the real gate. */
export function parseCheckScript(text) {
  const stages = [];
  const lines = text.split('\n');
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index].trim();
    if (line === '(') {
      const cd = /^cd (\S+)$/.exec(lines[index + 1]?.trim() ?? '');
      const run = /^zsh -ic '(.+)'$/.exec(lines[index + 2]?.trim() ?? '');
      if (!cd || !run || lines[index + 3]?.trim() !== ')')
        throw new Error(`Unrecognized gate subshell at line ${index + 1}`);
      for (const command of run[1].split(' && ')) stages.push({ cwd: cd[1], command });
      index += 3;
    } else if (/^cargo /.test(line)) stages.push({ cwd: '.', command: line });
    else if (/^zsh -ic '/.test(line)) {
      const run = /^zsh -ic '(.+)'$/.exec(line);
      if (!run) throw new Error(`Unrecognized gate command at line ${index + 1}`);
      stages.push({ cwd: '.', command: run[1] });
    } else if (line && !line.startsWith('#') && line !== 'set -euo pipefail' && line !== 'cd "$(dirname "$0")/.."')
      throw new Error(`Unrecognized gate statement at line ${index + 1}: ${line}`);
  }
  return stages;
}

export function stageGroup(stage) {
  if (stage.cwd === '.' && stage.command === rootTestCommand(ROOT_POLICY_TESTS)) return 'always';
  if (stage.cwd === '.' && stage.command === rootTestCommand(ROOT_TOOLING_TESTS, ROOT_TEST_READS_PRELOAD))
    return 'tooling';
  return STAGE_GROUPS[`${stage.cwd}::${stage.command}`];
}

/**
 * HS2-H03GBF: the root tooling tests a change reaches directly, run under the read-tracking preload as a
 * mandatory static floor stage. Those are a changed `scripts/<name>.test.mjs` and every test that
 * scripts/root-test-fixtures.json declares for a changed file.
 *
 * A general root script change selects the full gate, and the tooling stage runs after every suite, so under
 * CI First the budget's clock deferred it to CI. Twice a changed test with an undeclared repository
 * read then turned main red. This stage runs with the static checks, before any suite, and the clock
 * never defers it (`staticCheckStage`). Only the tests the change reaches run, so it stays cheap.
 * `null` when the change reaches none.
 */
export function rootTestReadStage(changes, fixtures = ROOT_TEST_FIXTURES) {
  const names = new Set();
  for (const path of changes) {
    const changed = /^scripts\/([\w.-]+)\.test\.mjs$/.exec(path)?.[1];
    if (changed && ROOT_TOOLING_TESTS.includes(changed)) names.add(changed);
    for (const reader of fixtureReaders(fixtures, path)) names.add(reader);
  }
  const command = narrowedToolingCommand(names);
  if (!command) return null;
  const tests = ROOT_TOOLING_TESTS.filter((name) => names.has(name)).map((name) => `scripts/${name}.test.mjs`);
  return {
    cwd: '.',
    group: 'always',
    selected: true,
    force: true,
    command,
    reasons: [
      `HS2-H03GBF: ${tests.join(', ')} changed or read${tests.length === 1 ? 's' : ''} a changed fixture; run under the read-tracking preload before any suite, never deferred`,
    ],
  };
}

/** HS2-FR24AC: the web policy tests every Playwright spec change must pass before CI First defers. */
export const WEB_SPEC_POLICY_TESTS = ['src/playwright-config.test.ts', 'src/eslint-policy.test.ts'];

const JSX_COLLECTION_POLICY = 'src/each-collection-policy.test.ts';
const SOURCE_SCANNER_REASON = 'HS2-768QX4: a production web source changed and these tests walk the source tree';

function scansJsxCollections(path) {
  return /^src\/.+\.tsx$/u.test(path) && !/\.(?:test|spec)\.tsx$/u.test(path);
}

/** The Vitest project a web test file belongs to (clients/web/vitest.config.ts). */
function webTestProject(path) {
  if (path === 'src/eslint-policy.test.ts') return 'eslint-policy';
  if (path.endsWith('.dom.test.ts')) return 'dom-pilot';
  return 'unit';
}

/**
 * HS2-768QX4: a web test that walks a source tree with `readdirSync` checks every file under it
 * without naming any (for example `instant-apply-switch-policy`, `signal-reset-policy`), so a
 * name match can never reach it. A test is such a scanner when one of its `readdirSync` calls
 * walks anything other than the `tests` spec directory (spec walkers keep the spec rule).
 */
export function walksSourceTree(source) {
  const calls = [...source.matchAll(/\breaddirSync\(\s*([^,)]*)/gu)];
  return calls.some(([, target]) => !/\btests\b/u.test(target));
}

/** A production web source file (not a test, spec or demo fixture under `tests/`). */
function isProductionWebSource(path) {
  return /^src\/.+\.(?:ts|tsx|css)$/u.test(path) && !/\.(?:test|spec)\.tsx?$/u.test(path);
}

const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/gu, '\\$&');

/**
 * HS2-FR24AC: whether a web test's source reads `changed` (a path under clients/web): it names the
 * file in a string literal, by its path from clients/web or by its file name with extension, or names
 * the `tests/` directory when `changed` is a spec. Imports name modules without the extension, so they
 * do not count; reading a file is what a policy test does.
 */
export function webTestReads(source, changed) {
  const name = changed.slice(changed.lastIndexOf('/') + 1);
  const quoted = (text) => new RegExp(`['"\`/]${escapeRegExp(text)}['"\`]`, 'u').test(source);
  if (quoted(changed) || quoted(name)) return true;
  return changed.startsWith('tests/') && /['"`](?:\.\.\/)+tests\/?['"`]/u.test(source);
}

/**
 * HS2-FR24AC: the cheap web policy tests a change reaches, as a mandatory static floor stage, the web
 * counterpart of HS2-H03GBF's `rootTestReadStage`. A changed Playwright spec runs
 * `src/playwright-config.test.ts` and the `eslint-policy` project, which grep every spec. Any web test
 * that reads a changed web file (`webTestReads`) runs too, and so does a changed test that reads files.
 *
 * Under CI First the budget deferred `npm run test:unit`, so on 2026-12-10 three spec and source
 * changes that broke those greps (HS2-4DCFMG caps, HS2-5YZBPA modifiers, a moved pinned literal)
 * passed the local gate and turned main red. This stage runs with the static checks, before any suite,
 * and the clock never defers it (`staticCheckStage`). Binary suites are never selected, so it builds
 * nothing. `tests` lists the web test files as `{ path, source }`, paths from clients/web; `binary`
 * the files that launch the real binaries. `null` when the change reaches no test.
 */
export function webPolicyTestStage(changes, tests, binary = []) {
  const selected = new Set();
  const reasons = [];
  const web = changes
    .filter((path) => path.startsWith('clients/web/'))
    .map((path) => path.slice('clients/web/'.length));
  if (web.some((path) => path.startsWith('tests/'))) {
    for (const path of WEB_SPEC_POLICY_TESTS) selected.add(path);
    reasons.push('a Playwright spec changed');
  }
  const jsxInventoryChanged = web.some(scansJsxCollections);
  const productionSourceChanged = web.some(isProductionWebSource);
  const readsFiles = (source) => /\breaddirSync\(|\breadFileSync\(/u.test(source);
  for (const { path, source } of tests) {
    if (binary.includes(path) || !/^src\/.+\.test\.ts$/u.test(path)) continue;
    if (path === JSX_COLLECTION_POLICY && jsxInventoryChanged) {
      selected.add(path);
      reasons.push('HS2-VDYCMQ: the production JSX collection inventory changed');
    } else if (web.includes(path) && readsFiles(source)) selected.add(path);
    else if (productionSourceChanged && walksSourceTree(source)) {
      selected.add(path);
      if (!reasons.includes(SOURCE_SCANNER_REASON)) reasons.push(SOURCE_SCANNER_REASON);
    } else if (web.some((changed) => changed !== path && webTestReads(source, changed))) selected.add(path);
  }
  if (selected.size === 0) return null;
  const files = [...selected].sort();
  const projects = [...new Set(files.map(webTestProject))].sort();
  return {
    cwd: 'clients/web',
    group: 'always',
    selected: true,
    force: true,
    command: `npx vitest run ${projects.map((project) => `--project ${project}`).join(' ')} ${files.join(' ')}`,
    reasons: [
      `HS2-FR24AC: ${files.join(', ')} check${files.length === 1 ? 's' : ''} the changed web files${reasons.length ? ` (${reasons.join('; ')})` : ''}; run before any suite, never deferred`,
    ],
  };
}

const GIT_SPAWN_POLICY = 'crates/hotsheet-ticketing/tests/no_bare_git_spawn.rs';
// HS2-1KB0SX: the existing Rust launch assertion scans these source trees, including its
// fake-agent fixture in the terminals tree.
const LAUNCHING_RUST_SOURCES = [
  'crates/hotsheet-aitools/src/',
  'crates/hotsheet-ai-drive/src/',
  'crates/hotsheet-cli/src/',
  'crates/hotsheet-server/src/',
  'crates/hotsheet-terminals/src/',
];

/**
 * HS2-VDYCMQ: these Rust tests read source inventories instead of linking a crate.
 * The local floor runs the existing exact assertions via rustc, even on a cold Cargo cache.
 */
export function rustSourcePolicyStage(changes) {
  const sources = changes.filter(
    (path) =>
      /^crates\/.+\.rs$/u.test(path) &&
      path
        .split('/')
        .slice(1, -1)
        .every((part) => part !== 'target' && !part.startsWith('.')),
  );
  // HS2-RVDN7V: the snapshot policy walks Rust files below every crates/ directory,
  // including integration tests and hidden folders, and excludes target descendants.
  const snapshot = changes.some(
    (path) => /^crates\/[^/]+\/.+\.rs$/u.test(path) && !path.split('/').slice(1, -1).includes('target'),
  );
  if (!sources.length && !snapshot) return null;
  const policies = [];
  const reasons = [];
  if (sources.length) {
    policies.push('one-path-spelling');
    reasons.push('HS2-VDYCMQ: the workspace Rust path spelling inventory changed');
  }
  if (snapshot) {
    policies.push('workspace-bin-snapshot');
    reasons.push('HS2-RVDN7V: the stable workspace-binary source inventory changed');
  }
  if (
    sources.some(
      (path) =>
        path === GIT_SPAWN_POLICY ||
        (path.startsWith('crates/hotsheet-ticketing/src/') &&
          path !== 'crates/hotsheet-ticketing/src/git.rs' &&
          !/(?:\/tests|_tests)\.rs$/u.test(path)),
    )
  ) {
    policies.push('ticketing-git-execution');
    reasons.push('HS2-VDYCMQ: the ticketing production Git execution inventory changed');
  }
  if (
    sources.some((path) => path === GIT_SPAWN_POLICY || LAUNCHING_RUST_SOURCES.some((root) => path.startsWith(root)))
  ) {
    policies.push('scrubbed-process-launch');
    reasons.push('HS2-1KB0SX: the scrubbed process-launch source inventory changed');
  }
  return {
    cwd: '.',
    group: 'always',
    selected: true,
    force: true,
    command: `node scripts/rust-source-policy.mjs ${policies.join(' ')}`,
    reasons,
  };
}

/**
 * HS2-ZC8BNC: the std-only tests that scan every crate's sources (scripts/rust-workspace-policies.mjs),
 * whole, whenever any Rust source under crates/ changes. Their own crate's Cargo tests are not selected by
 * a change elsewhere, which once let a plain-string token in hotsheet-extsync reach main CI.
 */
export function rustWorkspacePolicyStage(changes) {
  const rust = changes.some(
    (path) => /^crates\/.+\.rs$/u.test(path) && !path.split('/').slice(1, -1).includes('target'),
  );
  if (!rust) return null;
  return {
    cwd: '.',
    group: 'always',
    selected: true,
    force: true,
    command: 'node scripts/rust-source-policy.mjs --workspace-scans',
    reasons: ['HS2-ZC8BNC: a Rust source changed, so every whole-workspace source scan runs'],
  };
}

/** Build the plan from the gate's stages and the changed paths. Pure: no Git or process access. */
export function plan({ stages, changes, fallback = [], fixtures = ROOT_TEST_FIXTURES }) {
  const reasons = new Map();
  const add = (group, reason) => reasons.set(group, [...(reasons.get(group) ?? []), reason]);
  const full = [...fallback];
  // Root tooling tests that read a changed fixture; null once a change reaches the whole tooling group.
  let readers = new Set();
  if (changes.length === 0) full.push('no changes since the base; nothing narrower can be justified');
  for (const path of changes) {
    const classified = classifyPath(path, fixtures);
    const { groups, reason } = classified;
    if (groups === 'full') full.push(`${path}: ${reason}`);
    else for (const group of groups) add(group, `${path}: ${reason}`);
    if (groups !== 'full' && groups.includes('tooling'))
      if (classified.readers && readers) for (const name of classified.readers) readers.add(name);
      else readers = null;
  }
  const unknown = stages.filter((stage) => stageGroup(stage) === undefined);
  for (const stage of unknown) full.push(`unclassified gate stage: ${stage.cwd} ${stage.command}`);
  const mode = full.length ? 'full' : 'selected';
  return {
    mode,
    fallback: full,
    stages: stages.map((stage) => {
      const group = stageGroup(stage);
      if (mode === 'full') return { ...stage, group, selected: true, reasons: ['full gate'] };
      if (group === 'always') return { ...stage, group, selected: true, reasons: [ALWAYS_REASON] };
      const why = reasons.get(group);
      if (!why) return { ...stage, group, selected: false, reasons: [`no changed path reaches the ${group} group`] };
      // A fixture change runs only the root tests that read it, not every tooling test (HS2-WC74CR).
      const narrowed =
        group === 'tooling' && readers && stage.command === rootTestCommand(ROOT_TOOLING_TESTS, ROOT_TEST_READS_PRELOAD)
          ? narrowedToolingCommand(readers)
          : null;
      return narrowed
        ? { ...stage, command: narrowed, group, selected: true, reasons: why }
        : { ...stage, group, selected: true, reasons: why };
    }),
  };
}

function git(args, cwd) {
  const result = spawnSync('git', args, { cwd, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' });
  return { ok: result.status === 0, out: (result.stdout ?? '').trim() };
}

function isRegularFile(path) {
  try {
    return lstatSync(path).isFile();
  } catch {
    return false;
  }
}

/**
 * Changed paths between the base and the working tree: committed, staged, unstaged, deleted and
 * untracked. Renames list both sides. Any Git failure becomes a full-gate fallback reason.
 */
export function collect(repo, baseRef = 'origin/main') {
  const fallback = [];
  const head = git(['rev-parse', 'HEAD'], repo);
  const base = git(['merge-base', 'HEAD', baseRef], repo);
  if (!head.ok) fallback.push('HEAD cannot be resolved');
  if (!base.ok || !base.out) fallback.push(`base ${baseRef} cannot be resolved or shares no history with HEAD`);
  const diff = base.ok ? git(['diff', '--name-only', '--no-renames', base.out], repo) : { ok: false, out: '' };
  if (base.ok && !diff.ok) fallback.push('the diff against the base failed');
  const untracked = git(['ls-files', '--others', '--exclude-standard'], repo);
  if (!untracked.ok) fallback.push('untracked files cannot be listed');
  const dirtyTracked = git(['status', '--porcelain', '--untracked-files=no'], repo);
  const changes = [...new Set([...diff.out.split('\n'), ...untracked.out.split('\n')].filter(Boolean))].sort();
  // HS2-21E0KN: deleting or moving an admitted file cannot narrow its former readers.
  for (const path of changes)
    if (isolatedAttributionInput(path) && !isRegularFile(join(repo, path)))
      fallback.push(`${path}: an isolated attribution input is missing or is no longer a regular file`);
  return {
    base: base.ok ? base.out : null,
    head: head.ok ? head.out : null,
    tree: git(['rev-parse', 'HEAD^{tree}'], repo).out || null,
    dirty: !dirtyTracked.ok || !untracked.ok || Boolean(dirtyTracked.out) || Boolean(untracked.out),
    changes,
    fallback,
  };
}

/** HS2-6PH6EV: spawn errors can carry arguments and machine-local paths. */
function stageLaunchDiagnostic(error) {
  const basename = typeof error.path === 'string' ? error.path.split(/[/\\]/).at(-1) : '';
  const executable = /^[A-Za-z0-9._+-]{1,80}$/.test(basename) ? basename : 'stage executable';
  const code =
    typeof error.code === 'string' && /^[A-Z][A-Z0-9_]{0,31}$/.test(error.code) ? error.code : 'unknown error';
  return `Could not launch ${executable} (${code}).`;
}

/** Shadow-run the selected stages in gate order; stop at the first failure and return its status. */
export function execute(selected, { repo = root, runner } = {}) {
  const run =
    runner ?? ((stage) => spawnSync('zsh', ['-ic', stage.command], { cwd: join(repo, stage.cwd), stdio: 'inherit' }));
  const results = [];
  for (const stage of selected) {
    const started = Date.now();
    const outcome = run(stage);
    const status = outcome.status ?? (outcome.signal ? 128 : 1);
    const result = {
      cwd: stage.cwd,
      command: stage.command,
      status,
      signal: outcome.signal ?? null,
      ms: Date.now() - started,
    };
    if (outcome.status == null && !outcome.signal && outcome.error)
      result.launchDiagnostic = stageLaunchDiagnostic(outcome.error);
    results.push(result);
    if (status !== 0) return { status, results };
  }
  return { status: 0, results };
}

export function main(argv = process.argv.slice(2), { repo = root, log = console.log, runner } = {}) {
  const at = argv.indexOf('--base');
  const state = collect(repo, at === -1 ? undefined : argv[at + 1]);
  const stages = parseCheckScript(readFileSync(join(repo, 'scripts/check-full.sh'), 'utf8'));
  const result = { ...state, ...plan({ stages, changes: state.changes, fallback: state.fallback }) };
  // A dirty plan describes the working tree, never HEAD^{tree}; nothing here may be cached as HEAD.
  result.verifiedTree = result.dirty ? null : result.tree;
  if (argv.includes('--json')) log(JSON.stringify(result, null, 2));
  else {
    log(
      `HS2-FCCRCK shadow plan: ${result.mode} gate (base ${result.base ?? 'unknown'}, ${result.changes.length} changed paths${result.dirty ? ', dirty working tree' : ''})`,
    );
    for (const reason of result.fallback) log(`  full because ${reason}`);
    for (const stage of result.stages)
      log(
        `  ${stage.selected ? 'run ' : 'omit'} ${stage.cwd} ${stage.command} — ${stage.reasons.slice(0, 3).join('; ')}${stage.reasons.length > 3 ? ` (+${stage.reasons.length - 3})` : ''}`,
      );
    log('Diagnostic plan only: scripts/check.sh runs the required gate and records validated receipts.');
  }
  if (!argv.includes('--execute')) return 0;
  const run = execute(
    result.stages.filter((stage) => stage.selected),
    { repo, runner },
  );
  for (const entry of run.results) {
    log(`  ${entry.status === 0 ? 'passed' : 'FAILED'} ${(entry.ms / 1000).toFixed(1)}s ${entry.cwd} ${entry.command}`);
    if (entry.launchDiagnostic) log(entry.launchDiagnostic);
  }
  return run.status;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exitCode = main();
