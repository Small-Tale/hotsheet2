// HS2-RS0FFT: affected local verification and exact-input evidence.
import { createHash, randomUUID } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { removeGitRepositoryEnv, withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { gunzipSync, gzipSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';
import {
  classifyPath,
  collect,
  execute,
  parseCheckScript,
  plan,
  rootTestReadStage,
  webPolicyTestStage,
  rustSourcePolicyStage,
  rustWorkspacePolicyStage,
} from './gate-plan.mjs';
import { readManifest } from './root-test-reads.mjs';
import { exerciseIndexForRepo, withSpecimenInventory } from './gate-browser-exercise.mjs';
import { ciBrowserMatrix, gateBrowserCoverage, WORKFLOWS } from './browser-engines.mjs';
import { edgePreviewForRepo } from './gate-edge-plan.mjs';
import { cargoGateOutputs } from './gate-cargo-output.mjs';
import { platformCfgForRepo } from './platform-cfg.mjs';
import { runOwnedStage } from './stage-lifetime.mjs';
import { CORE_TARGETS, TAURI_TARGETS } from './platform-matrix.mjs';
import { TARGET as windowsCfgTarget } from './windows-cfg-check.mjs';
import {
  contractInputsChanged,
  highImpactBrowserChange,
  parseBudget,
  selectBudget,
  staticCheckStage,
} from './gate-budget.mjs';
import { BROWSER_RANK, countDeclaredTests } from './gate-browser-budget.mjs';
import { changedBrowserTitles } from './gate-browser-scope.mjs';
import { readTicketProfile } from './gate-ticket-profile.mjs';
import {
  planIdentity,
  planEstimate,
  rememberTestPlan,
  storedTestPlan,
  validateTestPlan,
  verifyTestPlanSelection,
} from './gate-test-plan.mjs';
import { judgeNarrowedRun, partialFromRun, readPartial, writePartial } from './gate-case-rerun.mjs';
import { sandboxFailureNotice } from './sandbox-notice.mjs';
import { withLocalPlaywrightProgress } from './playwright-shard-progress.mjs';
import {
  importCiReports,
  importCiJobs,
  loadTimingHistory,
  recordCompletedGate,
  recordAttempt,
  reportCaseObservations,
  reportFileObservations,
  reportFileTimings,
  wholePlaywrightFiles,
  observationStageKey,
  summarizeObservations,
  summarizeTimings,
} from './gate-timings.mjs';
import { verifyInstalledDependencies } from './installed-dependencies.mjs';
import { gateJobProgress, launchGateJob } from './job-gate-progress.mjs';

// HS2-XTQHPK: every stage the gate runs (cargo, node tests, Vitest, Playwright, tooling) and
// every binary those stages spawn inherits this, so no gate run can reach the developer's
// OS keychain and raise a password prompt. It only refuses native credentials.
process.env.HOTSHEET_NATIVE_SECRETS = 'deny';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const hash = (value) => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const quote = (value) => `'${value.replaceAll("'", "'\\''")}'`;
export function parseToolVersion(command, output) {
  const prefix = command.startsWith('node ')
    ? /^v\d+\./
    : command.startsWith('npm ')
      ? /^\d+\./
      : command.startsWith('rustc ')
        ? /^rustc \d+\./
        : command.startsWith('cargo clippy ')
          ? /^clippy \d+\./
          : /^cargo \d+\./;
  const version = output.split('\n').find((line) => prefix.test(line));
  if (!version) throw new Error(`Toolchain version unavailable: ${command}`);
  return version;
}
/**
 * HS2-9RG6X7: cargo-nextest before 0.9.145 can let a concurrently spawned sibling inherit a test's
 * capture pipe and report a false `LEAK` (docs/12 §12.7.1, HS2-9NYMFS). The gate names the runner
 * it used and warns below this floor; it does not refuse, and the version is not a receipt input.
 */
export const NEXTEST_LEAK_FIX_VERSION = '0.9.145';
/** The `x.y.z` release from `cargo nextest --version` output, or null when none is present. */
export function parseNextestVersion(output) {
  const match = String(output ?? '').match(/^cargo-nextest (\d+)\.(\d+)\.(\d+)\b/m);
  return match ? match.slice(1, 4).join('.') : null;
}
/** The runner evidence the gate logs and records: version (or null), and a warning when it is not known good. */
export function nextestVersionCheck(probe) {
  if (!probe || probe.error || probe.status !== 0)
    return {
      version: null,
      warning: `cargo-nextest version unavailable (\`cargo nextest --version\` failed); LEAK markers cannot be attributed to a runner at or above ${NEXTEST_LEAK_FIX_VERSION} (HS2-9RG6X7).`,
    };
  const version = parseNextestVersion(probe.stdout);
  if (!version)
    return {
      version: null,
      warning: `cargo-nextest version unreadable from \`cargo nextest --version\`; LEAK markers cannot be attributed to a runner at or above ${NEXTEST_LEAK_FIX_VERSION} (HS2-9RG6X7).`,
    };
  const parts = (value) => value.split('.').map(Number);
  const [have, floor] = [parts(version), parts(NEXTEST_LEAK_FIX_VERSION)];
  const index = have.findIndex((part, at) => part !== floor[at]);
  const below = index !== -1 && have[index] < floor[index];
  return {
    version,
    warning: below
      ? `cargo-nextest ${version} is below ${NEXTEST_LEAK_FIX_VERSION}; its LEAK markers may come from capture-pipe inheritance (docs/12 §12.7.1). Upgrade cargo-nextest (HS2-9RG6X7).`
      : null,
  };
}
const probeNextestVersion = (repo, env) =>
  spawnSync('cargo', ['nextest', '--version'], { cwd: repo, env, encoding: 'utf8', timeout: 60_000 });
/** A path's text at a revision, or null when it does not exist there (a new file). */
const gitText = (repo, args) => {
  const result = spawnSync('git', args, {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  return result.status === 0 ? result.stdout : null;
};
const git = (repo, args) => {
  const result = spawnSync('git', args, {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.status !== 0)
    throw new Error(`Git evidence unavailable: ${args[0]} (${result.error?.code ?? result.status})`);
  return result.stdout.trim();
};
const read = (path) => {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch {
    return null;
  }
};

function timingPath(repo) {
  const common = resolve(repo, git(repo, ['rev-parse', '--git-common-dir']));
  return join(common, 'hotsheet-gate-timings.json');
}

function reportFor(stage, repo) {
  if (stage.command.startsWith('cargo nextest run '))
    return {
      kind: 'nextest',
      path: join(repo, 'target/nextest/default/junit.xml'),
      transcriptPath: join(repo, 'target', `gate-nextest-${stage.key}.log`),
      root: repo,
    };
  if (stage.command === 'npm run test:unit')
    return {
      kind: 'vitest',
      path: join(repo, 'clients/web/target', `gate-vitest-${stage.key}.json`),
      root: join(repo, 'clients/web'),
    };
  if (stage.command.startsWith('npx playwright test '))
    return {
      kind: 'playwright',
      path: join(repo, 'clients/web/target', `gate-playwright-${stage.key}.json`),
      root: join(repo, 'clients/web'),
    };
  return null;
}

/**
 * The command a gate stage actually runs, with the reporter arguments its rerun record needs.
 *
 * nextest always runs with `--no-fail-fast` (HS2-RS0SYH): its JUnit report lists only the cases that
 * ran, so a fail-fast cancellation left most of the stage out of the report, and a later targeted
 * rerun of the failed cases recorded a receipt for cases that never ran. CI already runs this way.
 */
export function instrumentedCommand(command, report, env = {}) {
  // A narrowed Vitest rerun already passes its own arguments after `--` (HS2-5340N1).
  if (report?.kind === 'vitest')
    return `${command}${/\s--\s/.test(` ${command} `) ? '' : ' --'} --reporter=default --reporter=json --outputFile.json=${quote(report.path)}`;
  if (report?.kind === 'playwright') {
    const explicit = /\s--(?:list|reporter)(?=[=\s]|$)/.test(command);
    const reporters = explicit ? 'line,json' : withLocalPlaywrightProgress('line,json', env);
    const complete = env.HOTSHEET_RUN_QUARANTINED !== '1' && wholePlaywrightFiles(command).size > 0;
    return `${command}${complete ? ' --forbid-only' : ''} --reporter=${reporters}`;
  }
  if (report?.kind === 'nextest' && !/\s--no-fail-fast(?=\s|$)/.test(command)) {
    // Options must precede a trailing `-- <test args>` passthrough.
    const passthrough = command.search(/\s--(?=\s|$)/);
    return passthrough < 0
      ? `${command} --no-fail-fast`
      : `${command.slice(0, passthrough)} --no-fail-fast${command.slice(passthrough)}`;
  }
  return command;
}

/**
 * HS2-QQYP1J: explicit browser fixture binaries (clients/web/tests/real-ticket-server.ts) bypass
 * the gate's own `npm run test:fixtures` build. Their capability probes cannot tell another
 * worktree's build from this checkout's, so an exact-tree receipt never runs against them.
 * Standalone Playwright runs outside the gate keep honoring both overrides.
 */
export const GATE_SCRUBBED_FIXTURE_OVERRIDES = ['HOTSHEET_TEST_CLI_BIN', 'HOTSHEET_TEST_SERVER_BIN'];

function instrumentedRunner(stage, repo, report) {
  const env = withoutGitRepositoryEnv(process.env);
  // HS2-DKES52: the caller's store can resolve the ticket profile. Stages use their fixtures.
  delete env.HOTSHEET_STORE;
  for (const name of GATE_SCRUBBED_FIXTURE_OVERRIDES) delete env[name];
  if (report?.kind === 'playwright') env.PLAYWRIGHT_JSON_OUTPUT_NAME = report.path;
  let command = instrumentedCommand(stage.command, report, env);
  if (report?.kind === 'nextest') {
    // HS2-664XN4: require nextest's selected and executed counts before reusing failed-case evidence.
    env.CARGO_TERM_COLOR = 'never';
    command = `set -o pipefail\n${command} 2>&1 | tee ${quote(report.transcriptPath)}`;
  }
  if (stage.cargoOutput) {
    const { target, build } = stage.cargoOutput;
    // Pin Cargo's resolved paths after any interactive shell startup changes.
    command = `export CARGO_TARGET_DIR=${quote(target)} CARGO_BUILD_BUILD_DIR=${quote(build)}\n${command}`;
  }
  // Interactive startup can export its own locator or fixture overrides. Clear them again.
  // HS2-YHNT45, HS2-CTMGXP: the stage's whole cohort ends with this gate process, however it ends.
  const script = `unset HOTSHEET_STORE ${GATE_SCRUBBED_FIXTURE_OVERRIDES.join(' ')}\n${command}`;
  return runOwnedStage('zsh', ['-ic', script], { cwd: join(repo, stage.cwd), env });
}

function observedFiles(report, started, command) {
  if (!report) return [];
  try {
    if (statSync(report.path).mtimeMs < started) return [];
    return reportFileTimings(report.kind, readFileSync(report.path, 'utf8'), report.root, command);
  } catch {
    return [];
  }
}

export function importCiTimings(repo, directory) {
  const paths = {
    nextest: join(directory, 'nextest-junit.xml'),
    vitest: join(directory, 'vitest-report.json'),
    playwright: join(directory, 'playwright-report.json'),
  };
  const reports = Object.fromEntries(Object.entries(paths).filter(([, path]) => existsSync(path)));
  const jobs = join(directory, 'jobs.json');
  if (!Object.keys(reports).length && !existsSync(jobs))
    throw new Error('No CI timing artifacts found in the named directory.');
  const roots = { nextest: repo, vitest: join(repo, 'clients/web'), playwright: join(repo, 'clients/web') };
  mkdirSync(dirname(timingPath(repo)), { recursive: true });
  const manifest = read(join(directory, 'manifest.json')) ?? {};
  if (Object.keys(reports).length) importCiReports(timingPath(repo), reports, roots, manifest);
  if (existsSync(jobs)) importCiJobs(timingPath(repo), readFileSync(jobs, 'utf8'), manifest);
  return loadTimingHistory(timingPath(repo));
}

export function inspectTimings(repo) {
  return summarizeTimings(loadTimingHistory(timingPath(repo)));
}

export function inspectObservations(repo) {
  return summarizeObservations(loadTimingHistory(timingPath(repo)));
}

const WEB_LOCKFILE = 'clients/web/package-lock.json';
const KERF_PACKAGES = ['@kerfjs/ui', 'create-kerf-component', 'eslint-plugin-kerfjs', 'kerfjs'];

function kerfDependenciesChanged(repo, { base, changes }) {
  if (!changes.includes(WEB_LOCKFILE)) return false;
  const workPath = join(repo, WEB_LOCKFILE);
  const previous = base ? gitText(repo, ['show', `${base}:${WEB_LOCKFILE}`]) : null;
  const current = existsSync(workPath) ? readFileSync(workPath, 'utf8') : null;
  const packages = (text) => (text === null ? {} : (JSON.parse(text).packages ?? {}));
  const before = packages(previous);
  const after = packages(current);
  return KERF_PACKAGES.some((name) => {
    const path = `node_modules/${name}`;
    return ['version', 'resolved', 'integrity'].some((field) => before[path]?.[field] !== after[path]?.[field]);
  });
}

/**
 * `exercised` is the HS2-N7EY18/HS2-R1D0S5 source index (scripts/gate-browser-exercise.mjs): the
 * specs and provider test titles that render or exercise a changed client module through its hooks.
 */
export function browserStages(
  changes,
  full,
  providerTitles = [],
  testTitles = {},
  exercised = undefined,
  bestEffort = false,
  { earlySpecimenInventory = bestEffort, kerfChanged = false } = {},
) {
  const webChanged = changes.some(
    (path) =>
      path !== 'crates/hotsheet-server/src/lib.rs' &&
      path !== 'docs/contracts/v1/openapi.yaml' &&
      classifyPath(path).groups.includes?.('web'),
  );
  if (!full && !webChanged && !contractInputsChanged(changes)) return [];
  // HS2-FXY4M2: every file and grep alternative keeps the relevance rank the best-effort
  // browser budget orders by; a file added for several reasons keeps its most relevant rank.
  const fileRanks = new Map();
  const files = {
    add(file, rank) {
      fileRanks.set(file, Math.min(rank, fileRanks.get(file) ?? Infinity));
    },
    has: (file) => fileRanks.has(file),
    [Symbol.iterator]: () => fileRanks.keys(),
  };
  files.add(
    'tests/contracts.spec.ts',
    contractInputsChanged(changes) ? BROWSER_RANK.regression : BROWSER_RANK.baseline,
  );
  if (full || webChanged) files.add('tests/shell-composition.spec.ts', BROWSER_RANK.baseline);
  const reasons = [
    full || webChanged
      ? 'real-server contracts and shipped shell composition'
      : 'HS2-PDNJA0: router or OpenAPI contract changed',
  ];
  for (const file of exercised?.files ?? []) files.add(file, BROWSER_RANK.exercised);
  if (exercised?.providerWhole) files.add('tests/providers.spec.ts', BROWSER_RANK.exercised);
  reasons.push(...(exercised?.reasons ?? []));
  const scoped = [];
  const priority = [];
  const earlyRegressions = [];
  /** A `--grep` stage over one spec file; each alternative keeps its rank (HS2-FXY4M2). */
  const grepStage = (file, alternatives, stageReasons, command) => ({
    cwd: 'clients/web',
    group: 'web',
    selected: true,
    command:
      command ??
      `npx playwright test ${quote(file)} --grep ${quote(alternatives.map((entry) => entry.pattern).join('|'))}`,
    reasons: stageReasons,
    browser: { file, alternatives },
  });
  const ranked = (patterns, rank) => patterns.map((pattern) => ({ pattern, rank }));
  const escapeTitle = (title) => title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const inventoryTitles = earlySpecimenInventory ? (exercised?.inventoryTitles ?? []) : [];
  const remainingDemoTitles = (titles) => (titles ?? []).filter((title) => !inventoryTitles.includes(title));
  // HS2-SB0EFN: a whole provider file can spend the CI First budget before scoped demo tests start.
  if (inventoryTitles.length)
    earlyRegressions.push({
      ...grepStage('tests/ux-demo.spec.ts', ranked(inventoryTitles.map(escapeTitle), BROWSER_RANK.regression), [
        'HS2-SB0EFN: check the changed catalog specimen count before wide browser suites',
      ]),
      specimenInventory: true,
    });
  // HS2-QGP012: a Kerf upgrade can change ListHeader alignment without changing its app parents.
  if (kerfChanged) {
    const reason = ['HS2-QGP012: locked Kerf changes exercise Project Sidebar ListHeader alignment'];
    earlyRegressions.push(
      grepStage(
        'tests/providers.spec.ts',
        ranked(
          ['aligns project sidebar highlights, content, and icon hit targets to shared rails$'],
          BROWSER_RANK.regression,
        ),
        reason,
      ),
      grepStage(
        'tests/ux-demo.spec.ts',
        ranked(['composes and operates the complete ProjectSidebar demo$'], BROWSER_RANK.regression),
        reason,
      ),
    );
  }
  // HS2-79GJYG: a full browser command can consume CI First's budget before Playwright reaches
  // the late ux-demo spec. Run the small shared app-shell/demo-state contract first, including
  // catalog specimen counts and the interactive project-tab state that escaped HS2-TGYKHQ.
  const sharedDemoStateChanged = changes.some((path) =>
    /^clients\/web\/src\/ux-demo\/(?:app-shell-demo\.tsx|components\/demo-state\.ts)$/.test(path),
  );
  if (sharedDemoStateChanged)
    priority.push(
      grepStage(
        'tests/ux-demo.spec.ts',
        ranked(
          [
            ...(inventoryTitles.length ? [] : ['labels converted demo specimens through Kerf CatalogExample']),
            'represents the application states extracted from main\\.tsx',
            'operates the project tab bar across pointer, keyboard, and responsive states',
            'reorders demo project tabs through Kerf wireTabBars',
          ],
          BROWSER_RANK.regression,
        ),
        ['HS2-79GJYG: shared demo state needs an early catalog and project-tab browser check'],
      ),
    );
  // HS2-4CX8DH: these parent contracts escaped the exercise index and the CI First budget.
  // Keep the exact cases ahead of broader suites, even when their timing history is missing.
  if (
    changes.some((path) =>
      /^clients\/web\/src\/(?:components\/terminal-drawer\.(?:tsx|css)|features\/terminal-drawer\.ts|terminal-search\.ts)$/.test(
        path,
      ),
    )
  )
    earlyRegressions.push(
      grepStage('tests/ux-demo.spec.ts', ranked(['HS2-174S6X'], BROWSER_RANK.regression), [
        'HS2-4CX8DH: the compact terminal search rail must keep its controls inside the drawer',
      ]),
    );
  if (
    changes.some((path) =>
      /^clients\/web\/src\/(?:app\/runtime\.tsx|features\/hot-sheet-app\.tsx|components\/(?:terminal-bulk-input-dialog|project-close-dialog)\.tsx)$/.test(
        path,
      ),
    )
  )
    earlyRegressions.push(
      grepStage(
        'tests/providers.spec.ts',
        ranked(
          ['keeps remembered-project startup atomic and does not report its intentional work'],
          BROWSER_RANK.regression,
        ),
        ['HS2-4CX8DH: app-root dialogs must leave remembered-project startup quiet during viewport resizes'],
      ),
    );
  for (const path of changes) {
    if (/^clients\/web\/tests\/.*\.spec\.ts$/.test(path) && !path.endsWith('/providers.spec.ts')) {
      const file = path.replace('clients/web/', '');
      const titles = testTitles[path];
      const selectedTitles = file === 'tests/ux-demo.spec.ts' ? remainingDemoTitles(titles) : (titles ?? []);
      if (!titles?.length) files.add(file, BROWSER_RANK.changed);
      else if (selectedTitles.length)
        scoped.push(
          grepStage(file, ranked(selectedTitles.map(escapeTitle), BROWSER_RANK.changed), [
            'changed browser test bodies with statically identified parents',
          ]),
        );
    }
    if (/terminal|dashboard/.test(path)) files.add('tests/terminal-feedback.spec.ts', BROWSER_RANK.heuristic);
    if (/timeline/.test(path)) files.add('tests/ticket-timeline-usage.spec.ts', BROWSER_RANK.heuristic);
  }
  // HS2-WWZS75: startup code must still boot in WebKit on an insecure LAN origin whose random
  // source fails. HS2-2MZWZT escaped to CI because only the provider suite was selected here.
  if (changes.some((path) => /^clients\/web\/src\/(?:app\/|main\.tsx$|browser-id\.ts$)/.test(path))) {
    files.add('tests/terminal-safari.spec.ts', BROWSER_RANK.regression);
    reasons.push('HS2-WWZS75: app startup must boot under degraded WebKit browser APIs');
  }
  const workspaceChromeChanged = changes.some((path) =>
    /^clients\/web\/src\/(?:components\/(?:workspace-controls|app-shell|workspace-header|workspace-composition-surfaces)\.(?:tsx|css)|workspace-toolbar-visibility\.ts|features\/hot-sheet-shell\.tsx)$/.test(
      path,
    ),
  );
  if (workspaceChromeChanged) {
    scoped.push(
      grepStage(
        'tests/mobile-layout.spec.ts',
        ranked(
          ['mobile viewport uses a single-column layout', 'resizing from mobile back to desktop'],
          BROWSER_RANK.regression,
        ),
        ['HS2-P9A21R: workspace navigation must retain reachable phone toggles through resize'],
      ),
    );
    scoped.push(
      grepStage(
        'tests/search-scope.spec.ts',
        ranked(
          ['keeps the workspace title whole when a search changes it to a longer title'],
          BROWSER_RANK.regression,
        ),
        ['HS2-P9A21R: title-only search transitions must remeasure workspace action overflow'],
      ),
    );
    // HS2-4S22C4: HS2-6PZ35D narrowed the phone workspace search from app-shell.tsx and escaped to
    // CI twice, once through these warm-switch width cases and once through the GRAQ2K focus case.
    scoped.push(
      grepStage('tests/project-tab-warm-cache.spec.ts', ranked(['HS2-RDFY4A', 'HS2-C5Y899'], BROWSER_RANK.regression), [
        'HS2-4S22C4: workspace chrome changes must keep the measured workspace search width across switches',
      ]),
    );
  }
  // Provider flows share one large file. A bounded grep preserves the affected shipped parents.
  const patterns = [];
  if (workspaceChromeChanged)
    patterns.push(
      ...ranked(
        [
          'projects Kerf workspace segments through mode transitions',
          // HS2-4S22C4: the second HS2-6PZ35D escape; workspace search focus lives in the same chrome.
          'keeps workspace search focused after Select All deletion',
        ],
        BROWSER_RANK.regression,
      ),
    );
  // HS2-EWF0FT escape: the demo spec is large too; a demo change runs only the tests that open it.
  const demoTitles = remainingDemoTitles(exercised?.demoTitles);
  if (demoTitles.length)
    scoped.push(
      grepStage('tests/ux-demo.spec.ts', ranked(demoTitles.map(escapeTitle), BROWSER_RANK.exercised), [
        'HS2-N7EY18/HS2-R1D0S5: ux-demo tests that open or render the changed module',
      ]),
    );
  // HS2-1DF5PQ: tests in other specs that walk the whole demo catalog, by title.
  for (const [file, titles] of Object.entries(exercised?.scopedTitles ?? {}))
    if (!files.has(file))
      scoped.push(
        grepStage(file, ranked(titles.map(escapeTitle), BROWSER_RANK.exercised), [
          'HS2-1DF5PQ: catalog-walking tests render every ux-demo entry, including a changed or new one',
        ]),
      );
  // HS2-N6QQYX: a quarantined title is grep-inverted by the Playwright config, so selecting it
  // alone would fail the stage with "No tests found"; docs/test-quarantine.md tracks those tests.
  const runnable = (titles) => titles.filter((title) => !/@quarantine\b/.test(title));
  patterns.push(...ranked(runnable(providerTitles).map(escapeTitle), BROWSER_RANK.changed));
  if (changes.includes('clients/web/tests/providers.spec.ts') && !providerTitles.length) {
    files.add('tests/providers.spec.ts', BROWSER_RANK.changed);
    reasons.push('shared or unclassified provider fixture change requires the full affected file');
  }
  if (changes.some((path) => /command/.test(path)))
    patterns.push(...ranked(['command.*(run|launch)', 'launch.*history'], BROWSER_RANK.heuristic));
  if (changes.some((path) => /attachment/.test(path)))
    patterns.push(...ranked(['attachment.*(batch|purpose|image|preview)'], BROWSER_RANK.heuristic));
  if (changes.some((path) => /code-review/.test(path)))
    patterns.push(...ranked(['Code Review', 'associated commits', 'change evidence'], BROWSER_RANK.heuristic));
  if (
    !patterns.length &&
    changes.some((path) => /^clients\/web\/src\/(app\/|state|routing|render|auth|credentials)/.test(path))
  ) {
    files.add('tests/providers.spec.ts', BROWSER_RANK.heuristic);
    reasons.push('shared application infrastructure without a narrower feature boundary requires the provider suite');
  }
  // HS2-R1D0S5: provider tests that render or exercise a changed module through its shipped parent.
  patterns.push(...ranked(runnable(exercised?.providerTitles ?? []).map(escapeTitle), BROWSER_RANK.exercised));
  // Whole-file timing can defer Providers even when a shipped-parent witness is known.
  if (bestEffort && files.has('tests/providers.spec.ts')) {
    const exactPatterns = patterns.filter(
      ({ rank }) => rank === BROWSER_RANK.regression || rank === BROWSER_RANK.exercised,
    );
    if (exactPatterns.length)
      earlyRegressions.push(
        grepStage('tests/providers.spec.ts', exactPatterns, [
          'HS2-2MAA9Q: keep exact affected Providers witnesses before the whole-file budget decision',
        ]),
      );
  }
  const sortedFiles = [...files].sort();
  const result = [
    {
      cwd: 'clients/web',
      group: 'web',
      selected: true,
      command: `npx playwright test ${sortedFiles.map(quote).join(' ')}`,
      reasons,
      browser: { files: sortedFiles.map((file) => ({ file, rank: fileRanks.get(file) })) },
    },
  ];
  // HS2-3R7DK6: an exercised-module whole-file unit can be deferred, so it cannot replace
  // the changed-case floor. The whole file retains its exercised rank and CI coverage.
  const providerPatterns = files.has('tests/providers.spec.ts')
    ? patterns.filter((entry) => bestEffort && entry.rank === BROWSER_RANK.changed)
    : patterns;
  if (providerPatterns.length)
    result.push(
      grepStage(
        'tests/providers.spec.ts',
        providerPatterns,
        ['affected provider-backed parent flows'],
        `npx playwright test tests/providers.spec.ts --grep ${quote(providerPatterns.map((entry) => entry.pattern).join('|'))}`,
      ),
    );
  return [
    {
      cwd: 'clients/web',
      group: 'web',
      selected: true,
      command: 'npm run test:fixtures',
      reasons: ['build the real-server browser fixtures once before the selected flows'],
      earlyBrowser: earlyRegressions.length > 0,
    },
    ...earlyRegressions.map((stage) => ({
      ...stage,
      force: true,
      earlyBrowser: true,
      command: `${stage.command} --retries 0`,
    })),
    ...priority,
    ...result,
    ...scoped.filter(
      (stage) => ![...files].some((file) => stage.command.startsWith(`npx playwright test ${quote(file)} --grep `)),
    ),
  ];
}

/**
 * HS2-HW6VED: the engines the selected and deferred Playwright stages actually run, and the CI
 * browser matrix that covers what is deferred. A handoff quotes these facts instead of
 * describing a focused WebKit group, or a Chromium full suite, as a full engine matrix. Evidence
 * only: it never changes a check's key or selection. A repository without the web client or
 * workflows reports `null`.
 */
export function browserEvidence(repo, selected, deferred) {
  if (![join('clients/web', 'playwright.config.ts'), ...WORKFLOWS].every((path) => existsSync(join(repo, path))))
    return null;
  const local = gateBrowserCoverage(selected, repo);
  const ci = ciBrowserMatrix(repo).map(({ workflow, job, defaultEngine, engines, files, grep, specLaunched }) => ({
    workflow,
    job,
    defaultEngine,
    engines,
    files,
    grep,
    specLaunched,
  }));
  return { local, deferred: gateBrowserCoverage(deferred, repo), ci };
}

/** HS2-A4HD9X: only directly changed packages receive their measured baseline. */
/**
 * HS2-K1WG2E: watcher sources feed live invalidation. Under the CI First budget the full Rust
 * stage can stop before reaching the HTTP watcher contract, so a watcher change runs that contract
 * as a forced, retries-off stage ahead of the long suites.
 */
export const WATCHER_SOURCE =
  /^crates\/hotsheet-server\/src\/(?:watcher|store_watch_scope|target_store_watch|code_ref_watch)\.rs$/;
export const WATCHER_CONTRACT_COMMAND =
  "cargo nextest run -p hotsheet-server --test http --retries 0 -E 'test(/watcher|registered_store_gets_its_own_watcher/)'";

export function watcherStages(changes, platform = process.platform) {
  if (!changes.some((path) => WATCHER_SOURCE.test(path))) return [];
  const stages = [
    {
      cwd: '.',
      group: 'rust',
      selected: true,
      force: true,
      command: WATCHER_CONTRACT_COMMAND,
      reasons: ['HS2-K1WG2E: watcher sources changed; run the HTTP watcher invalidation contract first'],
    },
  ];
  if (linuxWatcherCoverage(changes, platform)?.runsHere)
    stages.push({
      cwd: '.',
      group: 'rust',
      selected: true,
      force: true,
      command: LINUX_WATCHER_COMMAND,
      reasons: ['HS2-E13GV2: watcher sources changed on a Linux host; run the Linux-native watcher cases'],
    });
  return stages;
}

/**
 * HS2-E13GV2: Linux-native watcher regressions (`#[cfg(target_os = "linux")]` cases in the server
 * watcher) cannot run on a macOS or Windows host. On Linux they run as a forced stage; elsewhere the
 * plan, log and receipt name them as deferred to CI so a handoff cites the green Linux CI job.
 */
export const LINUX_WATCHER_COMMAND =
  "cargo nextest run -p hotsheet-server --lib --retries 0 -E 'test(/hs2_c3req1_linux_/)'";

export function linuxWatcherCoverage(changes, platform = process.platform) {
  const files = changes.filter((path) => WATCHER_SOURCE.test(path));
  if (!files.length) return null;
  const runsHere = platform === 'linux';
  return {
    files,
    command: LINUX_WATCHER_COMMAND,
    runsHere,
    summary: runsHere
      ? `Linux-only watcher regressions run locally after ${files.join(', ')}`
      : `Linux-only watcher regressions (hs2_c3req1_linux_*) after ${files.join(', ')}; cite the green Linux CI Rust job`,
  };
}

const MACOS_SAVER_COMMAND = 'bash clients/macos-screensaver/check.sh --build-web';
const MACOS_SAVER_INPUTS = new Set([
  'clients/web/package.json',
  'clients/web/package-lock.json',
  'clients/web/scripts/remify-css.mjs',
  'clients/web/scripts/write-standby-saver-fixture.mts',
  'clients/web/src/components/glance-gauge.css',
  'clients/web/src/components/glance-gauge.tsx',
  'clients/web/src/components/standby-screen.css',
  'clients/web/src/components/standby-screen.tsx',
  'clients/web/src/hot-sheet-tokens.css',
  'clients/web/src/json-value.ts',
  'clients/web/src/live-state-icons.ts',
  'clients/web/src/live-state.ts',
  'clients/web/src/server-response-parsers.ts',
  'clients/web/src/standby.ts',
  'clients/web/src/top-layer-overlay.ts',
  'clients/web/vite.saver.config.ts',
]);

/** HS2-CWP7G0: the saver needs the native AppKit and WebKit harness. */
export function macosSaverStages(changes, platform = process.platform) {
  if (platform !== 'darwin') return [];
  const affected = changes.some(
    (path) =>
      path.startsWith('clients/macos-screensaver/') ||
      path.startsWith('clients/web/src/standby-saver/') ||
      MACOS_SAVER_INPUTS.has(path),
  );
  if (!affected) return [];
  return [
    {
      cwd: '.',
      group: 'macos',
      selected: true,
      force: true,
      command: MACOS_SAVER_COMMAND,
      reasons: ['HS2-CWP7G0: native screen saver or standby page inputs changed'],
    },
  ];
}

export function performanceStages(changes) {
  const stages = [];
  if (changes.some((path) => /^crates\/|^Cargo\.(toml|lock)$|^scripts\/perf-ticketing\.mjs$/.test(path)))
    stages.push({
      cwd: '.',
      group: 'rust',
      selected: true,
      force: true,
      command: 'node scripts/perf-ticketing.mjs',
      reasons: ['testing:perf selects the synthetic local ticketing baseline for Rust changes'],
    });
  if (changes.some((path) => path.startsWith('migrator/')))
    stages.push({
      cwd: 'migrator',
      group: 'migrator',
      selected: true,
      force: true,
      command: 'npm run test:performance',
      reasons: ['testing:perf selects the synthetic PGLite export baseline for migrator changes'],
    });
  if (changes.some((path) => path.startsWith('clients/web/')))
    stages.push({
      cwd: 'clients/web',
      group: 'web',
      selected: true,
      force: true,
      command: 'npm run test:performance',
      reasons: ['testing:perf selects the web performance baseline'],
    });
  return stages;
}

/** HS2-FXY4M2: declared cases per spec file a budgeted browser stage names, for per-case estimates. */
function browserCaseCounts(repo, stages) {
  const files = new Set(
    stages.flatMap((stage) =>
      stage.browser ? (stage.browser.files?.map((entry) => entry.file) ?? [stage.browser.file]) : [],
    ),
  );
  const counts = {};
  for (const file of files) {
    const path = join(repo, 'clients/web', file);
    if (existsSync(path)) counts[file] = countDeclaredTests(readFileSync(path, 'utf8'));
  }
  return counts;
}

function budgetConfig(repo) {
  const config = read(join(repo, 'scripts/gate-budget.json'));
  if (!Number.isSafeInteger(config?.defaultBudgetMs) || config.defaultBudgetMs <= 0 || Object.keys(config).length !== 1)
    throw new Error('Checked-in gate budget config needs a positive defaultBudgetMs.');
  return config;
}

function toolVersions(repo, versions) {
  const toolchain = join(repo, 'rust-toolchain.toml');
  const commands = ['node --version', 'npm --version', 'rustc --version', 'cargo --version'];
  const hasPin = existsSync(toolchain);
  if (hasPin) commands.push('cargo clippy --version');
  const observed =
    versions ??
    commands.map((command) => {
      const result = spawnSync('zsh', ['-ic', command], { cwd: repo, encoding: 'utf8' });
      if (result.status !== 0) throw new Error(`Toolchain evidence unavailable: ${command}`);
      return [command, parseToolVersion(command, result.stdout)];
    });
  if (!hasPin) return observed;

  // HS2-YHG5HC: check what the login shell selected, leaving any Cargo wrapper in place.
  const pinned = readFileSync(toolchain, 'utf8').match(/^\s*channel\s*=\s*["'](1\.(\d+)\.\d+)["']/m);
  if (!pinned) throw new Error('rust-toolchain.toml must pin an exact Rust version.');
  const [, release, minor] = pinned;
  const byCommand = new Map(observed);
  const expected = [
    ['rustc --version', `rustc ${release}`],
    ['cargo --version', `cargo ${release}`],
    ['cargo clippy --version', `clippy 0.1.${minor}`],
  ];
  const mismatches = expected.flatMap(([command, version]) => {
    const selected = byCommand.get(command)?.split(/\s+/, 2).join(' ');
    return selected === version ? [] : [`${command} selected ${selected ?? 'no version'} (expected ${version})`];
  });
  if (mismatches.length) {
    throw new Error(
      `rust-toolchain.toml pins Rust ${release}. The login shell selected off-pin tools.\n${mismatches.join('\n')}\n` +
        'Configure the pinned toolchain in the login shell used by scripts/check.sh and keep your existing Cargo wrapper.',
    );
  }
  return observed;
}

function environmentHash() {
  return hash(
    Object.fromEntries(
      [
        'CI',
        'NODE_OPTIONS',
        'RUSTFLAGS',
        'CARGO_ENCODED_RUSTFLAGS',
        'CARGO_TARGET_DIR',
        'PLAYWRIGHT_BROWSER',
        'PLAYWRIGHT_BROWSERS_PATH',
        // HS2-XW38CB: clients/web/playwright.config.ts reads these; a different worker count,
        // retry allowance or quarantine opt-in is a different browser run, not the same evidence.
        'HOTSHEET_PLAYWRIGHT_WORKERS',
        'HOTSHEET_PLAYWRIGHT_RETRIES',
        'HOTSHEET_RUN_QUARANTINED',
      ].map((name) => [name, process.env[name] ?? null]),
    ),
  );
}

function keyedStage(stage, options, context, inputs) {
  const identity = { context, stage: { cwd: stage.cwd, command: stage.command, group: stage.group }, inputs };
  const cargoOutput = options.cargoOutputs?.forStage(stage);
  if (!cargoOutput) return { ...stage, key: hash(identity) };
  return { ...stage, cargoOutput, key: hash({ ...identity, cargoOutput }) };
}

/**
 * HS2-9G0M3V: the project's declared smoke checks for a batch push: build or compile, lint and a
 * fast sanity set. They never expand to affected suites, and browser suites are refused.
 */
export function smokeStages(repo) {
  const config = read(join(repo, 'scripts/gate-smoke.json'));
  if (
    !config ||
    Object.keys(config).some((key) => key !== 'stages') ||
    !Array.isArray(config.stages) ||
    !config.stages.length
  )
    throw new Error('scripts/gate-smoke.json must declare a non-empty "stages" list and nothing else.');
  const seen = new Set();
  return config.stages.map((stage) => {
    if (
      !stage ||
      Object.keys(stage).some((key) => !['cwd', 'command', 'reason'].includes(key)) ||
      ![stage.cwd, stage.command, stage.reason].every((value) => typeof value === 'string' && value.trim())
    )
      throw new Error('Each smoke stage declares exactly a cwd, a command and a reason.');
    if (/\bplaywright\b|test:browser|test:e2e/.test(stage.command))
      throw new Error(`Smoke stages never run browser suites: ${stage.command}`);
    const id = `${stage.cwd}::${stage.command}`;
    if (seen.has(id)) throw new Error(`Duplicate smoke stage: ${id}`);
    seen.add(id);
    return {
      cwd: stage.cwd,
      command: stage.command,
      group: 'always',
      selected: true,
      force: true,
      budgetReason: 'smoke profile',
      reasons: [stage.reason],
    };
  });
}

function prepareSmoke(repo, baseRef, versions, options) {
  if (
    options.tier ||
    options.budgetMs !== undefined ||
    options.ticket ||
    options.analyzed?.length ||
    options.proposed?.length
  )
    throw new Error(
      '--smoke cannot be combined with --full, --ticket, --tier, --t2-stage, --propose-stage, --budget or --host-only.',
    );
  const state = collect(repo, baseRef);
  const checks = smokeStages(repo);
  const tools = toolVersions(repo, versions);
  const dependencies = verifyInstalledDependencies(
    repo,
    checks.map((stage) => stage.cwd),
  );
  const profile = { smoke: true };
  const context = {
    version: 2,
    base: state.base,
    budgetMs: null,
    tier: 'smoke',
    analyzed: [],
    profile,
    tools,
    dependencies,
    platform: process.platform,
    arch: process.arch,
    environment: environmentHash(),
  };
  // Every smoke check reads the whole tree: the receipt is exact for the batch commit.
  const entries = git(repo, ['ls-files', '--stage', '-z']).split('\0').filter(Boolean);
  const keyed = checks.map((stage) => keyedStage(stage, options, context, entries));
  const smoke = new Set(checks.map((stage) => `${stage.cwd}::${stage.command}`));
  const deferred = parseCheckScript(readFileSync(join(repo, 'scripts/check-full.sh'), 'utf8'))
    .filter((stage) => !smoke.has(`${stage.cwd}::${stage.command}`))
    .map((stage) => ({ ...stage, reasons: ['HS2-9G0M3V smoke profile: the batch CI run tests this'] }));
  const common = resolve(repo, git(repo, ['rev-parse', '--git-common-dir']));
  return {
    ...state,
    mode: 'smoke',
    smoke: true,
    stages: [],
    profile,
    tier: 'smoke',
    budgetMs: null,
    floorOverBudget: false,
    checks: keyed,
    deferred,
    platformCfg: platformCfgForRepo(repo, state.base, state.changes),
    linuxWatcher: linuxWatcherCoverage(state.changes),
    key: hash({ context, tree: state.tree, checks: keyed.map((stage) => stage.key) }),
    cache: join(common, 'hotsheet-local-gate'),
    tools,
  };
}

/**
 * HS2-FR24AC: the web unit test files with their sources (paths from clients/web), and the binary
 * suites that a policy floor must never select. Empty when the checkout has no web client.
 */
export function webTestSources(repo) {
  const web = join(repo, 'clients/web');
  const tests = [];
  const walk = (directory, prefix) => {
    let entries;
    try {
      entries = readdirSync(join(web, directory), { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = `${prefix}${entry.name}`;
      if (entry.isDirectory()) walk(path, `${path}/`);
      else if (/\.test\.ts$/u.test(entry.name)) tests.push({ path, source: readFileSync(join(web, path), 'utf8') });
    }
  };
  walk('src', 'src/');
  let binary = [];
  try {
    const listed = readFileSync(join(web, 'scripts/vitest-binary-suites.mjs'), 'utf8');
    const block = /BINARY_SUITES\s*=\s*\[([^\]]*)\]/u.exec(listed)?.[1] ?? '';
    binary = [...block.matchAll(/'([^']+)'/gu)].map((match) => match[1]);
  } catch {
    // No binary list: no web suite launches binaries here.
  }
  return [tests, binary];
}

// HS2-B5GH05: record the platform matrix this host cannot cover and exclude the dedicated cross-target stage.
function hostOnlyEvidence(omittedChecks) {
  const { platform, arch } = process;
  const os = { darwin: 'macos', win32: 'windows' }[platform] ?? platform;
  const targetArch = arch === 'x64' ? 'x86_64' : arch;
  return {
    platform,
    arch,
    omittedTargets: [...CORE_TARGETS, ...TAURI_TARGETS]
      .filter((target) => target.os !== os || target.arch !== targetArch)
      .map((target) => target.target),
    omittedChecks: omittedChecks.map(({ cwd, command }) => ({ cwd, command, target: windowsCfgTarget })),
  };
}

export function prepare(repo, baseRef, full = false, versions, options = {}) {
  if (options.smoke) {
    if (full || options.hostOnly)
      throw new Error(
        '--smoke cannot be combined with --full, --ticket, --tier, --t2-stage, --propose-stage, --budget or --host-only.',
      );
    return prepareSmoke(repo, baseRef, versions, options);
  }
  if (options.hostOnly && options.budgetMs !== undefined)
    throw new Error('--host-only cannot be combined with --budget.');
  const state = collect(repo, baseRef);
  const edgePreview = edgePreviewForRepo(repo, state.base, state.changes);
  const profile =
    options.profile ??
    readTicketProfile(repo, {
      ticket: options.ticket, dirty: state.dirty, observeBreaker: !options.hostOnly, persistBreaker: false,
    });
  if (options.tier && profile.ticket && options.tier !== profile.tier)
    throw new Error(`--tier ${options.tier} conflicts with ${profile.ticket} tag tier:${profile.tier}.`);
  const tier = options.tier ?? profile?.tier ?? 'T1';
  // HS2-ZGS7JP: CI First budgets every tier, T2 included, and defers the rest to CI.
  const bestEffort = !options.hostOnly && profile?.bestEffort === true;
  if (
    !options.hostOnly &&
    !bestEffort &&
    tier === 'T2' &&
    (options.budgetMs !== undefined || profile?.budgetMs !== undefined)
  )
    throw new Error('T2 analyzed selection has no time budget; omit --budget.');
  const stages = parseCheckScript(readFileSync(join(repo, 'scripts/check-full.sh'), 'utf8'));
  const selected = plan({
    stages,
    changes: state.changes,
    fallback: [...state.fallback, ...(full ? ['explicit full local gate'] : [])],
  });
  const tools = toolVersions(repo, versions);
  const entries = git(repo, ['ls-files', '--stage', '-z']).split('\0').filter(Boolean);
  const testTitles = {};
  for (const path of state.changes.filter((path) => /^clients\/web\/tests\/.*\.spec\.ts$/.test(path))) {
    if (!state.base) continue;
    const workPath = join(repo, path);
    testTitles[path] = changedBrowserTitles(
      path,
      gitText(repo, ['show', `${state.base}:${path}`]),
      existsSync(workPath) ? readFileSync(workPath, 'utf8') : null,
      gitText(repo, ['diff', '--no-ext-diff', '--no-textconv', '--unified=0', state.base, '--', path]),
    );
  }
  const highImpactBrowser = highImpactBrowserChange(state.changes);
  const browser = browserStages(
    state.changes,
    selected.mode === 'full' || profile?.browser === true || highImpactBrowser,
    testTitles['clients/web/tests/providers.spec.ts'] ?? [],
    testTitles,
    withSpecimenInventory(exerciseIndexForRepo(repo, state.changes), {
      changes: state.changes,
      readBase: (path) => (state.base ? gitText(repo, ['show', `${state.base}:${path}`]) : null),
      readWorking: (path) => (existsSync(join(repo, path)) ? readFileSync(join(repo, path), 'utf8') : null),
      demoSpec: existsSync(join(repo, 'clients/web/tests/ux-demo.spec.ts'))
        ? readFileSync(join(repo, 'clients/web/tests/ux-demo.spec.ts'), 'utf8')
        : null,
    }),
    bestEffort && !highImpactBrowser && !profile?.browser,
    { earlySpecimenInventory: profile?.bestEffort === true, kerfChanged: kerfDependenciesChanged(repo, state) },
  ).map((stage) =>
    highImpactBrowser
      ? {
          ...stage,
          force: true,
          reasons: [...stage.reasons, 'HS2-RRNZYN: high-impact shared state requires a shipped-flow browser check'],
        }
      : stage,
  );
  // HS2-H03GBF: changed root tooling tests, and the tests a changed fixture reaches, run under the
  // read-tracking preload with the static checks, so the CI First clock never defers the undeclared-read
  // check. A narrowed tooling stage running the same tests is then redundant.
  const rootTestReads = rootTestReadStage(state.changes, readManifest(repo));
  // HS2-FR24AC: the web policy tests a changed spec or a changed file they read reaches, with the static
  // checks, so the CI First clock never defers them with `npm run test:unit`.
  const webPolicy = webPolicyTestStage(state.changes, ...webTestSources(repo));
  const rustSourcePolicy = rustSourcePolicyStage(state.changes);
  const rustWorkspacePolicy = rustWorkspacePolicyStage(state.changes);
  let affected = [
    ...watcherStages(state.changes),
    ...macosSaverStages(state.changes),
    ...(rootTestReads ? [rootTestReads] : []),
    ...(webPolicy ? [webPolicy] : []),
    ...(rustSourcePolicy ? [rustSourcePolicy] : []),
    ...(rustWorkspacePolicy ? [rustWorkspacePolicy] : []),
    ...browser.filter((stage) => stage.earlyBrowser),
    ...selected.stages.filter(
      (stage) => stage.selected && !(rootTestReads && stage.group === 'tooling' && stage.command === rootTestReads.command),
    ),
    ...browser.filter((stage) => !stage.earlyBrowser),
  ];
  if (profile?.browser && affected.some((stage) => stage.command.startsWith('npx playwright test '))) {
    const files = [
      ...new Set(
        affected
          .filter((stage) => stage.command.startsWith('npx playwright test '))
          .flatMap((stage) => [...stage.command.matchAll(/'?(tests\/[^' ]+\.spec\.ts)'?/g)].map((match) => match[1])),
      ),
    ].sort();
    affected = [
      ...affected.filter((stage) => stage.specimenInventory || !stage.command.startsWith('npx playwright test ')),
      {
        cwd: 'clients/web',
        group: 'web',
        selected: true,
        force: true,
        command: `npx playwright test ${files.map(quote).join(' ')}`,
        reasons: ['testing:browser selects full affected Playwright files'],
      },
    ];
  }
  if (profile?.perf) {
    const performance = performanceStages(state.changes);
    if (!performance.length) throw new Error('testing:perf has no configured baseline for these changed paths.');
    affected.push(...performance);
  }
  const omitted = options.hostOnly
    ? affected.filter((stage) => stage.command === 'node scripts/windows-cfg-check.mjs')
    : [];
  const hostOnly = options.hostOnly ? hostOnlyEvidence(omitted) : null;
  const eligible = omitted.length ? affected.filter((stage) => !omitted.includes(stage)) : affected;
  const config = budgetConfig(repo);
  const budgetMs = hostOnly
    ? null
    : bestEffort
      ? (options.budgetMs ?? profile.budgetMs)
      : tier === 'T2' || profile?.deep
        ? null
        : (options.budgetMs ?? profile?.budgetMs ?? config.defaultBudgetMs);
  const budgeted = selectBudget({
    stages: [...selected.stages.filter((stage) => !stage.selected), ...eligible],
    changes: state.changes,
    history: options.timingHistory ?? loadTimingHistory(timingPath(repo)),
    budgetMs,
    tier,
    analyzed: options.analyzed ?? [],
    proposed: options.proposed ?? [],
    full: Boolean(hostOnly) || selected.mode === 'full' || profile?.deep === true,
    fullReason: hostOnly ? 'affected host-native check' : profile?.deep ? 'deep-testing tag' : 'full fallback',
    bestEffort,
    browserCaseCounts: browserCaseCounts(repo, eligible),
  });
  for (const stage of omitted) {
    budgeted.stages.push({
      ...stage,
      selected: false,
      budgetReason: 'cross-target check omitted in host-only mode',
    });
  }
  const chosen = budgeted.selected;
  // HS2-PNBH4X: refuse a stale or missing install in any selected Node package, and bind the exact
  // installed tree into every receipt so evidence from one install is never reused for another.
  const dependencies = verifyInstalledDependencies(
    repo,
    chosen.map((stage) => stage.cwd),
  );
  // HS2-Q5XAAK: discovery explains the plan but does not change the verified inputs.
  const profileIdentity = { ...profile };
  delete profileIdentity.reason;
  delete profileIdentity.ciFirstRecovery;
  delete profileIdentity.ciFirstObservedMain;
  const context = {
    version: 2,
    base: state.base,
    budgetMs,
    tier: budgeted.tier,
    analyzed: options.analyzed ?? [],
    proposed: options.proposed ?? [],
    profile: profileIdentity,
    testPlan: options.testPlan ? planIdentity(options.testPlan) : null,
    ...(hostOnly ? { hostOnly } : {}),
    tools,
    dependencies,
    platform: process.platform,
    arch: process.arch,
    environment: environmentHash(),
  };
  const checks = chosen.map((stage) => {
    const inputs = entries.filter((entry) => {
      if (stage.group === 'always') return true;
      const path = entry.slice(entry.indexOf('\t') + 1);
      const groups = classifyPath(path).groups;
      return groups === 'full' || groups.includes(stage.group);
    });
    return keyedStage(stage, options, context, inputs);
  });
  const key = hash({ context, tree: state.tree, checks: checks.map((stage) => stage.key) });
  const common = resolve(repo, git(repo, ['rev-parse', '--git-common-dir']));
  return {
    ...state,
    edgePreview,
    ...selected,
    ...budgeted,
    ...(hostOnly ? { hostOnly } : {}),
    profile,
    checks,
    testPlan: options.testPlan ?? null,
    testPlanEstimate: options.testPlan ? planEstimate(options.testPlan) : null,
    browserCoverage: browserEvidence(repo, checks, budgeted.deferred),
    // HS2-A7X8F5: Rust cfg branches this host never compiles; derived from the tree, not a key input.
    platformCfg: platformCfgForRepo(repo, state.base, state.changes),
    linuxWatcher: linuxWatcherCoverage(state.changes),
    key,
    cache: join(common, 'hotsheet-local-gate'),
    tools,
  };
}

/** A passing T2 receipt for the current tree whose recorded selection reproduces its exact key. */
function recordedT2Selection(repo, base, full, versions, selection) {
  const cache = join(resolve(repo, git(repo, ['rev-parse', '--git-common-dir'])), 'hotsheet-local-gate');
  if (!existsSync(cache)) return undefined;
  const { tree } = collect(repo, base);
  for (const name of readdirSync(cache)) {
    if (!name.endsWith('.json') || name.startsWith('stage-')) continue;
    const receipt = read(join(cache, name));
    if (
      receipt?.tree !== tree ||
      receipt.tier !== 'T2' ||
      !Array.isArray(receipt.analyzed) ||
      !(receipt.analyzed.length || receipt.proposed?.length)
    )
      continue;
    const candidate = { ...selection, analyzed: receipt.analyzed, proposed: receipt.proposed ?? [] };
    let before;
    try {
      before = prepare(repo, base, full, versions, candidate);
    } catch {
      continue;
    }
    if (before.key === receipt.key) return { selection: candidate, before };
  }
  return undefined;
}

/**
 * HS2-PTDKWV: the timing history a passing gate planned with (its HS2-JRCAGB pinned snapshot), kept
 * content-addressed beside the receipts so a later lookup on the same inputs can replan with it.
 * Only the most recent snapshots are kept.
 */
const TIMING_SNAPSHOTS_KEPT = 32;
const timingSnapshotPath = (cache, digest) => join(cache, `timing-${digest}.json.gz`);

function saveTimingSnapshot(cache, history) {
  const body = JSON.stringify(history),
    digest = createHash('sha256').update(body).digest('hex'),
    path = timingSnapshotPath(cache, digest);
  mkdirSync(cache, { recursive: true });
  if (!existsSync(path)) writeFileSync(path, gzipSync(body));
  else utimesSync(path, new Date(), new Date());
  const stale = readdirSync(cache)
    .filter((name) => /^timing-[0-9a-f]{64}\.json\.gz$/.test(name))
    .map((name) => ({ path: join(cache, name), mtime: statSync(join(cache, name)).mtimeMs }))
    .sort((a, b) => b.mtime - a.mtime)
    .slice(TIMING_SNAPSHOTS_KEPT);
  for (const entry of stale) if (entry.path !== path) rmSync(entry.path, { force: true });
  return digest;
}

/** The snapshot named by `digest`, or undefined when it is missing, unreadable or does not match. */
function loadTimingSnapshot(cache, digest) {
  if (typeof digest !== 'string' || !/^[0-9a-f]{64}$/.test(digest)) return undefined;
  try {
    const body = gunzipSync(readFileSync(timingSnapshotPath(cache, digest))).toString('utf8');
    if (createHash('sha256').update(body).digest('hex') !== digest) return undefined;
    const history = JSON.parse(body);
    return history?.version === 1 && history.stages && history.files ? history : undefined;
  } catch {
    return undefined;
  }
}

/**
 * HS2-PTDKWV: a passing receipt for this tree whose own pinned timing snapshot reproduces its exact
 * key. Timing only chooses among optional checks, so replanning with the snapshot that receipt ran
 * under changes nothing else: every command, input blob, policy, profile, tool, dependency and
 * environment value is still in the key, and any difference fails closed. `usable` limits which
 * receipts may stand in (a run that is not verifying never reuses runtime-deferred evidence).
 */
function recordedTimingSelection(repo, base, full, versions, selection, tree, usable) {
  const cache = join(resolve(repo, git(repo, ['rev-parse', '--git-common-dir'])), 'hotsheet-local-gate');
  if (!existsSync(cache)) return undefined;
  for (const name of readdirSync(cache)) {
    if (!name.endsWith('.json') || name.startsWith('stage-')) continue;
    const receipt = read(join(cache, name));
    if (receipt?.tree !== tree || typeof receipt.timingSnapshot !== 'string' || !usable(receipt)) continue;
    const timingHistory = loadTimingSnapshot(cache, receipt.timingSnapshot);
    if (!timingHistory) continue;
    const candidate = { ...selection, timingHistory };
    let before;
    try {
      before = prepare(repo, base, full, versions, candidate);
    } catch {
      continue;
    }
    if (before.key === receipt.key) return { selection: candidate, before };
  }
  return undefined;
}

/** HS2-FXY4M2: the browser case split a handoff quotes, naming every case left to CI. */
export function browserBudgetLine(browser) {
  const list = (names) => names.map((name) => `\n  ${name}`).join('');
  const over = browser.keptOverBudgetCases.length
    ? `; ${browser.keptOverBudgetCases.length} kept over budget by ${browser.keptOverBudgetMs}ms:${list(browser.keptOverBudgetCases)}`
    : '';
  return `Browser cases (HS2-FXY4M2): ${browser.mandatory} changed-spec, ${browser.kept} changed-module and ${browser.selected} budgeted case(s) planned in ${browser.plannedMs}ms of the ${Math.max(0, browser.remainingMs)}ms left after the floor${over}; ${browser.deferred} deferred to CI${
    browser.deferredCases.length ? `:${list(browser.deferredCases)}` : ''
  }`;
}

/** HS2-A7X8F5: a handoff quotes this so nobody reads a pass on this host as other-platform evidence. */
function logPlatformCfg(prepared, log) {
  const scope = prepared.hostOnly ? 'outside host-only verification' : 'deferred to CI';
  if (prepared.platformCfg?.files.length) log(`Platform cfg code ${scope}: ${prepared.platformCfg.summary}`);
  if (prepared.linuxWatcher && !prepared.linuxWatcher.runsHere)
    log(`Linux-only watcher tests ${scope}: ${prepared.linuxWatcher.summary}`);
}

export function runGate(options = {}) {
  const {
    repo = root,
    base,
    full = false,
    inspect = false,
    verify = false,
    runner,
    // Test seam: the per-case report a stage writes; production derives it from the command.
    reportFor: stageReport = runner ? () => null : reportFor,
    versions,
    budgetMs,
    tier,
    analyzed,
    proposed,
    ticket,
    profile,
    testPlan,
    smoke = false,
    hostOnly = false,
    cargoOutputs = runner ? undefined : cargoGateOutputs(repo),
    // Test seam (HS2-9RG6X7): the `cargo nextest --version` probe; null skips it.
    nextestProbe = runner ? null : probeNextestVersion,
    log = console.log,
    env = withoutGitRepositoryEnv(process.env),
    // Test seam: the clock the best-effort budget is measured on (HS2-ZGS7JP).
    clock = Date.now,
    job = false,
    jobArgs = [],
    jobPlanKey,
    jobWrite,
  } = options;
  if (job && (verify || inspect || jobPlanKey)) throw new Error('--job cannot inspect, verify or nest a Job.');
  if (smoke && testPlan) throw new Error('--smoke cannot be combined with --test-plan.');
  const ignoredOverrides = GATE_SCRUBBED_FIXTURE_OVERRIDES.filter((name) => env[name]);
  if (ignoredOverrides.length && !inspect)
    log(`HS2-QQYP1J: ignoring ${ignoredOverrides.join(', ')}; gate browser stages use this checkout's fixture build.`);
  // HS2-JRCAGB: another worktree can record estimates during this run. Revalidate the
  // actual test inputs against the original selection, then read fresh estimates next time.
  let selection = {
    budgetMs,
    tier,
    analyzed,
    proposed,
    ticket,
    profile,
    smoke,
    hostOnly,
    cargoOutputs,
    timingHistory: loadTimingHistory(timingPath(repo)),
  };
  // HS2-RRNZYN: persist a reviewed plan outside the source tree, bound to the tree
  // it describes. Bare push hooks may reuse it only for the same exact tree.
  if (!smoke) {
    const initial = collect(repo, base);
    const common = resolve(repo, git(repo, ['rev-parse', '--git-common-dir']));
    const cache = join(common, 'hotsheet-local-gate');
    const resolved = profile ?? readTicketProfile(repo, {
      ticket, dirty: initial.dirty, observeBreaker: !hostOnly, persistBreaker: !inspect,
    });
    if (resolved.developmentStrategy?.ci_first_circuit_breaker) {
      selection = { ...selection, profile: resolved };
      if (!inspect && resolved.ciFirstRecovery)
        log(
          `CI First recovery (HS2-KW2R9T): ${resolved.ciFirstRecovery} A reviewed plan and exact-tree receipt are required.`,
        );
    }
    const manifest = testPlan
      ? JSON.parse(readFileSync(resolve(repo, testPlan), 'utf8'))
      : storedTestPlan(cache, { tree: initial.tree, base: initial.base, ticket: resolved.ticket, host_only: hostOnly });
    if (manifest) {
      validateTestPlan(manifest, { ...initial, profile: resolved, hostOnly });
      if (analyzed?.length && JSON.stringify(analyzed) !== JSON.stringify(manifest.analyzed))
        throw new Error('HS2-RRNZYN: --t2-stage conflicts with the reviewed test plan.');
      if (proposed?.length && JSON.stringify(proposed) !== JSON.stringify(manifest.proposed))
        throw new Error('HS2-RRNZYN: --propose-stage conflicts with the reviewed test plan.');
      selection = {
        ...selection,
        profile: resolved,
        ticket: manifest.ticket,
        analyzed: manifest.analyzed,
        proposed: manifest.proposed,
        testPlan: manifest,
      };
    } else if (testPlan) {
      throw new Error('HS2-RRNZYN: reviewed test plan unavailable.');
    } else if (!inspect && resolved.developmentStrategy && !resolved.bestEffort) {
      // HS2-ZGS7JP: a CI First run is its own budgeted plan; a reviewed plan stays optional.
      throw new Error('HS2-RRNZYN: configured projects require --test-plan <reviewed.json> for this tree.');
    }
  }
  let before;
  try {
    before = prepare(repo, base, full, versions, selection);
  } catch (error) {
    if (analyzed?.length || proposed?.length || !/T2 needs an explicit analyzed/.test(error.message)) throw error;
    // HS2-BNAYKG: push.sh and the pre-push hook run a bare check; reuse the exact receipt
    // of the passing --t2-stage run for this tree instead of refusing every T2 push.
    const reused = recordedT2Selection(repo, base, full, versions, selection);
    if (!reused) throw new Error(`${error.message} Pass --t2-stage <cwd::command> for each analyzed check.`);
    ({ selection, before } = reused);
  }
  // HS2-PTDKWV: this gate's own passing run may have moved the timing estimates that choose optional
  // browser units. Without an exact receipt for the live plan, accept one whose pinned snapshot
  // reproduces its key on these same inputs.
  if (!inspect && !before.smoke) {
    const current = read(join(before.cache, `${before.key}.json`));
    if (!(current?.key === before.key && current.tree === before.tree)) {
      const pinned = recordedTimingSelection(
        repo,
        base,
        full,
        versions,
        selection,
        before.tree,
        (receipt) => verify || !receipt.bestEffort?.runtimeDeferred?.length,
      );
      if (pinned) {
        log(`Timing estimates changed since tree ${before.tree} passed; checking its receipt with the timing it ran under`);
        ({ selection, before } = pinned);
      }
    }
  }
  if (selection.testPlan) verifyTestPlanSelection(selection.testPlan, before);
  const gateStarted = Date.now();
  const budgetStarted = clock();
  const budgetLabel = before.budgetMs === null ? 'none' : `${before.budgetMs}ms`;
  const receiptPath = join(before.cache, `${before.key}.json`);
  const compatibility = resolve(repo, git(repo, ['rev-parse', '--git-path', 'hotsheet-root-gate']));
  // Serial prerequisite resumption reads the ordinary root-gate marker. Smoke and host-only
  // receipts have their own scope and leave this marker untouched.
  const marker = before.smoke || before.hostOnly ? null : join(compatibility, before.tree);
  const writeMarker = () => {
    if (!marker) return;
    mkdirSync(compatibility, { recursive: true });
    writeFileSync(marker, `${before.tree}\n`);
  };
  const clearMarker = () => {
    if (marker) rmSync(marker, { force: true });
  };
  if (inspect) {
    log(JSON.stringify({ ...before, cargoOutputs: cargoOutputs?.inspect(before.checks) ?? [] }, null, 2));
    return 0;
  }
  if (before.dirty) {
    clearMarker();
    throw new Error(
      'Local gate evidence requires a clean checkout; preserve local edits and verify the committed tree in a clean worktree.',
    );
  }
  if (job) {
    return launchGateJob(repo, before.checks, jobArgs, { env });
  }
  const progress = jobPlanKey ? gateJobProgress(before.checks, jobPlanKey, jobWrite) : null;
  if (before.hostOnly) {
    const { platform, arch, omittedTargets, omittedChecks } = before.hostOnly;
    log(
      `Host-only verification (HS2-B5GH05) on ${platform}/${arch}; omitted matrix targets: ${omittedTargets.join(', ') || 'none'}`,
    );
    for (const { cwd, command, target } of omittedChecks)
      log(`Omitted cross-target check for ${target}: ${cwd}: ${command}`);
  }
  try {
    cargoOutputs?.assertOwned(before.checks, { initialize: !verify });
  } catch (error) {
    clearMarker();
    throw error;
  }
  if (selection.testPlan && !verify) rememberTestPlan(before.cache, selection.testPlan);
  const existing = read(receiptPath);
  const selectedChecks = before.checks.map(observationStageKey);
  const omittedStages = selection.testPlan ? before.stages.filter((stage) => !stage.selected) : before.deferred;
  const deferredChecks = omittedStages.map(observationStageKey);
  const attempt = {
    id: `local:${randomUUID()}`,
    source: 'local',
    cohort: `local-${before.hostOnly ? 'host-only-' : ''}${before.mode}-${before.tier ?? 'T1'}`,
    startedAt: gateStarted,
    selected: selectedChecks,
    deferred: deferredChecks,
    checks: [],
    cases: [],
  };
  const remember = () => {
    try {
      recordAttempt(timingPath(repo), attempt);
    } catch (error) {
      console.warn(`Gate observation history unavailable: ${error.message}`);
    }
  };
  // HS2-ZGS7JP: a best-effort receipt that deferred stages at run time is reused only to verify;
  // a new run on the same inputs spends a fresh budget on what it deferred, reusing passed stages.
  const runtimeDeferredBefore = existing?.bestEffort?.runtimeDeferred ?? [];
  if (existing?.key === before.key && existing.tree === before.tree && (verify || !runtimeDeferredBefore.length)) {
    for (const stage of before.checks) progress?.report(stage, 'succeeded');
    attempt.endedAt = Date.now();
    attempt.checks = selectedChecks.map((id) => ({ id, outcome: 'reused' }));
    remember();
    writeMarker();
    log(`Local gate already passed for tree ${before.tree}; reused exact receipt for budget ${budgetLabel}`);
    logPlatformCfg(before, log);
    return 0;
  }
  clearMarker();
  if (verify) throw new Error('No valid exact-input local gate receipt; run scripts/check.sh before pushing.');
  remember();
  // HS2-9RG6X7: name the runner behind any nextest LEAK marker, and warn below the capture-pipe fix.
  const nextest =
    nextestProbe && before.checks.some((stage) => /(^|\s)cargo nextest run\s/.test(stage.command))
      ? nextestVersionCheck(nextestProbe(repo, env))
      : null;
  if (nextest?.version) log(`cargo-nextest ${nextest.version}`);
  if (nextest?.warning) log(`Warning: ${nextest.warning}`);
  const results = [];
  const observations = [];
  const flaky = [];
  const runtimeDeferred = [];
  for (const stage of before.checks) {
    cargoOutputs?.assertOwned([stage]);
    const stagePath = join(before.cache, `stage-${stage.key}.json`);
    const recorded = read(stagePath);
    if (
      recorded?.key !== stage.key &&
      before.bestEffort &&
      // HS2-C8PWWV: lint, format and type checks always run locally; the clock never defers them.
      !staticCheckStage(stage) &&
      clock() - budgetStarted >= before.budgetMs
    ) {
      // HS2-ZGS7JP: the best-effort budget is spent; an unstarted stage is deferred to CI, not failed.
      runtimeDeferred.push(stage);
      progress?.report(stage, 'skipped');
      attempt.checks.push({ id: observationStageKey(stage), outcome: 'skip', category: 'best-effort-deferred' });
      continue;
    }
    if (recorded?.key === stage.key) {
      progress?.report(stage, 'succeeded');
      results.push({ command: stage.command, reused: true });
      flaky.push(...(recorded.flaky ?? []));
      attempt.checks.push({ id: observationStageKey(stage), outcome: 'reused' });
      remember();
      continue;
    }
    const report = stageReport(stage, repo);
    // HS2-5340N1: a failed suite stage on these exact inputs reruns only its failed cases.
    const partialPath = join(before.cache, `stage-${stage.key}.partial.json`);
    const partial = report ? readPartial(partialPath, stage.key, stage.command) : null;
    if (partial)
      log(
        `Rerun only ${partial.failed.length} failed of ${partial.total} case(s) from the previous attempt on these exact inputs: ${stage.cwd}: ${stage.command}`,
      );
    else log(`Run ${stage.cwd}: ${stage.command} (${stage.budgetReason}; ${stage.reasons.join('; ')})`);
    const running = partial ? { ...stage, command: partial.narrowed } : stage;
    if (report && report.kind !== 'nextest') {
      mkdirSync(dirname(report.path), { recursive: true });
      rmSync(report.path, { force: true });
    }
    if (report?.transcriptPath) {
      mkdirSync(dirname(report.transcriptPath), { recursive: true });
      rmSync(report.transcriptPath, { force: true });
    }
    const started = Date.now();
    progress?.report(stage, 'active');
    const check = { id: observationStageKey(stage), outcome: 'interrupted', startedAt: started };
    attempt.checks.push(check);
    remember();
    const result = execute([running], {
      repo,
      runner: runner ? (current) => runner(current, report) : (current) => instrumentedRunner(current, repo, report),
    });
    cargoOutputs?.assertOwned([stage]);
    result.results[0].command = stage.command;
    if (partial) result.results[0].narrowed = partial.narrowed;
    results.push(...result.results);
    const finished = Date.now();
    const outcome = result.results[0];
    check.endedAt = finished;
    check.ms = finished - started;
    check.outcome = outcome.signal ? 'interrupted' : result.status === 0 ? 'pass' : 'fail';
    check.category = outcome.signal ? `signal:${outcome.signal}` : result.status === 0 ? null : `exit:${result.status}`;
    let body = null;
    let transcript = null;
    if (report) {
      try {
        // Playwright and Vitest reports were removed before the run, so any report is fresh;
        // nextest's fixed JUnit path is judged by time, allowing for coarse file timestamps.
        if (report.kind !== 'nextest' || statSync(report.path).mtimeMs >= started - 1000)
          body = readFileSync(report.path, 'utf8');
      } catch {
        /* A missing runner report leaves case observations unknown. */
      }
      if (report.transcriptPath) {
        try {
          if (partial || result.status !== 0) transcript = readFileSync(report.transcriptPath, 'utf8');
        } catch {
          /* Without the runner's counts, nextest's report cannot establish complete coverage. */
        } finally {
          rmSync(report.transcriptPath, { force: true });
        }
      }
      try {
        if (body !== null) {
          attempt.cases.push(...reportCaseObservations(report.kind, body, report.root));
          attempt.checks.push(...reportFileObservations(report.kind, body, report.root));
        }
      } catch {
        /* An unparseable report leaves case observations unknown. */
      }
    }
    remember();
    let stageFlaky = [];
    if (partial) {
      const judged = judgeNarrowedRun(partial, {
        ...outcome,
        status: result.status,
        body,
        root: report.root,
        transcript,
      });
      if (judged.result === 'passed') {
        rmSync(partialPath, { force: true });
        stageFlaky = judged.flaky;
        log(
          `All ${partial.failed.length} previously failed case(s) passed on the targeted rerun. They are flaky; file a ticket for each per the flake policy:\n${stageFlaky.map((name) => `  ${name}`).join('\n')}`,
        );
      } else if (judged.result === 'retry') {
        writePartial(partialPath, judged.partial);
        log(
          `${judged.partial.failed.length} case(s) still fail; the next attempt on these inputs reruns only them:\n${judged.partial.failed.map((entry) => `  ${entry.name}`).join('\n')}`,
        );
      } else {
        rmSync(partialPath, { force: true });
        log(`Cannot trust the targeted rerun (${judged.reason}); the next attempt reruns the whole stage.`);
      }
      if (judged.result !== 'passed' && result.status === 0) result.status = 1;
    } else if (report) {
      const next = partialFromRun({
        key: stage.key,
        command: stage.command,
        kind: report.kind,
        status: result.status,
        signal: outcome.signal,
        body,
        root: report.root,
        transcript,
      });
      if (next) {
        writePartial(partialPath, next);
        log(
          `${next.failed.length} of ${next.total} case(s) failed; the next attempt on these inputs reruns only them:\n${next.failed.map((entry) => `  ${entry.name}`).join('\n')}`,
        );
      } else rmSync(partialPath, { force: true });
    }
    progress?.report(stage, outcome.signal ? 'cancelled' : result.status === 0 ? 'succeeded' : 'failed');
    if (result.status !== 0) {
      if (outcome.launchDiagnostic) log(outcome.launchDiagnostic);
      log(`Local gate failed after ${Date.now() - gateStarted}ms; budget ${budgetLabel}. No receipt recorded.`);
      const notice = sandboxFailureNotice(env);
      if (notice) log(notice.trim());
      return result.status;
    }
    const current = prepare(repo, base, full, before.tools, { ...selection, profile: before.profile });
    if (current.dirty || current.key !== before.key)
      throw new Error('Inputs changed during the gate; evidence discarded.');
    mkdirSync(before.cache, { recursive: true });
    writeFileSync(
      stagePath,
      JSON.stringify(stageFlaky.length ? { key: stage.key, flaky: stageFlaky } : { key: stage.key }),
    );
    flaky.push(...stageFlaky);
    // A narrowed rerun's duration is not a whole-stage timing sample.
    if (!partial) observations.push({ ...result.results[0], files: observedFiles(report, started, running.command) });
  }
  const after = prepare(repo, base, full, before.tools, selection);
  if (after.dirty || after.key !== before.key) throw new Error('Inputs changed during the gate; evidence discarded.');
  cargoOutputs?.assertOwned(before.checks);
  const executedStages = before.checks.filter((stage) => !runtimeDeferred.includes(stage));
  const deferredStages = [...omittedStages, ...runtimeDeferred];
  // HS2-NP5T0A: a passing run reports its actual browser coverage, while --plan
  // keeps the original selection for review.
  const browserCoverage =
    runtimeDeferred.length || selection.testPlan
      ? browserEvidence(repo, executedStages, deferredStages)
      : before.browserCoverage;
  mkdirSync(before.cache, { recursive: true });
  let timingSnapshot = null;
  try {
    timingSnapshot = saveTimingSnapshot(before.cache, selection.timingHistory);
  } catch (error) {
    console.warn(`Gate timing snapshot unavailable: ${error.message}`);
  }
  writeFileSync(
    receiptPath,
    JSON.stringify({
      key: before.key,
      tree: before.tree,
      // HS2-PTDKWV: the timing this run planned with, for a later exact lookup after timings move.
      timingSnapshot,
      base: before.base,
      cargoOutputs: cargoOutputs?.inspect(before.checks) ?? [],
      budgetMs: before.budgetMs,
      tier: before.tier,
      analyzed: selection.analyzed ?? [],
      proposed: selection.proposed ?? [],
      profile: before.profile,
      testPlan: selection.testPlan
        ? {
            id: planIdentity(selection.testPlan),
            ticket: selection.testPlan.ticket,
            selected: selection.testPlan.selected,
            deferred: selection.testPlan.deferred,
            behavior: selection.testPlan.behavior,
            risks: selection.testPlan.risks,
            reviewed_by: selection.testPlan.reviewed_by,
            estimate: planEstimate(selection.testPlan),
            strategy: selection.testPlan.strategy,
            strategy_source: selection.testPlan.strategy_source,
            override: selection.testPlan.override ?? null,
          }
        : null,
      selected: before.checks.map((stage) => stage.command),
      deferred: deferredStages.map((stage) => stage.command),
      ...(before.bestEffort
        ? {
            bestEffort: {
              strategy: before.profile?.developmentStrategy?.preset ?? null,
              budgetMs: before.budgetMs,
              actualMs: clock() - budgetStarted,
              ran: executedStages.map((stage) => `${stage.cwd}::${stage.command}`),
              plannedDeferred: omittedStages.map((stage) => `${stage.cwd}::${stage.command}`),
              runtimeDeferred: runtimeDeferred.map((stage) => `${stage.cwd}::${stage.command}`),
              // HS2-FXY4M2: the original browser budget plan for this run.
              browser: before.browserBudget,
            },
          }
        : {}),
      browserCoverage,
      ...(before.hostOnly ? { hostOnly: before.hostOnly } : {}),
      platformCfg: before.platformCfg,
      linuxWatcher: before.linuxWatcher,
      ...(nextest ? { nextest } : {}),
      results,
      flaky,
    }),
  );
  // Preserve the coordination/completion contract before recording an observation.
  writeMarker();
  attempt.endedAt = Date.now();
  remember();
  try {
    recordCompletedGate(timingPath(repo), observations);
  } catch (error) {
    console.warn(`Gate passed, but timing history was unavailable: ${error.message}`);
  }
  log(
    `Local ${before.mode} gate passed for tree ${before.tree}; actual ${Date.now() - gateStarted}ms, budget ${budgetLabel}${before.floorOverBudget ? ' (mandatory floor exceeded budget)' : ''}`,
  );
  if (before.bestEffort) {
    // HS2-ZGS7JP: list what this run left to the covering main CI run.
    log(
      `Best-effort gate (HS2-ZGS7JP): ${executedStages.length} check(s) ran within ${budgetLabel}; deferred to CI: ${
        deferredStages.length ? `\n${deferredStages.map((stage) => `  ${stage.cwd}: ${stage.command}`).join('\n')}` : 'none'
      }`,
    );
    const browser = before.browserBudget;
    if (browser) log(browserBudgetLine(browser));
  }
  // HS2-HW6VED: the engine facts a handoff quotes; the full CI matrix is in the receipt and --plan.
  if (browserCoverage) {
    log(`Browser engines run locally: ${browserCoverage.local.summary}`);
    if (browserCoverage.deferred.stages.length)
      log(`Browser engines deferred to CI: ${browserCoverage.deferred.summary}`);
  }
  logPlatformCfg(before, log);
  if (flaky.length)
    log(`Passed with ${flaky.length} flaky case(s) recorded in the receipt; each needs a flake ticket.`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  // HS2-KKDZF4: under a git hook, GIT_DIR and GIT_INDEX_FILE name the calling worktree. Remove
  // them before any stage starts so no test fixture's git can commit into, or re-initialize, it.
  removeGitRepositoryEnv(process.env);
  try {
    const args = process.argv.slice(2);
    const allowed = new Set([
      '--plan',
      '--full',
      '--host-only',
      '--verify-receipt',
      '--base',
      '--timings',
      '--import-ci-timings',
      '--budget',
      '--tier',
      '--t2-stage',
      '--propose-stage',
      '--ticket',
      '--smoke',
      '--test-plan',
      '--job',
      '--job-plan-key',
    ]);
    for (let i = 0; i < args.length; i += 1) {
      if (!allowed.has(args[i])) throw new Error(`Unknown argument: ${args[i]}`);
      if (
        [
          '--base',
          '--import-ci-timings',
          '--budget',
          '--tier',
          '--t2-stage',
          '--propose-stage',
          '--ticket',
          '--test-plan',
          '--job-plan-key',
        ].includes(args[i]) &&
        !args[++i]
      )
        throw new Error(`${args[i - 1]} requires a value`);
    }
    if (args.includes('--timings') || args.includes('--import-ci-timings')) {
      if (args.includes('--import-ci-timings')) importCiTimings(root, args[args.indexOf('--import-ci-timings') + 1]);
      console.log(JSON.stringify({ ...inspectTimings(root), observations: inspectObservations(root) }, null, 2));
    } else {
      process.exitCode = runGate({
        job: args.includes('--job'),
        jobArgs: args,
        jobPlanKey: args.includes('--job-plan-key') ? args[args.indexOf('--job-plan-key') + 1] : undefined,
        inspect: args.includes('--plan'),
        full: args.includes('--full'),
        hostOnly: args.includes('--host-only'),
        verify: args.includes('--verify-receipt'),
        base: args.includes('--base') ? args[args.indexOf('--base') + 1] : undefined,
        budgetMs: args.includes('--budget') ? parseBudget(args[args.indexOf('--budget') + 1]) : undefined,
        tier: args.includes('--tier') ? args[args.indexOf('--tier') + 1] : undefined,
        analyzed: args.flatMap((arg, index) => (arg === '--t2-stage' ? [args[index + 1]] : [])),
        proposed: args.flatMap((arg, index) => (arg === '--propose-stage' ? [args[index + 1]] : [])),
        ticket: args.includes('--ticket') ? args[args.indexOf('--ticket') + 1] : undefined,
        testPlan: args.includes('--test-plan') ? args[args.indexOf('--test-plan') + 1] : undefined,
        smoke: args.includes('--smoke'),
      });
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
