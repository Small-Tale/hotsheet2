import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import {
  browserBudgetLine,
  browserStages,
  importCiTimings,
  inspectTimings,
  instrumentedCommand,
  macosSaverStages,
  NEXTEST_LEAK_FIX_VERSION,
  nextestVersionCheck,
  parseNextestVersion,
  parseToolVersion,
  performanceStages,
  prepare,
  runGate,
  smokeStages,
  watcherStages,
  WATCHER_CONTRACT_COMMAND,
  linuxWatcherCoverage,
  LINUX_WATCHER_COMMAND,
} from './local-gate.mjs';
import {
  catalogSpecimenCount,
  catalogWalkingTitles,
  dataComponentNames,
  demoEntryIds,
  exerciseIndex,
  exerciseIndexForRepo,
  exportedComponents,
  forwardedDataComponentProps,
  jsxPropLiterals,
  LIFECYCLE_BINDINGS,
  markedTitles,
  ownHooks,
  renderedDataAttributes,
  renderedElementClasses,
  routeHooks,
  specimenInventoryTitles,
  withSpecimenInventory,
} from './gate-browser-exercise.mjs';
import { bestEffortProfile, profileFromTags } from './gate-ticket-profile.mjs';
import { BROWSER_RANK } from './gate-browser-budget.mjs';
import { staticCheckStage } from './gate-budget.mjs';
import { cargoGateOutputs } from './gate-cargo-output.mjs';
import { playwrightWholeFileKey, recordCompletedGate } from './gate-timings.mjs';
import {
  changedLines,
  parentModuleFiles,
  platformCfgChanges,
  platformCfgEvidence,
  platformCfgRanges,
} from './platform-cfg.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { gateJobKey } from './job-gate-progress.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const fullScript = readFileSync(new URL('./check-full.sh', import.meta.url), 'utf8');
test('HS2-YD292M real gate transitions report planned checks and receipt reuse', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile(10);
  const options = { ...f.options, profile };
  const prepared = prepare(f.repo, undefined, false, f.options.versions, { profile, cargoOutputs: null });
  const rows = [];
  const job = { jobPlanKey: gateJobKey(prepared.checks), jobWrite: (line) => rows.push(JSON.parse(line.slice('HOTSHEET_JOB_V1 '.length))) };
  assert.equal(runGate({ ...options, ...job, runner: () => ({ status: 0 }) }), 0);
  assert.equal(rows.filter((r) => r.status === 'pending').length, prepared.checks.length);
  assert.equal(rows.filter((r) => r.status === 'succeeded').length, prepared.checks.length);
  rows.length = 0;
  assert.equal(runGate({ ...options, ...job, runner: () => assert.fail('exact receipt should reuse') }), 0);
  assert.equal(rows.filter((r) => r.status === 'succeeded').length, prepared.checks.length);
  assert.throws(() => runGate({ ...options, ...job, jobPlanKey: 'changed', runner: () => assert.fail('changed plan executed') }), /plan changed/);
});
test('HS2-RS0FFT tool versions exclude changing login-shell session messages', ROOT_TEST_OPTIONS, () => {
  assert.equal(parseToolVersion('rustc --version', 'Restored session: synthetic time\nrustc 1.97.0\n'), 'rustc 1.97.0');
  assert.equal(parseToolVersion('node --version', 'Restored session: another time\nv22.23.2\n'), 'v22.23.2');
  assert.throws(() => parseToolVersion('cargo --version', 'no version'), /unavailable/);
});
test('HS2-9RG6X7 nextest version check warns below the capture-pipe fix and on missing or unreadable output', ROOT_TEST_OPTIONS, () => {
  assert.equal(NEXTEST_LEAK_FIX_VERSION, '0.9.145');
  const run = (stdout) => nextestVersionCheck({ status: 0, stdout });
  assert.equal(
    parseNextestVersion('Restored session: synthetic\ncargo-nextest 0.9.151 (abc123 2026-11-01)\nrelease: 0.9.151\n'),
    '0.9.151',
  );
  // Older: patch, minor and major orderings compare numerically, not as text.
  for (const older of ['0.9.114', '0.9.99', '0.8.200']) {
    const check = run(`cargo-nextest ${older}\n`);
    assert.equal(check.version, older);
    assert.ok(check.warning.startsWith(`cargo-nextest ${older} is below 0.9.145;`), check.warning);
  }
  // Equal and newer are known good.
  for (const good of ['0.9.145', '0.9.151', '0.10.0', '1.0.0'])
    assert.deepEqual(run(`cargo-nextest ${good} (synthetic)\n`), { version: good, warning: null });
  // Missing binary: spawn error, or cargo's "no such command" exit.
  for (const probe of [
    { error: Object.assign(new Error('spawn cargo ENOENT'), { code: 'ENOENT' }), status: null, stdout: '' },
    { status: 101, stdout: '', stderr: 'error: no such command: `nextest`' },
    null,
  ]) {
    const check = nextestVersionCheck(probe);
    assert.equal(check.version, null);
    assert.match(check.warning, /version unavailable/);
  }
  // Unparsable output.
  for (const stdout of ['', 'cargo-nextest unknown\n', 'nextest 0.9.151\n']) {
    const check = run(stdout);
    assert.equal(check.version, null);
    assert.match(check.warning, /version unreadable/);
  }
});

test('HS2-9RG6X7 a nextest stage logs the runner version, warns when old, and records it in the receipt', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const probes = [];
  const nextestProbe = () => {
    probes.push(1);
    return { status: 0, stdout: 'cargo-nextest 0.9.114\n' };
  };
  // A web-only change selects no nextest stage, so nothing is probed or recorded.
  assert.equal(runGate({ ...f.options, nextestProbe, runner: () => ({ status: 0 }) }), 0);
  assert.equal(probes.length, 0);

  f.put('crates/synthetic/src/lib.rs', 'pub fn value() -> u8 { 1 }\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'Rust change');
  const lines = [];
  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, log: (line) => lines.push(line), nextestProbe, runner }), 0);
  assert.ok(ran.some((command) => command.startsWith('cargo nextest run ')));
  assert.equal(probes.length, 1);
  assert.ok(lines.includes('cargo-nextest 0.9.114'));
  assert.ok(lines.some((line) => line.startsWith('Warning: cargo-nextest 0.9.114 is below 0.9.145;')));
  const cache = join(f.git('rev-parse', '--path-format=absolute', '--git-common-dir'), 'hotsheet-local-gate');
  const tree = f.git('rev-parse', 'HEAD^{tree}');
  const receipts = readdirSync(cache)
    .filter((name) => /^[0-9a-f]{64}\.json$/.test(name))
    .map((name) => JSON.parse(readFileSync(join(cache, name), 'utf8')))
    .filter((receipt) => receipt.tree === tree);
  assert.equal(receipts.length, 1);
  assert.deepEqual(receipts[0].nextest, nextestVersionCheck({ status: 0, stdout: 'cargo-nextest 0.9.114\n' }));

  // The runner version is evidence, not a receipt input: a newer runner reuses the exact receipt.
  const reused = [];
  assert.equal(
    runGate({
      ...f.options,
      log: (line) => reused.push(line),
      nextestProbe: () => ({ status: 0, stdout: 'cargo-nextest 0.9.151\n' }),
      runner: () => assert.fail('exact receipt should reuse'),
    }),
    0,
  );
  assert.ok(reused.some((line) => /reused exact receipt/.test(line)));
});

function fixture(t) {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-rs0fft-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync('git', args, { cwd: repo, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' }).trim();
  const put = (path, body) => {
    mkdirSync(dirname(join(repo, path)), { recursive: true });
    writeFileSync(join(repo, path), body);
  };
  git('init', '--quiet', '-b', 'main');
  git('config', 'user.name', 'Synthetic');
  git('config', 'user.email', 'synthetic@invalid.example');
  put('scripts/check-full.sh', fullScript);
  put('scripts/gate-budget.json', JSON.stringify({ defaultBudgetMs: 300000 }));
  put('clients/web/src/example.ts', 'export const value = 1;\n');
  git('add', '.');
  git('commit', '--quiet', '-m', 'base');
  git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  put('clients/web/src/example.ts', 'export const value = 2;\n');
  git('commit', '--quiet', '-am', 'client change');
  // These synthetic gates have no Cargo manifest. Ownership cases supply their own metadata.
  return {
    repo,
    git,
    put,
    options: { repo, cargoOutputs: null, versions: [['synthetic-toolchain', '1']], log: () => {} },
  };
}

test('HS2-YHG5HC the pinned Rust and Clippy versions are checked before stages run', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('rust-toolchain.toml', '[toolchain]\nchannel = "1.97.0"\n');
  f.git('add', 'rust-toolchain.toml');
  f.git('commit', '--quiet', '-m', 'pin the synthetic Rust toolchain');
  const profile = ciFirstProfile(10);
  const pinned = [
    ['rustc --version', 'rustc 1.97.0 (abcdef123 2026-07-07)'],
    ['cargo --version', 'cargo 1.97.0 (abcdef456 2026-06-30)'],
    ['cargo clippy --version', 'clippy 0.1.97 (abcdef123 2026-07-07)'],
  ];
  assert.deepEqual(prepare(f.repo, undefined, false, pinned, { profile, cargoOutputs: null }).tools, pinned);

  for (const [index, version] of [
    [0, 'rustc 1.99.1'],
    [1, 'cargo 1.99.1'],
    [2, 'clippy 0.1.99'],
  ]) {
    const versions = pinned.map((tool, current) => (current === index ? [tool[0], version] : tool));
    assert.throws(
      () => runGate({ ...f.options, profile, versions, runner: () => assert.fail('an off-pin stage ran') }),
      (error) =>
        /pins Rust 1\.97\.0/.test(error.message) &&
        error.message.includes(version) &&
        /login shell/.test(error.message),
    );
  }
});

test('HS2-DKES52 store selection stays in the gate process and out of its stage shell (HS2-VRWEYP)', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  // Zsh startup may write a completion cache. Keep that state outside the exact Git tree.
  const zshStartupDir = mkdtempSync(join(tmpdir(), 'hs2-dkes52-zsh-'));
  t.after(() => rmSync(zshStartupDir, { recursive: true, force: true }));
  writeFileSync(
    join(zshStartupDir, '.zshrc'),
    'export HOTSHEET_STAGE_SAW_AMBIENT_STORE="$HOTSHEET_STORE"\n' +
      'export HOTSHEET_STORE=shell-store\n' +
      ': > "$ZDOTDIR/synthetic-startup-state"\n',
  );
  f.put(
    'scripts/assert-isolated-stage.mjs',
    `
    import assert from 'node:assert/strict';
    assert.equal(process.env.HOTSHEET_STAGE_SAW_AMBIENT_STORE, '', 'the shell startup inherited the planner store');
    assert.equal(process.env.HOTSHEET_STORE, undefined, 'the stage inherited a store from shell startup');
  `,
  );
  f.put(
    'scripts/gate-smoke.json',
    JSON.stringify({
      stages: [{ cwd: '.', command: 'node scripts/assert-isolated-stage.mjs', reason: 'exercise stage isolation' }],
    }),
  );
  f.git('add', '--', 'scripts/assert-isolated-stage.mjs', 'scripts/gate-smoke.json');
  f.git('commit', '--quiet', '-m', 'synthetic stage isolation');
  const source = `
    import assert from 'node:assert/strict';
    import { runGate } from ${JSON.stringify(new URL('./local-gate.mjs', import.meta.url).href)};
    assert.equal(process.env.HOTSHEET_STORE, 'planning-store');
    const status = runGate({ repo: process.argv[1], smoke: true, cargoOutputs: null, versions: [['fixture', '1']] });
    assert.equal(status, 0);
    assert.equal(process.env.HOTSHEET_STORE, 'planning-store');
  `;
  const result = spawnSync(process.execPath, ['--input-type=module', '-e', source, f.repo], {
    cwd: f.repo,
    env: { ...withoutGitRepositoryEnv(process.env), ZDOTDIR: zshStartupDir, HOTSHEET_STORE: 'planning-store' },
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
  assert.ok(existsSync(join(zshStartupDir, 'synthetic-startup-state')));
  assert.equal(f.git('status', '--porcelain'), '');
});

test('HS2-QQYP1J gate stages never inherit explicit browser fixture binaries', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const zshStartupDir = mkdtempSync(join(tmpdir(), 'hs2-qqyp1j-zsh-'));
  t.after(() => rmSync(zshStartupDir, { recursive: true, force: true }));
  // Another worktree's synthetic build, exported both by the caller and by shell startup.
  const foreign = '/Users/synthetic/other-worktree/target/debug';
  writeFileSync(
    join(zshStartupDir, '.zshrc'),
    'export HOTSHEET_STAGE_SAW_CLI="$HOTSHEET_TEST_CLI_BIN" HOTSHEET_STAGE_SAW_SERVER="$HOTSHEET_TEST_SERVER_BIN"\n' +
      `export HOTSHEET_TEST_CLI_BIN=${foreign}/hotsheet-cli HOTSHEET_TEST_SERVER_BIN=${foreign}/hotsheet-server\n`,
  );
  f.put(
    'scripts/assert-fixture-binaries.mjs',
    `
    import assert from 'node:assert/strict';
    assert.equal(process.env.HOTSHEET_STAGE_SAW_CLI, '', 'shell startup inherited the caller CLI override');
    assert.equal(process.env.HOTSHEET_STAGE_SAW_SERVER, '', 'shell startup inherited the caller server override');
    assert.equal(process.env.HOTSHEET_TEST_CLI_BIN, undefined, 'the stage kept a CLI fixture override');
    assert.equal(process.env.HOTSHEET_TEST_SERVER_BIN, undefined, 'the stage kept a server fixture override');
  `,
  );
  f.put(
    'scripts/gate-smoke.json',
    JSON.stringify({
      stages: [{ cwd: '.', command: 'node scripts/assert-fixture-binaries.mjs', reason: 'exercise fixture isolation' }],
    }),
  );
  f.git('add', '--', 'scripts/assert-fixture-binaries.mjs', 'scripts/gate-smoke.json');
  f.git('commit', '--quiet', '-m', 'synthetic fixture override isolation');
  const source = `
    import assert from 'node:assert/strict';
    import { runGate } from ${JSON.stringify(new URL('./local-gate.mjs', import.meta.url).href)};
    const lines = [];
    const status = runGate({ repo: process.argv[1], smoke: true, cargoOutputs: null, versions: [['fixture', '1']],
      log: (line) => lines.push(line) });
    assert.equal(status, 0);
    assert.ok(lines.some((line) => line.includes('HS2-QQYP1J: ignoring HOTSHEET_TEST_CLI_BIN, HOTSHEET_TEST_SERVER_BIN')),
      lines.join('\\n'));
    // The caller's own environment keeps the override for standalone browser runs.
    assert.equal(process.env.HOTSHEET_TEST_SERVER_BIN, ${JSON.stringify(`${foreign}/hotsheet-server`)});
  `;
  const result = spawnSync(process.execPath, ['--input-type=module', '-e', source, f.repo], {
    cwd: f.repo,
    env: {
      ...withoutGitRepositoryEnv(process.env),
      ZDOTDIR: zshStartupDir,
      HOTSHEET_TEST_CLI_BIN: `${foreign}/hotsheet-cli`,
      HOTSHEET_TEST_SERVER_BIN: `${foreign}/hotsheet-server`,
    },
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
  assert.equal(f.git('status', '--porcelain'), '');
});

// HS2-YHNT45, HS2-CTMGXP: a synthetic stage that leaves a TERM-resistant child in its group and a
// child in a session of its own, records their pids and writes a late marker if it outlives the gate.
const OWNED_STAGE_SOURCE = `
import { spawn } from 'node:child_process';
import { renameSync, writeFileSync } from 'node:fs';
const marks = process.env.HS2_CTMGXP_MARKS;
if (process.env.HS2_CTMGXP_QUICK) process.exit(0);
const hold = "process.on('SIGTERM', () => {}); setTimeout(() => {}, 30000);";
const env = { PATH: process.env.PATH };
const stubborn = spawn(process.execPath, ['-e', hold], { env, stdio: 'ignore' });
const session = spawn(process.execPath, ['-e', hold], { env, stdio: 'ignore', detached: true });
process.on('SIGTERM', () => {});
setTimeout(() => {
  const pids = { stage: process.pid, stubborn: stubborn.pid, session: session.pid };
  // HS2-Q197BF: the test parses pids.json as soon as it exists, so publish it complete by rename.
  writeFileSync(marks + '/pids.json.tmp', JSON.stringify(pids));
  renameSync(marks + '/pids.json.tmp', marks + '/pids.json');
}, 100);
setTimeout(() => writeFileSync(marks + '/late-write', 'the stage outlived its gate'), 20000);
setTimeout(() => process.exit(0), 21000);
`;

test('HS2-Q197BF the owned stage publishes pids.json only by rename', () => {
  // The SIGKILL/SIGTERM cases parse pids.json once it exists; a direct write exposes a truncated file.
  assert.doesNotMatch(OWNED_STAGE_SOURCE, /writeFileSync\(marks \+ '\/pids\.json'/);
  assert.match(OWNED_STAGE_SOURCE, /renameSync\(marks \+ '\/pids\.json\.tmp', marks \+ '\/pids\.json'\)/);
});

function processRows() {
  const listed = spawnSync('ps', ['-A', '-o', 'pid=', '-o', 'ppid=', '-o', 'pgid='], { encoding: 'utf8' });
  return new Map(
    listed.stdout
      .trim()
      .split('\n')
      .map((line) => line.trim().split(/\s+/).map(Number))
      .map(([pid, ppid, pgid]) => [pid, { ppid, pgid }]),
  );
}

function isAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === 'EPERM';
  }
}

async function waitFor(predicate, timeoutMs, what) {
  const deadline = Date.now() + timeoutMs;
  while (!predicate()) {
    if (Date.now() > deadline) assert.fail(`timed out waiting for ${what()}`);
    await new Promise((done) => setTimeout(done, 25));
  }
}

/** Stage and gate receipts both carry an input `key`; timing records do not. */
function gateReceiptFiles(repo) {
  const cache = join(repo, '.git/hotsheet-local-gate');
  if (!existsSync(cache)) return [];
  return readdirSync(cache, { recursive: true })
    .map(String)
    .filter((name) => name.endsWith('.json'))
    .filter((name) => {
      try {
        return 'key' in JSON.parse(readFileSync(join(cache, name), 'utf8'));
      } catch {
        return false;
      }
    });
}

function ownedStageGate(t, { quick = false } = {}) {
  const f = fixture(t);
  const marks = mkdtempSync(join(tmpdir(), 'hs2-ctmgxp-marks-'));
  const zshStartupDir = mkdtempSync(join(tmpdir(), 'hs2-ctmgxp-zsh-'));
  t.after(() => rmSync(marks, { recursive: true, force: true }));
  t.after(() => rmSync(zshStartupDir, { recursive: true, force: true }));
  writeFileSync(join(zshStartupDir, '.zshrc'), '');
  f.put('scripts/owned-stage.mjs', OWNED_STAGE_SOURCE);
  f.put(
    'scripts/gate-smoke.json',
    JSON.stringify({ stages: [{ cwd: '.', command: 'node scripts/owned-stage.mjs', reason: 'own the stage cohort' }] }),
  );
  f.git('add', '--', 'scripts/owned-stage.mjs', 'scripts/gate-smoke.json');
  f.git('commit', '--quiet', '-m', 'synthetic owned stage');
  const source = `
    import { runGate } from ${JSON.stringify(new URL('./local-gate.mjs', import.meta.url).href)};
    process.exitCode = runGate({ repo: process.argv[1], smoke: true, cargoOutputs: null, versions: [['fixture', '1']],
      log: () => {} });
  `;
  const gate = spawn(process.execPath, ['--input-type=module', '-e', source, f.repo], {
    cwd: f.repo,
    env: {
      ...withoutGitRepositoryEnv(process.env),
      ZDOTDIR: zshStartupDir,
      HS2_CTMGXP_MARKS: marks,
      ...(quick ? { HS2_CTMGXP_QUICK: '1' } : {}),
    },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  gate.stderr.on('data', (chunk) => (stderr += chunk));
  const exited = new Promise((done) => gate.once('exit', (code, signal) => done({ code, signal })));
  return { f, marks, gate, exited, stderr: () => stderr };
}

for (const signal of ['SIGKILL', 'SIGTERM']) {
  test(
    `HS2-CTMGXP gate-only ${signal} stops the whole stage cohort and keeps no receipt (HS2-YHNT45)`,
    { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
    async (t) => {
      const { f, marks, gate, exited, stderr } = ownedStageGate(t);
      const owned = [];
      t.after(() => {
        for (const pid of owned) if (isAlive(pid)) process.kill(pid, 'SIGKILL');
      });
      // An unrelated process outside the gate's tree must survive.
      const sentinel = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], {
        env: withoutGitRepositoryEnv(process.env),
        stdio: 'ignore',
        detached: true,
      });
      t.after(() => isAlive(sentinel.pid) && process.kill(sentinel.pid, 'SIGKILL'));
      const pidsPath = join(marks, 'pids.json');
      await waitFor(() => existsSync(pidsPath), 60_000, () => `the stage to start\n${stderr()}`);
      const pids = JSON.parse(readFileSync(pidsPath, 'utf8'));
      owned.push(pids.stage, pids.stubborn, pids.session);

      // Verify the exact chain gate -> owner -> zsh -> stage before signalling only the gate.
      const rows = processRows();
      const chain = [];
      for (let pid = rows.get(pids.stage)?.ppid; pid !== gate.pid; pid = rows.get(pid)?.ppid) {
        assert.ok(pid > 1 && rows.has(pid), 'the stage descends from the gate');
        chain.push(pid);
      }
      // Zsh may exec the final stage command in place of its shell, so the owner can be the only link.
      const owner = chain.at(-1);
      const ownerCommand = spawnSync('ps', ['-o', 'command=', '-p', String(owner)], { encoding: 'utf8' }).stdout;
      assert.match(ownerCommand, /stage-lifetime\.mjs -- zsh -ic/, 'the gate runs its stage through the owner');
      owned.push(...chain);
      assert.equal(rows.get(pids.stubborn).ppid, pids.stage);
      assert.equal(rows.get(pids.session).pgid, pids.session, 'the session child leads its own group');

      gate.kill(signal);
      assert.deepEqual(await exited, { code: null, signal });
      await waitFor(
        () => owned.every((pid) => !isAlive(pid)),
        15_000,
        () => `every owned stage process to stop: ${owned.filter(isAlive)}`,
      );
      assert.ok(isAlive(sentinel.pid), 'the unrelated sentinel survived');
      assert.equal(existsSync(join(marks, 'late-write')), false, 'a stage process wrote after its gate ended');
      assert.deepEqual(gateReceiptFiles(f.repo), [], 'an interrupted gate kept a stage or gate receipt');
    },
  );
}

test(
  'HS2-CTMGXP an owned stage completes normally with its stage and gate receipts',
  { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
  async (t) => {
    const { f, exited, stderr } = ownedStageGate(t, { quick: true });
    assert.deepEqual(await exited, { code: 0, signal: null }, stderr());
    assert.ok(gateReceiptFiles(f.repo).length >= 2, 'stage and gate receipts');
  },
);

function cargoOutputFixture(t) {
  const first = fixture(t);
  first.put('scripts/gate-smoke.json', JSON.stringify({
    stages: [{ cwd: '.', command: 'cargo nextest run -p sample', reason: 'exercise owned smoke output' }],
  }));
  first.git('add', 'scripts/gate-smoke.json');
  first.git('commit', '--quiet', '-m', 'synthetic smoke stage');
  const outputs = mkdtempSync(join(tmpdir(), 'hs2-xtemxf-'));
  t.after(() => rmSync(outputs, { recursive: true, force: true }));
  const second = join(outputs, 'other');
  first.git('worktree', 'add', '--quiet', '--detach', second, 'HEAD');
  const policy = (checkout, target, build = target) =>
    cargoGateOutputs(checkout, {
      metadata: () => ({ workspace_root: checkout, target_directory: target, build_directory: build }),
    });
  const marker = (path) => join(path, '.hotsheet-gate-cargo-owner.json');
  return { first, outputs, second, policy, marker };
}

test('HS2-XTEMXF refuses sequential foreign Cargo output before accepting any cached gate result', ROOT_TEST_OPTIONS, (t) => {
  const { first, outputs, second, policy, marker } = cargoOutputFixture(t);
  const shared = join(outputs, 'shared');
  const intermediate = join(outputs, 'intermediate');
  const owner = { ...first.options, full: true, cargoOutputs: policy(first.repo, shared, intermediate) };
  const foreign = { ...owner, repo: second, cargoOutputs: policy(second, shared, intermediate) };
  const options = ({ full, cargoOutputs }) => ({ full, cargoOutputs });
  const firstPlan = prepare(first.repo, undefined, true, owner.versions, options(owner));
  const foreignPlan = prepare(second, undefined, true, owner.versions, options(foreign));
  const stage = (plan, command) => plan.checks.find((entry) => entry.command === command);
  assert.equal(stage(firstPlan, 'cargo fmt --all --check').key, stage(foreignPlan, 'cargo fmt --all --check').key);
  assert.notEqual(
    stage(firstPlan, 'cargo nextest run --all-features --status-level leak').key,
    stage(foreignPlan, 'cargo nextest run --all-features --status-level leak').key,
  );
  assert.equal(runGate({ ...owner, inspect: true }), 0);
  assert.equal(existsSync(shared), false, 'the plan does not initialize ownership');
  assert.equal(existsSync(intermediate), false);
  assert.equal(runGate({ ...owner, runner: () => ({ status: 0 }) }), 0);
  assert.ok(existsSync(marker(shared)));
  assert.ok(existsSync(marker(intermediate)));
  assert.equal(runGate({ ...owner, verify: true }), 0, 'same-worktree exact reuse stays available');

  const receipt = join(foreignPlan.cache, `${foreignPlan.key}.json`);
  assert.throws(() => runGate({ ...foreign, runner: () => assert.fail('foreign stage ran') }), /foreign or invalid owner/);
  assert.throws(
    () => runGate({ ...foreign, full: false, smoke: true, runner: () => assert.fail('foreign smoke stage ran') }),
    /foreign or invalid owner/,
  );
  assert.equal(existsSync(receipt), false);
  const foreignStage = stage(foreignPlan, 'cargo nextest run --all-features --status-level leak');
  const stagePath = join(foreignPlan.cache, `stage-${foreignStage.key}.json`);
  const partialPath = join(foreignPlan.cache, `stage-${foreignStage.key}.partial.json`);
  // Cached stages and partial retries cannot bypass current output ownership.
  mkdirSync(foreignPlan.cache, { recursive: true });
  const fakeStage = JSON.stringify({ key: foreignStage.key });
  writeFileSync(stagePath, fakeStage);
  writeFileSync(partialPath, fakeStage);
  assert.throws(() => runGate({ ...foreign, runner: () => assert.fail('cached stage ran') }), /foreign or invalid owner/);
  assert.equal(readFileSync(stagePath, 'utf8'), fakeStage);
  assert.equal(readFileSync(partialPath, 'utf8'), fakeStage);
  assert.equal(existsSync(receipt), false);
  // The full receipt shortcut has the same ownership boundary.
  writeFileSync(receipt, JSON.stringify({ key: foreignPlan.key, tree: foreignPlan.tree }));
  assert.throws(() => runGate({ ...foreign, verify: true }), /foreign or invalid owner/);

  const separate = join(outputs, 'separate');
  const mixed = { ...foreign, cargoOutputs: policy(second, separate, intermediate) };
  assert.throws(() => runGate({ ...mixed, runner: () => assert.fail('foreign intermediate was used') }), /foreign or invalid owner/);
  assert.equal(existsSync(separate), false, 'preflight checks both output paths before claiming either');
  assert.equal(
    runGate({ ...foreign, cargoOutputs: policy(second, separate), runner: () => ({ status: 0 }) }),
    0,
    'a fresh intentional custom target is supported',
  );
});

test('HS2-XTEMXF keeps ordinary worktree output and refuses populated custom or foreign worktree aliases', ROOT_TEST_OPTIONS, (t) => {
  const { first, outputs, second, policy, marker } = cargoOutputFixture(t);
  const stage = { command: 'cargo nextest run --all-features' };
  const claim = (owner) => owner.assertOwned([{ cargoOutput: owner.forStage(stage) }], { initialize: true });
  const local = join(first.repo, 'target');
  mkdirSync(join(local, 'debug'), { recursive: true });
  writeFileSync(join(local, 'debug', 'legacy'), 'legacy local output');
  claim(policy(first.repo, local));
  assert.ok(existsSync(marker(local)));

  const external = join(outputs, 'old-custom');
  mkdirSync(external);
  writeFileSync(join(external, 'legacy'), 'unattributed output');
  assert.throws(() => claim(policy(first.repo, external)), /populated without an owner/);
  assert.equal(existsSync(marker(external)), false);
  const foreign = join(second, 'target');
  assert.throws(() => claim(policy(first.repo, foreign)), /foreign worktree/);
  if (process.platform !== 'win32') {
    const alias = join(outputs, 'foreign-alias');
    mkdirSync(foreign);
    symlinkSync(foreign, alias, 'dir');
    assert.throws(() => claim(policy(first.repo, alias)), /foreign worktree/);
  }
});

test('HS2-XTEMXF two concurrent worktree claims for one empty custom target have one owner', ROOT_TEST_OPTIONS, async (t) => {
  const { first, outputs, second, policy } = cargoOutputFixture(t);
  const shared = join(outputs, 'concurrent');
  const source = `
    import { readFileSync } from 'node:fs';
    import { cargoGateOutputs } from ${JSON.stringify(new URL('./gate-cargo-output.mjs', import.meta.url).href)};
    const [checkout, target] = process.argv.slice(1);
    const paths = cargoGateOutputs(checkout, {
      metadata: () => ({ workspace_root: checkout, target_directory: target, build_directory: target }),
    });
    const cargoOutput = paths.forStage({ command: 'cargo nextest run --all-features' });
    readFileSync(0);
    try {
      paths.assertOwned([{ cargoOutput }], { initialize: true });
    } catch (error) {
      console.error(error.message);
      process.exitCode = 1;
    }
  `;
  const workers = [first.repo, second].map((checkout) =>
    spawn(process.execPath, ['--input-type=module', '-e', source, checkout, shared], {
      env: withoutGitRepositoryEnv(process.env),
      stdio: ['pipe', 'ignore', 'pipe'],
    }),
  );
  const finished = workers.map((worker) => new Promise((resolve, reject) => {
    let output = '';
    worker.stderr.on('data', (chunk) => (output += chunk));
    worker.once('error', reject);
    worker.once('close', (status) => resolve({ status, output }));
  }));
  for (const worker of workers) worker.stdin.end('start');
  const results = await Promise.all(finished);
  assert.deepEqual(results.map(({ status }) => status).sort(), [0, 1]);
  assert.match(results.find(({ status }) => status === 1).output, /foreign or invalid owner|populated without an owner/);
  const winner = results[0].status === 0 ? first.repo : second;
  const paths = policy(winner, shared);
  assert.doesNotThrow(() => paths.assertOwned([{ cargoOutput: paths.forStage({ command: 'cargo nextest run --all-features' }) }]));
});

test('HS2-RS0FFT client selection omits unrelated Rust and keeps policy and real-server smoke', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const p = prepare(f.repo, undefined, false, f.options.versions);
  assert.equal(p.mode, 'selected');
  assert.equal(p.edgePreview.mode, 'broad');
  assert.equal(p.edgePreview.requiredGate, 'unchanged: the preview never replaces a selected stage (HS2-DAA8AB)');
  assert.ok(!p.checks.some((stage) => stage.command === 'cargo lint'));
  assert.ok(p.checks.some((stage) => stage.command.includes('contracts.spec.ts')));
  assert.ok(p.checks.some((stage) => stage.command.includes('check-test-coverage')));
  assert.ok(p.stages.filter((stage) => !stage.selected).every((stage) => stage.reasons.length));
});

test('HS2-RRNZYN server auth change forces the shipped-flow browser contract', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('crates/hotsheet-server/src/auth.rs', 'pub fn synthetic_auth() {}\n');
  f.git('add', 'crates/hotsheet-server/src/auth.rs');
  f.git('commit', '--quiet', '-m', 'synthetic auth change');
  const p = prepare(f.repo, undefined, false, f.options.versions);
  assert.ok(p.checks.some((stage) => stage.command.includes('cargo nextest run')));
  const browser = p.checks.find((stage) => stage.command.includes('tests/contracts.spec.ts'));
  assert.ok(browser);
  assert.equal(browser.floor, true);
  assert.ok(p.checks.some((stage) => stage.command === 'npm run test:fixtures'));
});

test('HS2-PDNJA0 router and OpenAPI edits run the real-server browser contract locally', ROOT_TEST_OPTIONS, (t) => {
  for (const changed of ['crates/hotsheet-server/src/lib.rs', 'docs/contracts/v1/openapi.yaml']) {
    const f = fixture(t);
    f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    f.put(changed, 'synthetic route contract change\n');
    f.git('add', changed);
    f.git('commit', '--quiet', '-m', 'synthetic contract change');
    const p = prepare(f.repo, undefined, false, f.options.versions);
    assert.equal(p.mode, 'selected', changed);
    const contract = p.checks.find((stage) => stage.command === "npx playwright test 'tests/contracts.spec.ts'");
    assert.ok(contract, `${changed}: ${p.checks.map((stage) => stage.command).join(', ')}`);
    assert.equal(contract.floor, true, changed);
    assert.ok(
      p.checks.some((stage) => stage.command === 'npm run test:fixtures'),
      changed,
    );
    assert.ok(!p.deferred.some((stage) => stage.command.includes('tests/contracts.spec.ts')), changed);
    assert.ok(!p.checks.some((stage) => stage.command.includes('tests/shell-composition.spec.ts')), changed);
  }
});

test('HS2-K1WG2E watcher source edits run the HTTP watcher contract first, retries off', ROOT_TEST_OPTIONS, (t) => {
  assert.deepEqual(watcherStages(['crates/hotsheet-server/src/routes/tickets.rs', 'clients/web/src/app.ts']), []);
  for (const changed of [
    'crates/hotsheet-server/src/watcher.rs',
    'crates/hotsheet-server/src/store_watch_scope.rs',
    'crates/hotsheet-server/src/target_store_watch.rs',
  ]) {
    const [stage] = watcherStages([changed]);
    assert.equal(stage.command, WATCHER_CONTRACT_COMMAND, changed);
    assert.equal(stage.force, true, changed);
    assert.match(stage.command, /--retries 0/);
    const f = fixture(t);
    f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    f.put(changed, 'synthetic watcher change\n');
    f.git('add', changed);
    f.git('commit', '--quiet', '-m', 'synthetic watcher change');
    const p = prepare(f.repo, undefined, false, f.options.versions);
    const index = p.checks.findIndex((check) => check.command === WATCHER_CONTRACT_COMMAND);
    assert.ok(index >= 0, `${changed}: ${p.checks.map((check) => check.command).join(', ')}`);
    assert.equal(p.checks[index].floor, true, changed);
    const fullRust = p.checks.findIndex((check) => check.command.startsWith('cargo nextest run --all-features'));
    // Under CI First an unstarted stage is deferred once the budget is spent: run the contract first.
    assert.ok(fullRust === -1 || index < fullRust, `${changed}: contract must precede the full Rust suite`);
    assert.ok(!p.deferred.some((check) => check.command === WATCHER_CONTRACT_COMMAND), changed);
  }
});

test('HS2-CWP7G0 selects a forced native hosting check for saver and standby inputs only on macOS', ROOT_TEST_OPTIONS, (t) => {
  const nativePath = 'clients/macos-screensaver/Sources/HotSheetSaverView.swift';
  const sharedPaths = [
    'clients/web/src/standby-saver/main.tsx',
    'clients/web/src/components/standby-screen.css',
    'clients/web/src/components/glance-gauge.tsx',
    'clients/web/vite.saver.config.ts',
  ];
  const command = 'bash clients/macos-screensaver/check.sh --build-web';
  for (const changed of [nativePath, ...sharedPaths]) {
    const stages = macosSaverStages([changed], 'darwin');
    assert.equal(stages.length, 1, changed);
    assert.equal(stages[0].command, command, changed);
    assert.equal(stages[0].force, true, changed);
  }
  for (const platform of ['linux', 'win32'])
    assert.deepEqual(macosSaverStages([nativePath, ...sharedPaths], platform), []);
  assert.deepEqual(macosSaverStages(['clients/web/src/theme.ts'], 'darwin'), []);

  const f = fixture(t);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put(nativePath, 'synthetic native change\n');
  f.git('add', nativePath);
  f.git('commit', '--quiet', '-m', 'synthetic native change');
  const plan = prepare(f.repo, undefined, false, f.options.versions, {
    profile: ciFirstProfile(10),
    cargoOutputs: null,
  });
  assert.equal(plan.mode, 'selected');
  const selected = plan.checks.filter((stage) => stage.command === command);
  assert.equal(selected.length, process.platform === 'darwin' ? 1 : 0);
  if (process.platform === 'darwin') assert.equal(selected[0].floor, true);
  assert.ok(!plan.checks.some((stage) => stage.command.startsWith('cargo nextest run')));
});

test('HS2-E13GV2 Linux-only watcher cases run on Linux and are named as deferred elsewhere', ROOT_TEST_OPTIONS, (t) => {
  const changes = ['crates/hotsheet-server/src/watcher.rs'];
  assert.equal(linuxWatcherCoverage(['crates/hotsheet-server/src/routes/tickets.rs'], 'darwin'), null);
  const mac = linuxWatcherCoverage(changes, 'darwin');
  assert.equal(mac.runsHere, false);
  assert.match(mac.summary, /hs2_c3req1_linux_\*/);
  assert.match(mac.summary, /green Linux CI Rust job/);
  assert.ok(!watcherStages(changes, 'darwin').some((stage) => stage.command === LINUX_WATCHER_COMMAND));
  const linux = watcherStages(changes, 'linux').find((stage) => stage.command === LINUX_WATCHER_COMMAND);
  assert.equal(linux?.force, true);
  assert.match(LINUX_WATCHER_COMMAND, /--retries 0/);
  assert.equal(linuxWatcherCoverage(changes, 'linux').runsHere, true);
  // The real plan on this (non-Linux) CI/dev host carries the deferral for the log and receipt.
  if (process.platform !== 'linux') {
    const f = fixture(t);
    f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    f.put(changes[0], 'synthetic watcher change\n');
    f.git('add', changes[0]);
    f.git('commit', '--quiet', '-m', 'synthetic watcher change');
    const p = prepare(f.repo, undefined, false, f.options.versions);
    assert.deepEqual(p.linuxWatcher?.files, changes);
    assert.equal(p.linuxWatcher?.runsHere, false);
  }
});

test('HS2-55MWQ9 a private web candidate cannot replace the required unit stage or receipt inputs', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('clients/web/src/trailing-task-internal.ts', 'export const delay = 250;\n');
  f.put('clients/web/src/trailing-task.ts', "import { createTrailingTaskInternal } from './trailing-task-internal';\n");
  f.put('clients/web/eslint.config.mjs', "'**/trailing-task-internal'\n");
  f.put('clients/web/src/trailing-task.test.ts', 'HS2-K5E2KF preserves the public delay\n');
  f.put('clients/web/tests/providers.spec.ts', 'defers ticket refresh without hiding an open metadata popup\n');
  f.put(
    'clients/web/src/app/runtime.tsx',
    "import { createTrailingTask } from '../trailing-task';\ncreateTrailingTask<TicketView>();\n",
  );
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'synthetic boundary');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('clients/web/src/trailing-task-internal.ts', 'export const delay = 251;\n');
  f.git('commit', '--quiet', '-am', 'private timer edit');
  const p = prepare(f.repo, undefined, false, f.options.versions);
  assert.equal(p.edgePreview.mode, 'candidate');
  assert.ok(p.checks.some((item) => item.command === 'npm run test:unit'));
  assert.ok(!p.checks.some((item) => item.command.startsWith('npx vitest run src/trailing-task.test.ts')));
  assert.equal(runGate({ ...f.options, runner: () => ({ status: 0 }) }), 0);
  assert.equal(runGate({ ...f.options, verify: true }), 0);
});

test('HS2-3ZJBRM scoped lint receipts track web inputs while global format tracks docs', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const keys = () => {
    const checks = prepare(f.repo, undefined, false, f.options.versions).checks;
    return {
      format: checks.find((item) => item.command === 'npm run format:sources:check')?.key,
      lint: checks.find((item) => item.command === 'npm run lint:web')?.key,
    };
  };
  const first = keys();
  assert.ok(first.format && first.lint);
  f.put('docs/example.md', 'Synthetic documentation\n');
  f.git('add', 'docs/example.md');
  f.git('commit', '--quiet', '-m', 'docs change');
  const docs = keys();
  assert.notEqual(docs.format, first.format);
  assert.equal(docs.lint, first.lint);
  f.put('clients/web/src/example.ts', 'export const value = 3;\n');
  f.git('commit', '--quiet', '-am', 'web change');
  assert.notEqual(keys().lint, docs.lint);
});

test('HS2-RS0FFT receipts reuse unchanged inputs and invalidate toolchain and baseline', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  let count = 0;
  const runner = () => {
    count += 1;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, runner }), 0);
  const first = count;
  assert.equal(runGate({ ...f.options, runner, verify: true }), 0);
  assert.equal(count, first);
  assert.throws(() => runGate({ ...f.options, versions: [['synthetic-toolchain', '2']], verify: true }), /No valid/);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  assert.throws(() => runGate({ ...f.options, verify: true }), /No valid/);
});

test('HS2-XW38CB Playwright worker, retry and quarantine overrides are receipt inputs', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const key = () => prepare(f.repo, undefined, false, f.options.versions, { tier: 'T1', budgetMs: 300000 }).key;
  const names = ['HOTSHEET_PLAYWRIGHT_WORKERS', 'HOTSHEET_PLAYWRIGHT_RETRIES', 'HOTSHEET_RUN_QUARANTINED'];
  const saved = Object.fromEntries(names.map((name) => [name, process.env[name]]));
  t.after(() => {
    for (const name of names)
      if (saved[name] === undefined) delete process.env[name];
      else process.env[name] = saved[name];
  });
  for (const name of names) delete process.env[name];
  const baseline = key();
  for (const [name, value] of [
    ['HOTSHEET_PLAYWRIGHT_WORKERS', '1'],
    ['HOTSHEET_PLAYWRIGHT_RETRIES', '2'],
    ['HOTSHEET_RUN_QUARANTINED', '1'],
  ]) {
    process.env[name] = value;
    assert.notEqual(key(), baseline, name);
    delete process.env[name];
    assert.equal(key(), baseline, `${name} reset restores the original identity`);
  }
});

test('HS2-GN06JT budget and analyzed set are exact receipt inputs', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const one = prepare(f.repo, undefined, false, f.options.versions, { tier: 'T1', budgetMs: 300000 });
  const two = prepare(f.repo, undefined, false, f.options.versions, { tier: 'T1', budgetMs: 600000 });
  assert.notEqual(one.key, two.key);
  assert.ok(one.deferred.every((stage) => stage.budgetReason.includes('deferred to CI')));
  assert.equal(runGate({ ...f.options, runner: () => ({ status: 0 }), tier: 'T1', budgetMs: 300000 }), 0);
  assert.throws(() => runGate({ ...f.options, verify: true, tier: 'T1', budgetMs: 600000 }), /No valid/);
  assert.equal(prepare(f.repo, undefined, false, f.options.versions, { budgetMs: 600000 }).budgetMs, 600000);
  assert.throws(() => prepare(f.repo, undefined, false, f.options.versions, { tier: 'T2' }), /explicit analyzed/);
  const build = 'clients/web::npm run build';
  const t2 = prepare(f.repo, undefined, false, f.options.versions, { tier: 'T2', analyzed: [build] });
  assert.equal(t2.budgetMs, null);
  assert.ok(t2.checks.some((stage) => stage.command === 'npm run build'));
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { tier: 'T2', budgetMs: 300000, analyzed: [build] }),
    /no time budget/,
  );
});

test('HS2-ARJNJV an AI proposal is additive, bounded, and bound into the receipt', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const build = 'clients/web::npm run build';
  const baseline = prepare(f.repo, undefined, false, f.options.versions, { tier: 'T1', budgetMs: 1 });
  const proposed = prepare(f.repo, undefined, false, f.options.versions, {
    tier: 'T1',
    budgetMs: 1,
    proposed: [build],
  });
  assert.notEqual(proposed.key, baseline.key);
  assert.ok(proposed.checks.some((stage) => stage.command === 'npm run build'));
  for (const floor of baseline.checks.filter((stage) => stage.group === 'always'))
    assert.ok(proposed.checks.some((stage) => stage.command === floor.command));
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { proposed: ['.::unknown'] }),
    /Unknown or unaffected proposed stage/,
  );
  assert.equal(runGate({ ...f.options, runner: () => ({ status: 0 }), tier: 'T1', budgetMs: 1, proposed: [build] }), 0);
  assert.throws(() => runGate({ ...f.options, verify: true, tier: 'T1', budgetMs: 1 }), /No valid/);
});

test('HS2-PANVH5 emits unitless uncapped and millisecond numeric budgets on failure, success and reuse', ROOT_TEST_OPTIONS, (t) => {
  for (const { selection, label } of [
    { selection: { tier: 'T2', analyzed: ['clients/web::npm run build'] }, label: 'none' },
    { selection: { tier: 'T1', budgetMs: 300000 }, label: '300000ms' },
  ]) {
    const f = fixture(t),
      messages = [],
      options = { ...f.options, ...selection, log: (line) => messages.push(line) };
    let executions = 0;
    assert.equal(
      runGate({
        ...options,
        runner: () => {
          executions += 1;
          return { status: 7 };
        },
      }),
      7,
    );
    assert.equal(executions, 1);
    assert.match(
      messages.find((line) => line.startsWith('Local gate failed after ')),
      new RegExp(`^Local gate failed after \\d+ms; budget ${label}\\. No receipt recorded\\.$`),
    );

    messages.length = 0;
    assert.equal(
      runGate({
        ...options,
        runner: () => {
          executions += 1;
          return { status: 0 };
        },
      }),
      0,
    );
    assert.ok(executions > 1);
    assert.match(
      messages.at(-1),
      new RegExp(
        `^Local selected gate passed for tree [a-f0-9]+; actual \\d+ms, budget ${label}(?: \\(mandatory floor exceeded budget\\))?$`,
      ),
    );

    const completedExecutions = executions;
    messages.length = 0;
    assert.equal(
      runGate({
        ...options,
        verify: true,
        runner: () => {
          executions += 1;
          return { status: 0 };
        },
      }),
      0,
    );
    assert.equal(executions, completedExecutions);
    assert.equal(messages.length, 1);
    assert.match(
      messages[0],
      new RegExp(`^Local gate already passed for tree [a-f0-9]+; reused exact receipt for budget ${label}$`),
    );
  }
});

test('HS2-GN06JT gate and config changes keep the full fallback', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-budget.json', JSON.stringify({ defaultBudgetMs: 600000 }));
  f.git('add', 'scripts/gate-budget.json');
  f.git('commit', '--quiet', '-m', 'budget config change');
  const result = prepare(f.repo, undefined, false, f.options.versions, { tier: 'T1' });
  assert.equal(result.mode, 'full');
  assert.equal(result.budgetMs, 600000);
  assert.equal(result.deferred.length, 0);
  assert.ok(result.stages.filter((stage) => stage.group !== undefined).every((stage) => stage.selected));
});

test('HS2-VQ5ND5 missing ticket uses the default budgeted profile', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const result = prepare(f.repo, undefined, false, f.options.versions);
  assert.equal(result.tier, 'T1');
  assert.equal(result.budgetMs, 300000);
  assert.match(result.profile.reason, /ticket source unavailable/);
  assert.ok(result.deferred.some((stage) => stage.command === 'npm run build'));
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { ticket: 'HS2-SYNTHETIC' }),
    /no linked ticket source/,
  );
});

test('HS2-VQ5ND5 tagged ticket yields a deeper affected plan', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = profileFromTags({
    qualified_id: 'git:synthetic',
    tags: ['tier:T1', 'deep-testing', 'testing:browser', 'testing:platform', 'test-budget:15m'],
  });
  const result = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.equal(result.budgetMs, null);
  assert.equal(result.profile.platform, true);
  assert.ok(result.checks.some((stage) => stage.command === 'npm run build'));
  assert.ok(
    result.checks.some(
      (stage) => stage.command.startsWith('npx playwright test ') && !stage.command.includes('--grep'),
    ),
  );
  assert.ok(result.stages.filter((stage) => stage.selected).some((stage) => stage.budgetReason === 'deep-testing tag'));
  assert.throws(() => prepare(f.repo, undefined, false, f.options.versions, { profile, tier: 'T2' }), /conflicts/);
});

test('HS2-VQ5ND5 profile tags change receipt identity and select performance checks', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const basic = profileFromTags({ qualified_id: 'git:synthetic', tags: ['tier:T1'] });
  const perf = profileFromTags({ qualified_id: 'git:synthetic', tags: ['tier:T1', 'testing:perf'] });
  const before = prepare(f.repo, undefined, false, f.options.versions, { profile: basic });
  const after = prepare(f.repo, undefined, false, f.options.versions, { profile: perf });
  assert.notEqual(before.key, after.key);
  assert.ok(after.checks.some((stage) => stage.command === 'npm run test:performance'));
  assert.ok(after.checks.some((stage) => stage.reasons.includes('testing:perf selects the web performance baseline')));
});

test('HS2-A4HD9X maps testing:perf to direct Rust, migrator and web baselines', ROOT_TEST_OPTIONS, (t) => {
  assert.deepEqual(performanceStages(['docs/07-migration.md']), []);
  assert.equal(performanceStages(['scripts/perf-ticketing.mjs'])[0].command, 'node scripts/perf-ticketing.mjs');
  assert.deepEqual(
    performanceStages(['crates/hotsheet-cli/src/main.rs', 'migrator/src/export.mjs', 'clients/web/src/app.ts']).map(
      (stage) => `${stage.cwd}::${stage.command}`,
    ),
    [
      '.::node scripts/perf-ticketing.mjs',
      'migrator::npm run test:performance',
      'clients/web::npm run test:performance',
    ],
  );
  const f = fixture(t);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('crates/hotsheet-ticketing/src/example.rs', 'pub fn synthetic() {}\n');
  f.git('add', 'crates/hotsheet-ticketing/src/example.rs');
  f.git('commit', '--quiet', '-m', 'rust change');
  const profile = profileFromTags({ qualified_id: 'git:synthetic', tags: ['tier:T1', 'testing:perf'] });
  const rust = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.ok(rust.checks.some((stage) => stage.command === 'node scripts/perf-ticketing.mjs'));
  assert.ok(!rust.deferred.some((stage) => stage.command === 'node scripts/perf-ticketing.mjs'));
  f.put('migrator/src/example.mjs', 'export const synthetic = true;\n');
  f.git('add', 'migrator/src/example.mjs');
  f.git('commit', '--quiet', '-m', 'migrator change');
  const both = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.ok(both.checks.some((stage) => stage.cwd === 'migrator' && stage.command === 'npm run test:performance'));
  assert.notEqual(rust.key, both.key, 'new baseline changes the exact receipt');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('docs/example.md', 'synthetic documentation\n');
  f.git('add', 'docs/example.md');
  f.git('commit', '--quiet', '-m', 'docs change');
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { profile }),
    /testing:perf has no configured baseline/,
  );
});

test('HS2-GN06JT invalid checked-in budget config fails closed', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-budget.json', JSON.stringify({ defaultBudgetMs: 0, typo: true }));
  assert.throws(() => prepare(f.repo, undefined, false, f.options.versions), /Checked-in gate budget config/);
});

test('HS2-TCCKRZ completed stage samples exclude receipt reuse', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const stageDurationMs = 7;
  let now = Date.now();
  let stagesRun = 0;
  t.mock.method(Date, 'now', () => now);
  const runner = () => {
    now += stageDurationMs;
    stagesRun += 1;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, runner }), 0);
  const first = inspectTimings(f.repo);
  assert.ok(stagesRun > 0);
  assert.equal(first.stages.length, stagesRun);
  for (const stage of first.stages) {
    assert.equal(stage.samples, 1, stage.key);
    assert.equal(stage.ms, stageDurationMs, stage.key);
  }
  assert.equal(runGate({ ...f.options, runner: () => assert.fail('exact receipt should reuse') }), 0);
  assert.deepEqual(inspectTimings(f.repo), first);
});

test('HS2-TCCKRZ headless CI import seeds timing estimates without running a gate', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const artifacts = join(f.repo, 'target/ci-artifacts');
  mkdirSync(artifacts, { recursive: true });
  writeFileSync(
    join(artifacts, 'vitest-report.json'),
    JSON.stringify({
      success: true,
      testResults: [{ name: '/ci-root/clients/web/src/example.test.ts', startTime: 0, endTime: 1800 }],
    }),
  );
  importCiTimings(f.repo, artifacts);
  assert.deepEqual(inspectTimings(f.repo).files, [
    { key: 'vitest:src/example.test.ts', ms: 1800, samples: 1, host: 'ci' },
  ]);
  assert.throws(() => importCiTimings(f.repo, join(f.repo, 'missing')), /No CI timing artifacts/);
});

test('HS2-RS0FFT source and lock changes invalidate receipts and lock changes select full', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  runGate({ ...f.options, runner: () => ({ status: 0 }) });
  f.put('clients/web/src/example.ts', 'export const value = 3;\n');
  f.git('commit', '--quiet', '-am', 'another source change');
  assert.throws(() => runGate({ ...f.options, verify: true }), /No valid/);
  f.put('clients/web/package-lock.json', '{}\n');
  f.git('add', 'clients/web/package-lock.json');
  f.git('commit', '--quiet', '-m', 'lock change');
  // HS2-PNBH4X: a committed lockfile needs its matching install, as npm ci leaves it.
  assert.throws(() => prepare(f.repo, undefined, false, f.options.versions), /not installed/);
  f.put('clients/web/node_modules/.package-lock.json', '{"packages":{}}\n');
  assert.equal(prepare(f.repo, undefined, false, f.options.versions).mode, 'full');
});

test('HS2-RS0FFT dirty and mid-run changed inputs never produce successful evidence', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('untracked', 'synthetic\n');
  assert.throws(() => runGate({ ...f.options, runner: () => ({ status: 0 }) }), /clean checkout/);
  f.git('add', 'untracked');
  f.git('commit', '--quiet', '-m', 'new input');
  assert.throws(
    () =>
      runGate({
        ...f.options,
        runner: () => {
          f.put('clients/web/src/example.ts', 'changed during check\n');
          return { status: 0 };
        },
      }),
    /Inputs changed/,
  );
});

test('HS2-RS0FFT failure propagates and cannot be accepted by a receipt check', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  let calls = 0;
  assert.equal(
    runGate({
      ...f.options,
      runner: () => {
        calls += 1;
        return { status: 7 };
      },
    }),
    7,
  );
  assert.equal(calls, 1);
  assert.deepEqual(inspectTimings(f.repo), { stages: [], files: [] });
  assert.throws(() => runGate({ ...f.options, verify: true }), /No valid/);
});

test('HS2-RS0FFT a new unrelated Rust-only input reuses unchanged web evidence', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  runGate({ ...f.options, runner: () => ({ status: 0 }) });
  f.put('plugins/shared/synthetic.md', 'synthetic guidance\n');
  f.git('add', 'plugins/shared/synthetic.md');
  f.git('commit', '--quiet', '-m', 'Rust embedded input');
  const ran = [];
  assert.equal(
    runGate({
      ...f.options,
      runner: (stage) => {
        ran.push(stage.command);
        return { status: 0 };
      },
    }),
    0,
  );
  assert.ok(ran.includes('cargo lint'));
  assert.ok(!ran.includes('npm run test:unit'));
});

test('HS2-RS0FFT bounded browser selection includes affected terminal and timeline parents', ROOT_TEST_OPTIONS, () => {
  const terminal = browserStages(['clients/web/src/terminal-viewport.ts'], false);
  assert.ok(terminal.some((stage) => stage.command.includes('terminal-feedback.spec.ts')));
  const timeline = browserStages(['clients/web/src/ticket-timeline-data.ts'], false);
  assert.ok(timeline.some((stage) => stage.command.includes('ticket-timeline-usage.spec.ts')));
  assert.deepEqual(browserStages(['plugins/shared/visual-qa.md'], false), []);
  const provider = browserStages(['clients/web/tests/providers.spec.ts'], false, ['records a launch']);
  assert.ok(provider.some((stage) => stage.command.includes('--grep')));
  assert.ok(!provider[0].command.includes('providers.spec.ts'));
  const shared = browserStages(['clients/web/src/state.ts'], false);
  assert.ok(shared.some((stage) => stage.command.includes('providers.spec.ts')));
});

test('HS2-QGP012 schedules both sidebar cases before wide suites for locked Kerf changes', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const lock = 'clients/web/package-lock.json';
  const installed = 'clients/web/node_modules/.package-lock.json';
  const ui = 'node_modules/@kerfjs/ui';
  const runtime = 'node_modules/kerfjs';
  const tooling = 'node_modules/eslint-plugin-kerfjs';
  const generator = 'node_modules/create-kerf-component';
  const sidebarCommands = [
    "npx playwright test 'tests/providers.spec.ts' --grep 'aligns project sidebar highlights, content, and icon hit targets to shared rails$' --retries 0",
    "npx playwright test 'tests/ux-demo.spec.ts' --grep 'composes and operates the complete ProjectSidebar demo$' --retries 0",
  ];
  const original = {
    [ui]: { version: '5.0.0-beta.122' },
    [runtime]: { version: '5.0.0-beta.122' },
    [tooling]: { version: '5.0.0-beta.122' },
    'node_modules/other': { version: '1.0.0' },
  };
  const putLock = (packages) => {
    const text = JSON.stringify({ lockfileVersion: 3, packages });
    f.put(lock, text);
    f.put(installed, text);
  };
  putLock(original);
  f.put('.gitignore', 'node_modules/\n');
  f.git('add', '--', lock, '.gitignore');
  f.git('commit', '--quiet', '-m', 'locked dependency baseline');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const profile = ciFirstProfile();
  const plan = () => prepare(f.repo, undefined, false, f.options.versions, { profile });
  const names = (checks) => checks.filter((stage) => stage.reasons[0].startsWith('HS2-QGP012:'));
  assert.deepEqual(names(plan().checks), [], 'unchanged lockfile');
  putLock({ ...original, 'node_modules/other': { version: '2.0.0' } });
  const unrelated = plan();
  assert.equal(unrelated.mode, 'full');
  assert.deepEqual(names(unrelated.checks), [], 'unrelated package still uses the normal full fallback');

  const variants = {
    'ListHeader alignment release': { ...original, [ui]: { version: '5.0.0-beta.123' } },
    'same-version artifact replacement': {
      ...original,
      [runtime]: { ...original[runtime], integrity: 'sha512-fixture' },
    },
    'tooling removed': Object.fromEntries(Object.entries(original).filter(([name]) => name !== tooling)),
    'generator added': { ...original, [generator]: { version: '5.0.0-beta.123' } },
  };
  for (const [label, packages] of Object.entries(variants)) {
    putLock(packages);
    const result = plan();
    const commands = result.checks.map((stage) => stage.command);
    const fixture = commands.indexOf('npm run test:fixtures');
    assert.equal(result.mode, 'full', label);
    assert.ok(fixture >= 0, label);
    assert.equal(commands.filter((command) => command === 'npm run test:fixtures').length, 1, label);
    assert.deepEqual(commands.slice(fixture + 1, fixture + 3), sidebarCommands, label);
    assert.ok(commands.indexOf('npm run test:unit') > fixture + 2, label);
    assert.ok(
      names(result.checks).every((stage) => stage.force && stage.floor),
      label,
    );
    assert.deepEqual(names(result.deferred), [], label);
  }
});

test('HS2-79GJYG runs shared demo-state smoke before broad browser selection', ROOT_TEST_OPTIONS, () => {
  const changes = ['clients/web/src/ux-demo/app-shell-demo.tsx', 'clients/web/src/ux-demo/components/demo-state.ts'];
  for (const full of [false, true]) {
    const stages = browserStages(changes, full, [], {}, { files: ['tests/ux-demo.spec.ts'], reasons: [] });
    const smoke = stages.findIndex((stage) => stage.reasons.some((reason) => reason.startsWith('HS2-79GJYG:')));
    const broad = stages.findIndex(
      (stage) =>
        stage.command ===
        "npx playwright test 'tests/contracts.spec.ts' 'tests/shell-composition.spec.ts' 'tests/ux-demo.spec.ts'",
    );
    assert.ok(smoke > 0 && broad > smoke, `focused demo check must precede broad browser run (full=${full})`);
    for (const title of [
      'labels converted demo specimens through Kerf CatalogExample',
      'represents the application states extracted from main\\.tsx',
      'operates the project tab bar across pointer, keyboard, and responsive states',
      'reorders demo project tabs through Kerf wireTabBars',
    ])
      assert.ok(stages[smoke].command.includes(title), title);
  }
  assert.ok(
    !browserStages(['clients/web/src/ux-demo/ticket-reader-demo.tsx'], false).some((stage) =>
      stage.reasons.some((reason) => reason.startsWith('HS2-79GJYG:')),
    ),
  );
});

test('HS2-WWZS75 app startup changes select the degraded WebKit boot spec', ROOT_TEST_OPTIONS, () => {
  for (const path of ['clients/web/src/app/runtime.tsx', 'clients/web/src/main.tsx', 'clients/web/src/browser-id.ts']) {
    const stages = browserStages([path], false);
    assert.ok(
      stages.some((stage) => stage.command.includes('tests/terminal-safari.spec.ts')),
      path,
    );
    assert.ok(
      stages.some((stage) => stage.reasons.some((reason) => reason.startsWith('HS2-WWZS75:'))),
      path,
    );
  }
  assert.ok(
    !browserStages(['clients/web/src/ticket-timeline-data.ts'], false).some((stage) =>
      stage.command.includes('tests/terminal-safari.spec.ts'),
    ),
  );
});

test('HS2-4CX8DH keeps terminal rail and atomic startup regressions ahead of budgeted suites', ROOT_TEST_OPTIONS, (t) => {
  const rail = "npx playwright test 'tests/ux-demo.spec.ts' --grep 'HS2-174S6X' --retries 0";
  const startup =
    "npx playwright test 'tests/providers.spec.ts' --grep 'keeps remembered-project startup atomic and does not report its intentional work' --retries 0";
  for (const [path, command] of [
    ['components/terminal-drawer.tsx', rail],
    ['components/terminal-drawer.css', rail],
    ['features/terminal-drawer.ts', rail],
    ['terminal-search.ts', rail],
    ['components/terminal-bulk-input-dialog.tsx', startup],
    ['components/project-close-dialog.tsx', startup],
    ['features/hot-sheet-app.tsx', startup],
    ['app/runtime.tsx', startup],
  ]) {
    const focused = browserStages([`clients/web/src/${path}`], false).filter((stage) => stage.force);
    assert.deepEqual(
      focused.map((stage) => stage.command),
      [command],
      path,
    );
  }
  const f = fixture(t);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('clients/web/src/components/terminal-drawer.tsx', 'export const drawer = 1;\n');
  f.put('clients/web/src/components/terminal-bulk-input-dialog.tsx', 'export const dialog = 1;\n');
  f.git('add', 'clients/web/src/components');
  f.git('commit', '--quiet', '-m', 'terminal UI change');
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile: ciFirstProfile() });
  const commands = plan.checks.map((stage) => stage.command);
  const index = commands.indexOf('npm run test:fixtures');
  assert.ok(index >= 0);
  assert.deepEqual(commands.slice(index, index + 3), ['npm run test:fixtures', rail, startup]);
  assert.ok(commands.indexOf('npm run test:unit') > index + 2);
  for (const stage of plan.checks.slice(index + 1, index + 3)) assert.equal(stage.floor, true);
  assert.ok(!plan.deferred.some((stage) => [rail, startup].includes(stage.command)));
  assert.ok(!browserStages(['clients/web/src/terminal-bulk-input.ts'], false).some((stage) => stage.earlyBrowser));
});

test('HS2-P9A21R selects phone navigation and resize after workspace chrome changes', ROOT_TEST_OPTIONS, () => {
  const stages = browserStages(['clients/web/src/components/workspace-controls.tsx'], false);
  assert.ok(
    stages.some((stage) => stage.command.includes('projects Kerf workspace segments through mode transitions')),
  );
  assert.ok(
    stages.some(
      (stage) =>
        stage.command.includes('tests/mobile-layout.spec.ts') &&
        stage.command.includes('resizing from mobile back to desktop'),
    ),
  );
});

test('HS2-P9A21R selects bounded search-title remeasurement for every workspace chrome owner', ROOT_TEST_OPTIONS, () => {
  for (const path of [
    'clients/web/src/components/workspace-controls.tsx',
    'clients/web/src/components/app-shell.css',
    'clients/web/src/workspace-toolbar-visibility.ts',
    'clients/web/src/features/hot-sheet-shell.tsx',
  ]) {
    const stages = browserStages([path], false);
    const search = stages.filter((stage) => stage.command.includes('tests/search-scope.spec.ts'));
    assert.equal(search.length, 1, path);
    assert.ok(
      search[0].command.includes("--grep 'keeps the workspace title whole when a search changes it to a longer title'"),
    );
    assert.ok(search[0].reasons.some((reason) => reason.startsWith('HS2-P9A21R:')));
  }
  assert.ok(
    !browserStages(['clients/web/src/ticket-timeline-data.ts'], false).some((stage) =>
      stage.command.includes('tests/search-scope.spec.ts'),
    ),
  );
});

test('HS2-4S22C4 selects workspace search width and focus cases for app-shell and workspace toolbar changes', ROOT_TEST_OPTIONS, () => {
  for (const path of [
    'clients/web/src/components/app-shell.tsx',
    'clients/web/src/components/app-shell.css',
    'clients/web/src/components/workspace-controls.tsx',
    'clients/web/src/components/workspace-header.tsx',
    'clients/web/src/components/workspace-header.css',
    'clients/web/src/components/workspace-composition-surfaces.tsx',
    'clients/web/src/workspace-toolbar-visibility.ts',
    'clients/web/src/features/hot-sheet-shell.tsx',
  ]) {
    const stages = browserStages([path], false);
    const warm = stages.filter((stage) => stage.command.includes('tests/project-tab-warm-cache.spec.ts'));
    assert.equal(warm.length, 1, path);
    assert.ok(warm[0].command.includes("--grep 'HS2-RDFY4A|HS2-C5Y899'"), path);
    assert.ok(
      warm[0].reasons.some((reason) => reason.startsWith('HS2-4S22C4:')),
      path,
    );
    assert.ok(
      stages.some(
        (stage) =>
          stage.command.startsWith('npx playwright test tests/providers.spec.ts --grep') &&
          stage.command.includes('keeps workspace search focused after Select All deletion'),
      ),
      path,
    );
  }
  assert.ok(
    !browserStages(['clients/web/src/ticket-timeline-data.ts'], false).some((stage) =>
      stage.command.includes('tests/project-tab-warm-cache.spec.ts'),
    ),
  );
});

test('HS2-RS0FFT identifies a changed parent in a browser file larger than the default subprocess buffer', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const path = 'clients/web/tests/providers.spec.ts';
  const content =
    '// synthetic padding\n'.repeat(60000) + "test('large fixture parent', async () => {\n  const value = 1;\n});\n";
  f.put(path, content);
  f.git('add', path);
  f.git('commit', '--quiet', '-m', 'large synthetic fixture');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put(path, content.replace('const value = 1', 'const value = 2'));
  f.git('commit', '--quiet', '-am', 'changed test body');
  const result = prepare(f.repo, undefined, false, f.options.versions);
  assert.ok(
    result.checks.some((stage) => stage.command.includes('--grep') && stage.command.includes('large fixture parent')),
  );
});

test('HS2-P9A21R selects every generated theme case through a stable title prefix', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const path = 'clients/web/tests/providers.spec.ts';
  const content =
    'for (const theme of ["light", "dark"]) {\n' +
    '  test(`workspace mode transitions in ${theme}`, async () => {\n    const count = 4;\n  });\n}\n';
  f.put(path, content);
  f.git('add', path);
  f.git('commit', '--quiet', '-m', 'synthetic theme cases');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put(path, content.replace('count = 4', 'count = 5'));
  f.git('commit', '--quiet', '-am', 'changed generated cases');
  const result = prepare(f.repo, undefined, false, f.options.versions);
  const provider = result.checks.filter((stage) => stage.command.includes('providers.spec.ts'));
  assert.equal(provider.length, 1);
  assert.ok(provider[0].command.includes('--grep'));
  assert.ok(provider[0].command.includes('workspace mode transitions in '));
});

test('HS2-P9A21R keeps shared edits after an indented test on full-file coverage', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const path = 'clients/web/tests/providers.spec.ts';
  const content =
    'for (const theme of ["light", "dark"]) {\n' +
    '  test(`workspace mode transitions in ${theme}`, async () => {\n    const count = 4;\n  });\n' +
    '  const shared = 1;\n}\n';
  f.put(path, content);
  f.git('add', path);
  f.git('commit', '--quiet', '-m', 'synthetic shared fixture');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put(path, content.replace('shared = 1', 'shared = 2'));
  f.git('commit', '--quiet', '-am', 'changed shared fixture');
  const result = prepare(f.repo, undefined, false, f.options.versions);
  const provider = result.checks.filter((stage) => stage.command.includes('providers.spec.ts'));
  assert.equal(provider.length, 1);
  assert.equal(provider[0].command.includes('--grep'), false);
});

test('HS2-3R7DK6 scopes renamed tests and nested body edits while guarding shared edits and removals', ROOT_TEST_OPTIONS, async (t) => {
  const original = [
    "test('old provider case', async () => {",
    "  await page.route('**/path', async (route) => {",
    '    await route.continue();',
    '  });',
    '  await page.reload();',
    '});',
    '',
    'const fixture = { count: 1 };',
    '',
    "test('unrelated provider case', async () => {});",
    '',
  ].join('\n');
  const renamed = original
    .replace('old provider case', 'renamed provider case')
    .replace('page.reload()', 'page.close()');
  const cases = [
    ['rename and nested body', renamed, 'renamed provider case'],
    ['body after nested callback', original.replace('page.reload()', 'page.close()'), 'old provider case'],
    ['body deletion', original.replace('  await page.reload();\n', ''), 'old provider case'],
    ['shared edit beside a renamed test', renamed.replace('count: 1', 'count: 2'), null],
    ['deleted test', original.slice(original.indexOf('const fixture')), null],
    [
      'deleted test with an unrelated replacement',
      "test('another case', () => {});\n" + original.slice(original.indexOf('const fixture')),
      null,
    ],
  ];
  for (const [label, content, expected] of cases) {
    await t.test(label, (caseTest) => {
      const f = fixture(caseTest);
      const path = 'clients/web/tests/providers.spec.ts';
      f.put(path, original);
      f.git('add', path);
      f.git('commit', '--quiet', '-m', 'original provider cases');
      f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
      f.put(path, content);
      f.git('commit', '--quiet', '-am', 'changed provider cases');
      const result = prepare(f.repo, undefined, false, f.options.versions);
      const provider = result.checks.filter((stage) => stage.command.includes('providers.spec.ts'));
      assert.equal(provider.length, 1);
      if (expected) {
        assert.match(provider[0].command, /--grep/);
        assert.deepEqual(
          provider[0].browser.alternatives.map(({ pattern }) => pattern),
          [expected],
        );
      } else {
        assert.doesNotMatch(provider[0].command, /--grep/);
      }
    });
  }
});

test('HS2-3R7DK6 keeps a changed provider case even when the exercise index requests the whole file', ROOT_TEST_OPTIONS, () => {
  const files = ['clients/web/tests/providers.spec.ts'];
  const result = browserStages(files, false, ['changed case'], {}, { providerWhole: true }, true);
  assert.ok(result.some((stage) => stage.browser?.files?.some(
    (file) => file.file === 'tests/providers.spec.ts' && file.rank === BROWSER_RANK.exercised,
  )));
  const scoped = result.filter((stage) => stage.browser?.file === 'tests/providers.spec.ts');
  assert.deepEqual(scoped.map((stage) => stage.browser.alternatives), [
    [{ pattern: 'changed case', rank: BROWSER_RANK.changed }],
  ]);
  assert.ok(!browserStages(files, false, ['changed case'], {}, { providerWhole: true }).some(
    (stage) => stage.browser?.file === 'tests/providers.spec.ts',
  ));
});

test('HS2-5PTT2Y a sandboxed failure names the sandbox; a pass or an unsandboxed failure does not', ROOT_TEST_OPTIONS, (t) => {
  const run = (env, status) => {
    const f = fixture(t);
    const lines = [];
    const code = runGate({ ...f.options, runner: () => ({ status }), env, log: (line) => lines.push(line) });
    return { code, text: lines.join('\n') };
  };
  const sandboxed = run({ SANDBOX_RUNTIME: '1' }, 1);
  assert.equal(sandboxed.code, 1, 'the notice never turns a failure into a pass');
  assert.match(sandboxed.text, /No receipt recorded/);
  assert.match(sandboxed.text, /HS2-5PTT2Y.*Rerun outside the sandbox/);
  assert.doesNotMatch(run({}, 1).text, /HS2-5PTT2Y/);
  assert.doesNotMatch(run({ SANDBOX_RUNTIME: '' }, 1).text, /HS2-5PTT2Y/);
  const passed = run({ SANDBOX_RUNTIME: '1' }, 0);
  assert.equal(passed.code, 0);
  assert.doesNotMatch(passed.text, /HS2-5PTT2Y/);
});

test('HS2-6PH6EV a stage launch failure explains the failure and leaves no passing evidence', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const before = prepare(f.repo, undefined, false, f.options.versions);
  const executable = join(f.repo, 'synthetic-missing-stage-shell');
  const lines = [];
  const progressLines = [];
  let runs = 0;
  const code = runGate({
    ...f.options,
    jobPlanKey: gateJobKey(before.checks),
    jobWrite: (line) => progressLines.push(line),
    log: (line) => lines.push(line),
    runner: () => {
      runs += 1;
      return spawnSync(executable, ['synthetic-private-arg'], {
        env: { SYNTHETIC_PROOF: 'synthetic-private-env' },
      });
    },
  });
  assert.equal(code, 1);
  assert.equal(runs, 1);
  const progress = progressLines.map((line) => JSON.parse(line.slice('HOTSHEET_JOB_V1 '.length)));
  const transitions = progress.filter((row) => row.status !== 'pending').map((row) => row.status);
  assert.deepEqual(transitions, ['active', 'failed']);
  assert.equal(progress.at(-1).failed, 1);
  const text = lines.join('\n');
  assert.match(text, /Could not launch synthetic-missing-stage-shell \(ENOENT\)\.\nLocal gate failed/);
  assert.match(text, /No receipt recorded/);
  assert.ok(!existsSync(join(before.cache, `${before.key}.json`)));
  assert.ok(!existsSync(join(f.repo, '.git', 'hotsheet-root-gate', before.tree)));

  const ledger = readFileSync(join(f.repo, '.git', 'hotsheet-gate-timings.json'), 'utf8');
  assert.match(ledger, /"outcome":"fail".*"category":"exit:1"/);
  const jobStream = progressLines.join('\n');
  for (const privateValue of [f.repo, 'synthetic-private-arg', 'synthetic-private-env', 'spawnargs']) {
    assert.ok(!text.includes(privateValue));
    assert.ok(!ledger.includes(privateValue));
    assert.ok(!jobStream.includes(privateValue));
  }
});

test('HS2-BNAYKG a bare check reuses only the exact passing T2 receipt for the tree', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const build = 'clients/web::npm run build';
  let runs = 0;
  const runner = () => {
    runs += 1;
    return { status: 0 };
  };
  assert.throws(() => runGate({ ...f.options, runner, tier: 'T2' }), /--t2-stage/, 'no receipt yet: still refused');
  assert.equal(runs, 0);
  assert.equal(runGate({ ...f.options, runner, tier: 'T2', analyzed: [build] }), 0);
  const ran = runs;
  const lines = [];
  assert.equal(runGate({ ...f.options, runner, tier: 'T2', log: (line) => lines.push(line) }), 0);
  assert.equal(runGate({ ...f.options, runner, tier: 'T2', verify: true }), 0);
  assert.equal(runs, ran, 'the push-time check reuses the receipt without rerunning a stage');
  assert.match(lines.join('\n'), /already passed/);
  assert.throws(
    () => runGate({ ...f.options, runner, tier: 'T2', versions: [['synthetic-toolchain', '2']] }),
    /--t2-stage/,
    'changed inputs never match the recorded receipt',
  );
  f.put('clients/web/src/example.ts', 'export const value = 3;\n');
  f.git('commit', '--quiet', '-am', 'another client change');
  assert.throws(() => runGate({ ...f.options, runner, tier: 'T2', verify: true }), /--t2-stage/);
  assert.equal(runs, ran);
});

test('HS2-Q5XAAK bare push check reuses the explicit ticket receipt without weakening identity', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const base = profileFromTags({ qualified_id: 'git:synthetic', tags: ['tier:T2'] });
  const explicit = { ...base, reason: 'explicit --ticket; tier from tier:T2' };
  const inferred = { ...base, reason: 'HEAD commit subject; tier from tier:T2' };
  const analyzed = ['clients/web::npm run build'];
  const first = prepare(f.repo, undefined, false, f.options.versions, { profile: explicit, analyzed });
  const second = prepare(f.repo, undefined, false, f.options.versions, { profile: inferred, analyzed });
  assert.equal(first.key, second.key, 'resolution explanation does not change the effective profile');
  assert.notEqual(first.profile.reason, second.profile.reason, 'the plan still explains how the ticket was resolved');

  let runs = 0;
  const runner = () => {
    runs += 1;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, profile: explicit, analyzed, runner }), 0);
  const passedStages = runs;
  assert.equal(runGate({ ...f.options, profile: inferred, runner, verify: true }), 0);
  assert.equal(runs, passedStages, 'push reuses the exact passing receipt');

  const changed = { ...inferred, ticket: 'git:another' };
  assert.notEqual(prepare(f.repo, undefined, false, f.options.versions, { profile: changed, analyzed }).key, first.key);
  assert.throws(() => runGate({ ...f.options, profile: changed, runner, verify: true }), /--t2-stage/);
});

test('HS2-RRNZYN reviewed selection persists into exact-input receipt and bare push verification', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = {
    ...profileFromTags({ qualified_id: 'git:HS2-RRNZYN', tags: ['tier:T2'] }),
    developmentStrategy: { preset: 'risk-guided', source: 'project', local_gate: 'risk-selected' },
  };
  const analyzed = ['clients/web::npm run build'];
  const preview = prepare(f.repo, undefined, false, f.options.versions, { profile, analyzed });
  const omitted = preview.stages.filter((stage) => !stage.selected);
  for (const command of ['cargo nextest run', 'npm run test:coverage'])
    assert.ok(
      omitted.some((stage) => stage.command.includes(command)),
      `web-only plan discloses ${command}`,
    );
  assert.ok(
    omitted.some((stage) => stage.cwd === 'spikes/kerf-webawesome'),
    'web-only plan discloses spike',
  );
  const manifest = {
    version: 1,
    ticket: profile.ticket,
    tree: preview.tree,
    base: preview.base,
    changed_paths: [...preview.changes].sort(),
    strategy: 'risk-guided',
    strategy_source: 'project',
    behavior: 'Change a synthetic client state.',
    risks: ['State transition may regress'],
    reviewed_by: 'synthetic reviewer',
    analyzed,
    proposed: [],
    selected: preview.checks.map((stage) => ({
      id: `${stage.cwd}::${stage.command}`,
      reason: 'Affected behavior',
      estimate_ms: 1000,
    })),
    deferred: omitted.map((stage) => ({
      id: `${stage.cwd}::${stage.command}`,
      reason: 'Other platform',
      ci_coverage: 'main CI',
    })),
  };
  const directory = mkdtempSync(join(tmpdir(), 'hs2-rrnzyn-plan-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const path = join(directory, 'reviewed.json');
  writeFileSync(path, JSON.stringify(manifest));
  let runs = 0;
  const runner = () => {
    runs += 1;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, profile, testPlan: path, runner }), 0);
  const receipt = JSON.parse(
    readFileSync(
      join(
        preview.cache,
        `${prepare(f.repo, undefined, false, f.options.versions, { profile, analyzed, testPlan: manifest }).key}.json`,
      ),
    ),
  );
  assert.equal(receipt.testPlan.ticket, profile.ticket);
  assert.deepEqual(receipt.testPlan.selected, manifest.selected);
  assert.deepEqual(
    receipt.deferred,
    omitted.map((stage) => stage.command),
  );
  assert.deepEqual(receipt.testPlan.estimate, { known_ms: manifest.selected.length * 1000, unknown_checks: 0 });
  assert.equal(runGate({ ...f.options, profile, verify: true }), 0);
  assert.ok(runs > 0);
  f.put('clients/web/src/example.ts', 'export const value = 3;\n');
  f.git('commit', '--quiet', '-am', 'changed tree');
  assert.throws(() => runGate({ ...f.options, profile, verify: true }), /require --test-plan/);
});

test('HS2-PNBH4X a stale install blocks the gate and a reinstall changes every receipt key', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const lock = {
    lockfileVersion: 3,
    packages: { '': { name: 'web', dependencies: { kerf: '1.0.0' } }, 'node_modules/kerf': { version: '1.0.1' } },
  };
  f.put('clients/web/package.json', JSON.stringify({ name: 'web', dependencies: { kerf: '1.0.0' } }));
  f.put('clients/web/package-lock.json', JSON.stringify(lock));
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'lockfile advanced');
  // The worktree moved to a lockfile wanting 1.0.1 while node_modules still holds 1.0.0.
  const installed = (version, resolved) =>
    f.put(
      'clients/web/node_modules/.package-lock.json',
      JSON.stringify({ lockfileVersion: 3, packages: { 'node_modules/kerf': { version, resolved } } }),
    );
  installed('1.0.0');
  assert.throws(() => prepare(f.repo, undefined, false, f.options.versions), /locked at 1\.0\.1[\s\S]*npm ci/);
  assert.throws(() => runGate({ ...f.options, runner: () => ({ status: 0 }) }), /HS2-PNBH4X/);
  installed('1.0.1', 'a');
  const first = prepare(f.repo, undefined, false, f.options.versions);
  installed('1.0.1', 'b');
  const second = prepare(f.repo, undefined, false, f.options.versions);
  assert.notEqual(first.key, second.key);
  const webStage = (p) => p.checks.find((stage) => stage.cwd === 'clients/web');
  assert.notEqual(webStage(first).key, webStage(second).key);
});

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const web = (path) => `clients/web/${path}`;
const attachSpecs = [
  'tests/terminal-safari.spec.ts',
  'tests/terminal-liveness.spec.ts',
  'tests/terminal-zoom-refit.spec.ts',
  'tests/webkit-memory.spec.ts',
];

/** A small synthetic client: a runtime whose attach URL comes from a helper, and a search component. */
function exerciseFixture() {
  const sources = new Map([
    [web('src/terminal-viewport.ts'), 'export const url = (id) => `/terminals/${id}/attach`;\n'],
    [
      web('src/terminal-viewport-runtime.ts'),
      "import { url } from './terminal-viewport';\nnew WebSocket(url('a'));\nnode.classList.contains('terminal-viewport--dedicated');\n",
    ],
    [web('src/inline-search.ts'), 'export const parse = (text) => text.split(" ");\n'],
    [
      web('src/components/ticket-search-field.tsx'),
      "import './ticket-search-field.css';\nimport { parse } from '../inline-search';\nexport const TicketSearchField = () => <div class=\"ticket-search-field\" />;\n",
    ],
    [web('src/components/ticket-search-field.css'), '.ticket-search-field__help { inline-size: 1px; }\n'],
    [web('src/trailing-task.ts'), 'export const later = () => undefined;\n'],
    [
      web('src/app/runtime.tsx'),
      "import { later } from '../trailing-task';\nimport { parse } from '../inline-search';\n",
    ],
    [web('src/unrelated-format.ts'), 'export const format = (n) => String(n);\n'],
    [
      web('src/components/badge-count.tsx'),
      'import { format } from \'../unrelated-format\';\nexport const B = () => <span class="badge-count" />;\n',
    ],
  ]);
  const specs = new Map([
    [
      web('tests/terminal-safari.spec.ts'),
      "test('boots', async ({ page }) => {\n  await page.routeWebSocket(/\\/terminals\\/[^/?]+\\/attach(?:\\?.*)?$/, () => {});\n});\n",
    ],
    [
      web('tests/badge.spec.ts'),
      "test('counts', async ({ page }) => {\n  await page.locator('.badge-count').click();\n});\n",
    ],
    [
      web('tests/providers.spec.ts'),
      [
        "import { expect, test } from '@playwright/test';",
        '',
        'async function haltedSessionFixture(page) {',
        '  await page.routeWebSocket(/\\/terminals\\/[^/?]+\\/attach(?:\\?.*)?$/, (route) => void route.close());',
        '}',
        '',
        "test('marks a halted terminal (HS2-HJ4D1H)', async ({ page }) => {",
        '  await haltedSessionFixture(page);',
        '});',
        '',
        'for (const width of [1280, 390])',
        '  test(`inserts a search syntax example from the help as a filter chip at ${width}px (HS2-FR1Y70)`, async ({',
        '    page,',
        '  }) => {',
        "    await page.locator('.ticket-search-field').click();",
        '  });',
        '',
        'test(',
        "  'opens the search syntax help dialog from a wrapped title',",
        '  async ({ page }) => {',
        "    await page.locator('.ticket-search-field__help').waitFor();",
        '  },',
        ');',
        '',
        "test('counts badges in the shipped list', async ({ page }) => {",
        "  await page.locator('.badge-count').click();",
        '});',
        '',
      ].join('\n'),
    ],
  ]);
  return { sources, specs };
}

test('HS2-N7EY18 a terminal runtime change selects the specs that route its attach socket', ROOT_TEST_OPTIONS, () => {
  const index = exerciseIndex([web('src/terminal-viewport-runtime.ts')], exerciseFixture());
  assert.deepEqual(index.files, ['tests/terminal-safari.spec.ts']);
  // The helper that routes the socket reaches the provider test that calls it.
  assert.deepEqual(index.providerTitles, ['marks a halted terminal (HS2-HJ4D1H)']);
  assert.ok(index.reasons[0].includes('terminals/*/attach'));
  const stages = browserStages([web('src/terminal-viewport-runtime.ts')], false, [], {}, index);
  assert.ok(stages.some((stage) => stage.command.includes("'tests/terminal-safari.spec.ts'")));
  assert.ok(
    stages.some(
      (stage) =>
        stage.command.startsWith('npx playwright test tests/providers.spec.ts --grep ') &&
        stage.command.includes('HS2-HJ4D1H'),
    ),
  );
});

test('HS2-N7EY18 the checked-in runtime, replay stream and socket bridge select every attach-socket spec', ROOT_TEST_OPTIONS, () => {
  for (const path of [
    'src/terminal-viewport-runtime.ts',
    'src/terminal-replay-stream.ts',
    'src/terminal-ws-bridge.ts',
  ]) {
    const index = exerciseIndexForRepo(repoRoot, [web(path)]);
    for (const spec of attachSpecs) assert.ok(index.files.includes(spec), `${path} selects ${spec}`);
    for (const slug of ['HS2-HJ4D1H', 'HS2-XYSXVT', 'HS2-EV1XK3', 'HS2-PTC0FD'])
      assert.ok(
        index.providerTitles.some((title) => title.includes(slug)),
        `${path} selects the ${slug} provider case`,
      );
  }
});

test('HS2-R1D0S5 a component change selects the provider cases that render it in the shipped parent', ROOT_TEST_OPTIONS, () => {
  const fixture = exerciseFixture();
  const index = exerciseIndex([web('src/components/ticket-search-field.tsx')], fixture);
  assert.deepEqual(index.providerTitles, [
    'inserts a search syntax example from the help as a filter chip at ',
    'opens the search syntax help dialog from a wrapped title',
  ]);
  assert.deepEqual(index.files, []);
  // The sibling stylesheet speaks for the component.
  assert.deepEqual(
    exerciseIndex([web('src/components/ticket-search-field.css')], fixture).providerTitles,
    index.providerTitles,
  );
  // A hook-less helper reaches the specs through its nearest shipped parent, never through app/.
  const helper = exerciseIndex([web('src/inline-search.ts')], fixture);
  assert.deepEqual(helper.providerTitles, index.providerTitles);
  assert.ok(helper.reasons[0].includes('ticket-search-field.tsx'));
  assert.ok(!helper.reasons[0].includes('app/runtime.tsx'));
  const real = exerciseIndexForRepo(repoRoot, [web('src/components/ticket-search-field.tsx')]);
  assert.ok(real.providerTitles.includes('inserts a search syntax example from the help as a filter chip at '));
  const stages = browserStages([web('src/components/ticket-search-field.tsx')], false, [], {}, real);
  assert.ok(
    stages.some(
      (stage) =>
        stage.command.startsWith('npx playwright test tests/providers.spec.ts --grep ') &&
        stage.command.includes('inserts a search syntax example from the help as a filter chip at '),
    ),
  );
});

test('HS2-N7EY18 HS2-R1D0S5 an unrelated module pulls neither the attach specs nor the syntax-help cases', ROOT_TEST_OPTIONS, () => {
  const fixture = exerciseFixture();
  const unrelated = exerciseIndex([web('src/unrelated-format.ts')], fixture);
  assert.deepEqual(unrelated.files, ['tests/badge.spec.ts']);
  assert.deepEqual(unrelated.providerTitles, ['counts badges in the shipped list']);
  // A module reached only through a composition root adds nothing; the shared rules still apply.
  const rootOnly = exerciseIndex([web('src/trailing-task.ts')], fixture);
  assert.deepEqual(rootOnly, {
    files: [],
    providerTitles: [],
    providerWhole: false,
    demoTitles: [],
    scopedTitles: {},
    reasons: [],
  });
  const real = exerciseIndexForRepo(repoRoot, [web('src/ticket-timeline-data.ts')]);
  for (const spec of attachSpecs) assert.ok(!real.files.includes(spec), spec);
  assert.ok(!real.providerTitles.some((title) => /HS2-HJ4D1H|search syntax example/.test(title)));
  assert.ok(real.files.includes('tests/ticket-timeline-usage.spec.ts'));
});

test(
  'HS2-2E5PZX unique literal role and text names add only the browser cases that use them',
  ROOT_TEST_OPTIONS,
  () => {
    const changed = web('src/components/release-dialog.tsx');
    const sources = new Map([
      [
        changed,
        `const title = 'A variable with useful words';
export const ReleaseDialog = () => <Dialog aria-label="Review release destinations" label="Shared release option">
  <Button title={'Inspect signing details'} />
  <Button ariaLabel="Save" />
  <Button label={'Review deployment state' + suffix} />
</Dialog>;
`,
      ],
      [web('src/components/release-options.tsx'), '<Panel label="Shared release option" />'],
    ]);
    const specs = new Map([
      [
        web('tests/providers.spec.ts'),
        `async function reviewSigning(page) {
  await page.getByText('Inspect signing details').click();
}
test('reviews the release dialog by role', async ({ page }) => {
  await page.getByRole('dialog', { exact: true, name: 'Review release destinations' }).waitFor();
});
test('opens signing details through a helper', async ({ page }) => {
  await reviewSigning(page);
});
test('ignores ambiguous and short labels', async ({ page }) => {
  await page.getByRole('option', { name: 'Shared release option' }).click();
  await page.getByRole('button', { name: 'Save' }).click();
});
test('ignores ordinary strings and composed names', async ({ page }) => {
  expect(copy).toBe('Review release destinations');
  await page.getByText('A variable with useful words').waitFor();
  await page.getByText('Review deployment state').waitFor();
  await page.getByText('Inspect signing details' + suffix).waitFor();
});
`,
      ],
      [
        web('tests/release.spec.ts'),
        `test('shows the chosen signing details', async ({ page }) => {
  await page.getByText('Inspect signing details').waitFor();
});
test('covers an unrelated action', async ({ page }) => {
  await page.getByRole('button', { name: 'Cancel' }).click();
});
`,
      ],
      [
        web('tests/release-startup.spec.ts'),
        `test.beforeEach(async ({ page }) => {
  await page.getByRole('dialog', { name: 'Review release destinations' }).waitFor();
});
test('starts with the wizard open', async () => {});
`,
      ],
    ]);
    const index = exerciseIndex([changed], { sources, specs });
    assert.deepEqual(index.providerTitles, [
      'opens signing details through a helper',
      'reviews the release dialog by role',
    ]);
    assert.equal(index.providerWhole, false);
    assert.deepEqual(index.files, ['tests/release-startup.spec.ts']);
    assert.deepEqual(index.scopedTitles, { 'tests/release.spec.ts': ['shows the chosen signing details'] });
    assert.ok(index.reasons.some((reason) => reason.startsWith('HS2-2E5PZX')));

    const stages = browserStages([changed], false, [], {}, index);
    assert.ok(stages.some((stage) => stage.command.includes('shows the chosen signing details')));
  },
);

test('HS2-N7EY18 shared spec setup, a fixture module and a direct import select the whole file', ROOT_TEST_OPTIONS, () => {
  const { sources, specs } = exerciseFixture();
  specs.set(web('tests/shared-setup.spec.ts'), "page.locator('.badge-count');\ntest.use({});\n");
  specs.set(web('tests/socket-fixture.ts'), 'export const attach = (id) => `/terminals/${id}/attach`;\n');
  specs.set(
    web('tests/proxy.spec.ts'),
    "import { attach } from './socket-fixture';\ntest('proxies', () => attach('a'));\n",
  );
  specs.set(
    web('tests/bridge.spec.ts'),
    "import { format } from '../src/unrelated-format';\ntest('formats', () => format(1));\n",
  );
  const index = exerciseIndex([web('src/unrelated-format.ts')], { sources, specs });
  assert.ok(index.files.includes('tests/bridge.spec.ts'));
  assert.ok(index.files.includes('tests/shared-setup.spec.ts'));
  assert.ok(!index.files.includes('tests/proxy.spec.ts'));
  const runtime = exerciseIndex([web('src/terminal-viewport-runtime.ts')], { sources, specs });
  assert.ok(runtime.files.includes('tests/proxy.spec.ts'));
  // A hook in shared providers setup selects the whole provider file instead of a grep.
  specs.set(web('tests/providers.spec.ts'), "page.locator('.badge-count');\ntest('x', () => {});\n");
  const whole = exerciseIndex([web('src/components/badge-count.tsx')], { sources, specs });
  assert.equal(whole.providerWhole, true);
  const stages = browserStages([web('src/components/badge-count.tsx')], false, [], {}, whole);
  assert.ok(stages.some((stage) => stage.command.includes("'tests/providers.spec.ts'")));
  assert.ok(!stages.some((stage) => stage.command.startsWith('npx playwright test tests/providers.spec.ts --grep ')));
});

test('HS2-MZJQYD a data-component forwarded through a shared banner selects the specs of every shipped parent', ROOT_TEST_OPTIONS, () => {
  const banner = [
    "import './shell-banner.css';",
    'export function ShellBanner({ tone, component, ...banner }) {',
    '  return <div class="shell-banner" data-component={component}><StateBanner {...banner} /></div>;',
    '}',
  ].join('\n');
  const migration = [
    "import { ShellBanner } from './shell-banner';",
    'export function Hs1CleanupBanner({ onDismiss }) {',
    '  return (',
    '    <ShellBanner',
    '      component="hs1-cleanup-banner"',
    '      tone="warning"',
    '      actions={<Button component="not-a-banner-name" onClick={() => onDismiss()} />}',
    '    />',
    '  );',
    '}',
    'export function Hs1JobBanner() {',
    '  return <div data-component="hs1-job-banner" />;',
    '}',
  ].join('\n');
  const demo = [
    "import { ShellBanner } from '../components/shell-banner';",
    'export const x = <ShellBanner component="shell-banner-demo" tone="info" />;',
  ].join('\n');
  const sources = new Map([
    [web('src/components/shell-banner.tsx'), banner],
    [web('src/components/shell-banner.css'), '.shell-banner { background: red; }\n'],
    [web('src/components/hs1-migration.tsx'), migration],
    [web('src/ux-demo/app-chrome-demo.tsx'), demo],
  ]);
  const specs = new Map([
    [
      web('tests/hs1-migration.spec.ts'),
      [
        "test('cleanup banner wraps its state banner', async ({ page }) => {",
        '  const banner = page.locator(\'[data-component="hs1-cleanup-banner"] > [data-component="state-banner"]\');',
        '});',
        "test('job banner reports progress', async ({ page }) => {",
        '  await page.locator(\'[data-component="hs1-job-banner"]\').click();',
        '});',
      ].join('\n'),
    ],
    [web('tests/demo-only.spec.ts'), "test('demo', async () => { await locate('shell-banner-demo'); });\n"],
    [web('tests/unrelated.spec.ts'), "test('other', async () => { await locate('not-a-banner-name'); });\n"],
  ]);
  // The changed shared banner names no hs1 surface itself; its parent passes the name.
  const shell = exerciseIndex([web('src/components/shell-banner.tsx')], { sources, specs });
  assert.deepEqual(shell.files, ['tests/hs1-migration.spec.ts']);
  assert.ok(shell.reasons.some((reason) => reason.includes('hs1-cleanup-banner')));
  // The stylesheet speaks for its component.
  assert.deepEqual(exerciseIndex([web('src/components/shell-banner.css')], { sources, specs }).files, [
    'tests/hs1-migration.spec.ts',
  ]);
  // The composing parent owns both the name it passes and the literal names it renders.
  assert.deepEqual(exerciseIndex([web('src/components/hs1-migration.tsx')], { sources, specs }).files, [
    'tests/hs1-migration.spec.ts',
  ]);
  // The real tree: the HS2-YCB15Z escape.
  const stages = browserStages(
    [web('src/components/shell-banner.tsx')],
    false,
    [],
    {},
    exerciseIndexForRepo(repoRoot, [web('src/components/shell-banner.tsx')]),
  );
  assert.ok(stages.some((stage) => stage.command.includes("'tests/hs1-migration.spec.ts'")));
});

test('HS2-HPT7HX a module that renders another block BEM element selects the spec tests that query it', ROOT_TEST_OPTIONS, () => {
  const field = [
    "import { TicketSearchHelp } from './ticket-search-help';",
    'export function TicketSearchField() {',
    '  return <div class="ticket-search-field"><TicketSearchHelp /></div>;',
    '}',
  ].join('\n');
  const help = [
    'export function TicketSearchHelp({ id, groups }) {',
    '  return (',
    '    <div class="ticket-search-surfaces ticket-search-field__help" data-ticket-slug={id}>',
    '      {groups.map((group) => <span data-syntax-group={group.label} data-key={group.key} />)}',
    '    </div>',
    '  );',
    '}',
  ].join('\n');
  const row = 'export function TicketRow({ slug }) {\n  return <li class="ticket-row" data-ticket-slug={slug} />;\n}';
  const sources = new Map([
    [web('src/components/ticket-search-field.tsx'), field],
    [web('src/components/ticket-search-help.tsx'), help],
    [web('src/components/ticket-row.tsx'), row],
  ]);
  const demoSpec = [
    "test('organizes search syntax help in the WorkspaceHeader demo', async ({ page }) => {",
    "  await expect(page.locator('.ticket-search-field__help')).toBeVisible();",
    '});',
    "test('lists the syntax groups', async ({ page }) => {",
    "  await expect(page.locator('[data-syntax-group]')).toHaveCount(4);",
    '});',
    "test('opens the search field', async ({ page }) => {",
    "  await page.locator('.ticket-search-field').click();",
    '});',
    "test('selects a ticket row', async ({ page }) => {",
    '  await page.locator(\'[data-ticket-slug="HS2-SYNTH1"]\').click();',
    '});',
    "test('pages through keyed rows', async ({ page }) => {",
    "  await page.locator('[data-key]').first().click();",
    '});',
  ].join('\n');
  const specs = new Map([[web('tests/ux-demo.spec.ts'), demoSpec]]);
  const index = exerciseIndex([web('src/components/ticket-search-help.tsx')], { sources, specs });
  // Widened by the rendered element and the data-* name only this module renders; the walk to the
  // field still contributes its own hook, so nothing the old plan selected is lost.
  assert.deepEqual(index.demoTitles, [
    'lists the syntax groups',
    'opens the search field',
    'organizes search syntax help in the WorkspaceHeader demo',
  ]);
  assert.ok(index.reasons.some((reason) => reason.includes('ticket-search-field__help')));
  // The rendered element does not make the hookless module stop the walk to its shipped parent.
  assert.deepEqual(ownHooks(web('src/components/ticket-search-help.tsx'), help).classes, []);
  // The parent's own selection is unchanged: it renders no other block's element.
  assert.deepEqual(exerciseIndex([web('src/components/ticket-search-field.tsx')], { sources, specs }).demoTitles, [
    'opens the search field',
  ]);
  assert.deepEqual(renderedElementClasses(web('src/components/ticket-search-help.tsx'), help), [
    'ticket-search-field__help',
  ]);
  assert.deepEqual(
    renderedElementClasses(web('src/components/note-card.tsx'), "x = 'note-card__body kui-button__label other__part';"),
    ['other__part'],
  );
  assert.deepEqual(renderedElementClasses(web('src/components/note-card.css'), '.other__part {}'), []);
  assert.deepEqual(
    renderedDataAttributes('<a data-syntax-group={x} data-key="k" data-component="a-b" data-open-now\n/>'),
    ['data-open-now', 'data-syntax-group'],
  );
  // The real tree: the 6348ea8ae escape.
  const real = exerciseIndexForRepo(repoRoot, [web('src/components/ticket-search-help.tsx')]);
  assert.ok(
    real.files.includes('tests/ux-demo.spec.ts') ||
      real.demoTitles.some((title) => title.includes('search syntax help in the WorkspaceHeader demo')),
  );
});

test('HS2-MZJQYD data-component helpers read literal, forwarded and passed names', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(
    dataComponentNames(
      '<div data-component="hs1-job-banner" /><p data-component={\'reader-pane\'} data-component="list" />',
    ),
    ['hs1-job-banner', 'reader-pane'],
  );
  assert.deepEqual(forwardedDataComponentProps('<div data-component={component} {...rest} />'), ['component']);
  assert.deepEqual(
    exportedComponents('export function ShellBanner() {}\nexport const Other = () => 1;\nfunction Private() {}'),
    ['ShellBanner', 'Other'],
  );
  const parent = [
    '<ShellBanner component="first-banner" render={() => <ShellBanner component="second-banner" />} />',
    "<ShellBannerish component='not-this-one' />",
    '<ShellBanner\n  tone="info"\n  component=\'third-banner\'\n>',
  ].join('\n');
  assert.deepEqual(jsxPropLiterals(parent, 'ShellBanner', 'component'), [
    'first-banner',
    'second-banner',
    'third-banner',
  ]);
});

test('HS2-N7EY18 route and class hooks come from template, regex and BEM sources', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(routeHooks('const r = /^\\/__hotsheet\\/project-api\\/([^/]+)\\/terminals\\/([^/]+)\\/attach$/;'), [
    'project-api/*/terminals',
    'terminals/*/attach',
  ]);
  const queried = 'el.closest(\'[data-layout-mode="grid"] .app-drawer--open\');';
  assert.deepEqual(ownHooks('clients/web/src/a.ts', queried, '', { queried: true }).classes, [
    'app-drawer',
    'app-drawer--open',
  ]);
  assert.deepEqual(ownHooks('clients/web/src/a.ts', queried).classes, []);
  // One-word stems never become hooks; Kerf classes never do.
  assert.deepEqual(ownHooks('clients/web/src/state.ts', "const s = 'state'; const k = 'kui-button';").classes, []);
});

/** A synthetic catalog: a shared fixture file whose notes another demo file also renders. */
function demoFixture() {
  const sources = new Map([
    [
      web('src/ux-demo/content-components-demo.tsx'),
      [
        'export const READER_NOTES = [{ id: "reader-note" }];',
        'export const demoModule: DemoModule = {',
        '  entries: {',
        "    'note-card': { catalogExamples: true, Demo: NoteCardDemo },",
        "    'markdown-editor': {",
        '      Demo: MarkdownEditorDemo,',
        '    },',
        "    'ticket-reader': { Demo: TicketReaderDemo },",
        '  },',
        '};',
        '',
      ].join('\n'),
    ],
    [
      web('src/ux-demo/workspace-components-demo.tsx'),
      "import { READER_NOTES } from './content-components-demo';\nexport const demoModule: DemoModule = {\n  entries: {\n    'ticket-inspector': { Demo: InspectorDemo },\n  },\n};\n",
    ],
    [
      web('src/ux-demo/list-demo.tsx'),
      'export const demoModule = {\n  entries: {\n    list: { Demo: ListDemo },\n  },\n};\n',
    ],
    [
      web('src/ux-demo/registry.ts'),
      "import { demoModule as a } from './content-components-demo';\nimport { demoModule as b } from './workspace-components-demo';\nimport { demoModule as c } from './list-demo';\n",
    ],
  ]);
  const specs = new Map([
    [
      web('tests/ux-demo.spec.ts'),
      [
        "test('presents note kinds and round-trips reader and Markdown editor compositions', async ({ page }) => {",
        "  await page.goto('/ux-demo?component=note-card');",
        '});',
        '',
        "test('navigates, toggles, closes, and reopens TicketInspector', async ({ page }) => {",
        "  await page.goto('/ux-demo?component=ticket-inspector');",
        '});',
        '',
        "test('keeps list rows aligned', async ({ page }) => {",
        "  await page.goto('/ux-demo?component=list');",
        "  await page.getByRole('list').waitFor();",
        '});',
        '',
      ].join('\n'),
    ],
    [
      web('tests/ticket-reader-stack.spec.ts'),
      "test('stacks readers', async ({ page }) => {\n  await page.locator('[data-component=\"note-card\"]').first().click();\n});\n",
    ],
  ]);
  return { sources, specs };
}

test('HS2-N7EY18 HS2-R1D0S5 a shared ux-demo fixture change selects the demo tests that render it (HS2-EWF0FT escape)', ROOT_TEST_OPTIONS, () => {
  const fixture = demoFixture();
  const changed = web('src/ux-demo/content-components-demo.tsx');
  assert.deepEqual(demoEntryIds(fixture.sources.get(changed)), ['note-card', 'markdown-editor', 'ticket-reader']);
  const index = exerciseIndex([changed], fixture);
  // The importing demo's entry (ticket-inspector) renders READER_NOTES too.
  assert.deepEqual(index.demoTitles, [
    'navigates, toggles, closes, and reopens TicketInspector',
    'presents note kinds and round-trips reader and Markdown editor compositions',
  ]);
  // Demo code is not shipped: a shipped spec's note-card locator is not selected, nor the list demo.
  assert.deepEqual(index.files, []);
  const stages = browserStages([changed], false, [], {}, index);
  assert.ok(
    stages.some(
      (stage) =>
        stage.command.startsWith("npx playwright test 'tests/ux-demo.spec.ts' --grep ") &&
        stage.command.includes('presents note kinds') &&
        !stage.command.includes('keeps list rows aligned'),
    ),
  );
  // A one-word entry id matches only its route, not a role name.
  assert.deepEqual(exerciseIndex([web('src/ux-demo/list-demo.tsx')], fixture).demoTitles, ['keeps list rows aligned']);
  // A catalog aggregator composes every entry, so it selects the whole demo spec.
  const registry = exerciseIndex([web('src/ux-demo/registry.ts')], fixture);
  assert.deepEqual(registry.files, ['tests/ux-demo.spec.ts']);
  assert.deepEqual(registry.demoTitles, []);
  // The checked-in tree: exactly the two tests main CI run 41855929835 failed are selected.
  const real = exerciseIndexForRepo(repoRoot, [changed]);
  for (const title of [
    'presents note kinds and round-trips reader and Markdown editor compositions',
    'navigates, toggles, closes, and reopens TicketInspector',
  ])
    assert.ok(real.demoTitles.includes(title), title);
});

const smokeConfig = readFileSync(new URL('./gate-smoke.json', import.meta.url), 'utf8');
const coverageValidator = readFileSync(new URL('./check-test-coverage.mjs', import.meta.url), 'utf8');

test('HS2-9G0M3V the smoke profile runs only the declared checks and defers the affected suites to CI', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-smoke.json', smokeConfig);
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'declare smoke checks');
  const p = prepare(f.repo, undefined, false, f.options.versions, { smoke: true });
  assert.equal(p.mode, 'smoke');
  assert.equal(p.tier, 'smoke');
  assert.equal(p.budgetMs, null);
  const declared = JSON.parse(smokeConfig).stages.map((stage) => stage.command);
  assert.equal(declared[3], 'node scripts/check-test-coverage.mjs');
  assert.deepEqual(
    p.checks.map((stage) => stage.command),
    declared,
  );
  // No affected-suite expansion and no browser suites, whatever the change touched.
  assert.ok(!p.checks.some((stage) => /playwright|test:unit|test:fixtures/.test(stage.command)));
  assert.ok(p.deferred.some((stage) => stage.command === 'cargo nextest run --all-features --status-level leak'));
  assert.ok(p.deferred.every((stage) => stage.reasons[0].includes('HS2-9G0M3V')));
  // The ordinary plan of the same tree differs, so its receipt is never reused for smoke.
  assert.notEqual(prepare(f.repo, undefined, false, f.options.versions).key, p.key);
});

test('HS2-61Z0JD malformed coverage evidence fails smoke before a receipt, then corrected evidence passes', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-smoke.json', smokeConfig);
  f.put('scripts/check-test-coverage.mjs', coverageValidator);
  f.put('docs/requirement.md', 'Synthetic requirement\n');
  const matrix = (manual) =>
    [
      '<!-- coverage-matrix:begin -->',
      '| Feature | Requirement | Summary | Unit | E2E | Manual | Status |',
      '| --- | --- | --- | --- | --- | --- | --- |',
      `| gallery | docs/requirement.md | Synthetic | clients/web/src/example.ts | clients/web/src/example.ts | ${manual} | double-covered |`,
      '<!-- coverage-matrix:end -->',
      '',
    ].join('\n');
  f.put('docs/TEST-COVERAGE.md', matrix('HS2-ABC123 and HS2-DEF456'));
  f.git(
    'add',
    'scripts/gate-smoke.json',
    'scripts/check-test-coverage.mjs',
    'docs/requirement.md',
    'docs/TEST-COVERAGE.md',
  );
  f.git('commit', '--quiet', '-m', 'malformed synthetic coverage');

  const actualCoverageResults = [];
  const runner = (stage) => {
    if (stage.command !== 'node scripts/check-test-coverage.mjs') return { status: 0 };
    const result = spawnSync(process.execPath, ['scripts/check-test-coverage.mjs'], {
      cwd: f.repo,
      env: withoutGitRepositoryEnv(process.env),
      encoding: 'utf8',
    });
    actualCoverageResults.push(result);
    return { status: result.status ?? 1 };
  };
  const declared = JSON.parse(smokeConfig).stages.map((stage) => stage.command);
  assert.equal(declared[3], 'node scripts/check-test-coverage.mjs');
  assert.equal(runGate({ ...f.options, smoke: true, runner }), 1);
  assert.match(actualCoverageResults.at(-1).stderr, /gallery: missing manual evidence/);
  assert.throws(() => runGate({ ...f.options, smoke: true, verify: true }), /No valid/);

  f.put('docs/TEST-COVERAGE.md', matrix('HS2-ABC123; HS2-DEF456'));
  f.git('add', 'docs/TEST-COVERAGE.md');
  f.git('commit', '--quiet', '-m', 'correct synthetic coverage');
  assert.equal(runGate({ ...f.options, smoke: true, runner }), 0);
  assert.match(actualCoverageResults.at(-1).stdout, /Validated 1 feature coverage rows/);
  assert.equal(runGate({ ...f.options, smoke: true, verify: true }), 0);
  assert.throws(() => runGate({ ...f.options, verify: true }), /No valid/);
});

test('HS2-9G0M3V a smoke receipt is exact, reusable, and never root-gate evidence', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-smoke.json', smokeConfig);
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'declare smoke checks');
  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    return { status: 0 };
  };
  assert.throws(() => runGate({ ...f.options, smoke: true, verify: true }), /No valid/);
  assert.equal(runGate({ ...f.options, smoke: true, runner }), 0);
  assert.equal(ran.length, JSON.parse(smokeConfig).stages.length);
  assert.equal(runGate({ ...f.options, smoke: true, verify: true }), 0);
  // The ordinary gate still has no receipt for this tree.
  assert.throws(() => runGate({ ...f.options, verify: true }), /No valid/);
  const tree = f.git('rev-parse', 'HEAD^{tree}');
  const marker = join(f.repo, f.git('rev-parse', '--git-path', 'hotsheet-root-gate'), tree);
  assert.equal(existsSync(marker), false);
  // A tree change invalidates the receipt.
  f.put('README.md', 'changed\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'change');
  assert.throws(() => runGate({ ...f.options, smoke: true, verify: true }), /No valid/);
});

test('HS2-9G0M3V a failed smoke check records no receipt so nothing is pushed', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-smoke.json', smokeConfig);
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'declare smoke checks');
  const runner = (stage) => ({ status: stage.command === 'cargo lint' ? 101 : 0 });
  assert.equal(runGate({ ...f.options, smoke: true, runner }), 101);
  assert.throws(() => runGate({ ...f.options, smoke: true, verify: true }), /No valid/);
});

test('HS2-9G0M3V the smoke profile refuses selection flags, browser suites and malformed declarations', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('scripts/gate-smoke.json', smokeConfig);
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'declare smoke checks');
  for (const options of [{ tier: 'T1' }, { budgetMs: 1000 }, { ticket: 'HS2-AAA111' }, { analyzed: ['.::cargo lint'] }])
    assert.throws(() => prepare(f.repo, undefined, false, f.options.versions, { smoke: true, ...options }), /--smoke/);
  assert.throws(() => prepare(f.repo, undefined, true, f.options.versions, { smoke: true }), /--smoke/);
  for (const config of [
    { stages: [] },
    { stages: [{ cwd: 'clients/web', command: 'npx playwright test', reason: 'browser' }] },
    { stages: [{ cwd: '.', command: 'cargo lint' }] },
    {
      stages: [
        { cwd: '.', command: 'cargo lint', reason: 'a' },
        { cwd: '.', command: 'cargo lint', reason: 'b' },
      ],
    },
    { stages: [{ cwd: '.', command: 'cargo lint', reason: 'a' }], extra: true },
  ]) {
    f.put('scripts/gate-smoke.json', JSON.stringify(config));
    assert.throws(() => smokeStages(f.repo), JSON.stringify(config));
  }
});

test('HS2-A7X8F5 platform cfg ranges cover gated items, whole files and cfg! lines only', ROOT_TEST_OPTIONS, () => {
  const text = [
    '#[cfg(target_os = "linux")]', // 1
    'fn linux_only() {', // 2
    '    body();', // 3
    '}', // 4
    'fn shared() {}', // 5
    '#[cfg(test)]', // 6
    'mod tests;', // 7
    '#[cfg(not(any(windows, target_os = "macos")))]', // 8
    'mod other;', // 9
    'fn inline() { if cfg!(unix) { run(); } }', // 10
    '#[cfg_attr(windows, allow(dead_code))]', // 11
    'struct Kept {', // 12
    '    field: u8,', // 13
    '}', // 14
  ].join('\n');
  assert.deepEqual(platformCfgRanges(text), [
    { start: 1, end: 4, predicate: 'target_os = "linux"' },
    { start: 8, end: 9, predicate: 'not(any(windows, target_os = "macos"))' },
    { start: 10, end: 10, predicate: 'unix' },
    { start: 11, end: 14, predicate: 'windows, allow(dead_code)' },
  ]);
  assert.deepEqual(platformCfgRanges('#![cfg(target_os = "macos")]\nuse a;\nfn b() {}\n'), [
    { start: 1, end: 4, predicate: 'target_os = "macos"' },
  ]);
  assert.deepEqual(platformCfgRanges('#[cfg(feature = "x")]\nfn f() {}\n'), []);
});

test('HS2-A7X8F5 changed lines report removals, additions and cfg-declared modules', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(changedLines('@@ -3,2 +3 @@\n-a\n-b\n+c\n@@ -10,0 +11,2 @@\n+d\n+e\n'), {
    removed: [3, 4],
    added: [3, 11, 12],
  });
  const files = {
    'old\0src/lib.rs': 'fn a() {}\n#[cfg(target_os = "linux")]\nfn gone() {}\n',
    'new\0src/lib.rs': 'fn a() { changed(); }\n#[cfg(windows)]\nmod win;\n',
    'new\0src/win.rs': 'pub fn w() {}\n',
    'old\0src/win.rs': null,
    'new\0src/plain.rs': 'fn p() {}\n',
    'old\0src/plain.rs': 'fn q() {}\n',
  };
  const read = (side, path) => files[`${side}\0${path}`] ?? null;
  const diffs = {
    // Line 1 is shared code; the removed line 3 was Linux-gated.
    'src/lib.rs': '@@ -1 +1 @@\n-x\n+y\n@@ -3 +2,2 @@\n-z\n+w\n+v\n',
    'src/win.rs': '@@ -0,0 +1 @@\n+pub fn w() {}\n',
    'src/plain.rs': '@@ -1 +1 @@\n-q\n+p\n',
  };
  const changes = ['src/lib.rs', 'src/win.rs', 'src/plain.rs', 'README.md'];
  assert.deepEqual(platformCfgChanges({ changes, read, diff: (path) => diffs[path] ?? '' }), [
    { path: 'src/lib.rs', lines: [2, 3], predicates: ['target_os = "linux"', 'windows'] },
    { path: 'src/win.rs', lines: [1], predicates: ['windows'] },
  ]);
  assert.deepEqual(parentModuleFiles('a/b/mod.rs'), {
    name: 'b',
    parents: ['a/mod.rs', 'a/lib.rs', 'a/main.rs', 'a.rs'],
  });
  const none = platformCfgEvidence([], 'darwin');
  assert.equal(none.summary, 'none');
  const some = platformCfgEvidence([{ path: 'src/win.rs', lines: [1], predicates: ['windows'] }], 'darwin');
  assert.match(some.summary, /^1 Rust file change platform cfg code \(src\/win\.rs:1\); only the macOS branches/);
});

test('HS2-A7X8F5 the gate plan, receipt and output name platform cfg code deferred to CI', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('crates/demo/src/lib.rs', 'pub fn shared() {}\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'rust base');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put('crates/demo/src/lib.rs', 'pub fn shared() {}\n#[cfg(target_os = "linux")]\npub fn linux() {}\n');
  f.put('crates/demo/src/new_mac.rs', '#![cfg(target_os = "macos")]\npub fn mac() {}\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'platform code');
  const p = prepare(f.repo, undefined, false, f.options.versions);
  assert.deepEqual(
    p.platformCfg.files.map((file) => [file.path, file.lines]),
    [
      ['crates/demo/src/lib.rs', [2, 3]],
      ['crates/demo/src/new_mac.rs', [1, 2]],
    ],
  );
  // An untracked new file counts every line as changed.
  f.put('crates/demo/src/untracked_win.rs', '#![cfg(windows)]\npub fn w() {}\n');
  assert.deepEqual(prepare(f.repo, undefined, false, f.options.versions).platformCfg.files.at(-1), {
    path: 'crates/demo/src/untracked_win.rs',
    lines: [1, 2],
    predicates: ['windows'],
  });
  rmSync(join(f.repo, 'crates/demo/src/untracked_win.rs'));
  const lines = [];
  const options = { ...f.options, log: (line) => lines.push(line), runner: () => ({ status: 0 }) };
  assert.equal(runGate(options), 0);
  assert.ok(
    lines.some((line) => line.startsWith('Platform cfg code deferred to CI: 2 Rust files')),
    lines.join('\n'),
  );
  const receipt = JSON.parse(readFileSync(join(p.cache, `${p.key}.json`), 'utf8'));
  assert.equal(receipt.platformCfg.files.length, 2);
  // A reused receipt still names what this host did not compile.
  lines.length = 0;
  assert.equal(runGate(options), 0);
  assert.ok(lines.some((line) => line.startsWith('Local gate already passed')));
  assert.ok(lines.some((line) => line.startsWith('Platform cfg code deferred to CI')));
  // Shared-only Rust changes report nothing.
  f.put('crates/demo/src/lib.rs', 'pub fn shared() { let _ = 1; }\n#[cfg(target_os = "linux")]\npub fn linux() {}\n');
  f.git('commit', '--quiet', '-am', 'shared edit');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD~1');
  const shared = prepare(f.repo, undefined, false, f.options.versions);
  assert.deepEqual(shared.platformCfg.files, []);
});

const INVENTORY = 'labels converted demo specimens through Kerf CatalogExample, not app-owned stages (HS2-Z3FMEZ)';

test('HS2-B42XMS a changed specimen count adds the catalog specimen inventory', ROOT_TEST_OPTIONS, () => {
  assert.equal(catalogSpecimenCount('<CatalogExample a/>\n<CatalogExample\n b/> <CatalogExamples/>'), 2);
  const realSpec = readFileSync(new URL('../clients/web/tests/ux-demo.spec.ts', import.meta.url), 'utf8');
  assert.deepEqual(specimenInventoryTitles(realSpec), [INVENTORY]);
  const empty = { files: [], providerTitles: [], providerWhole: false, demoTitles: ['other demo test'], reasons: [] };
  const texts = {
    base: { 'clients/web/src/ux-demo/list-demo.tsx': '<CatalogExample/><CatalogExample/>' },
    work: {
      'clients/web/src/ux-demo/list-demo.tsx': '<CatalogExample/><CatalogExample/><CatalogExample/>',
      'clients/web/src/ux-demo/new-demo.tsx': '<CatalogExample/>',
      'clients/web/src/ux-demo/same-demo.tsx': '<CatalogExample/>',
      'clients/web/src/ux-demo/catalog.ts': '<CatalogExample/>',
    },
  };
  texts.base['clients/web/src/ux-demo/same-demo.tsx'] = '<CatalogExample/> edited';
  const run = (changes, index = empty) =>
    withSpecimenInventory(index, {
      changes,
      readBase: (path) => texts.base[path] ?? null,
      readWorking: (path) => texts.work[path] ?? null,
      demoSpec: realSpec,
    });
  // An added specimen in a single-word entry's demo selects the inventory beside other titles.
  const added = run(['clients/web/src/ux-demo/list-demo.tsx']);
  assert.deepEqual(added.inventoryTitles, [INVENTORY]);
  assert.deepEqual(added.demoTitles, [INVENTORY, 'other demo test'].sort());
  assert.match(
    added.reasons.at(-1),
    /HS2-B42XMS: clients\/web\/src\/ux-demo\/list-demo\.tsx changes its CatalogExample/,
  );
  // A new demo file counts from zero; a removed one counts to zero.
  assert.ok(run(['clients/web/src/ux-demo/new-demo.tsx']).demoTitles.includes(INVENTORY));
  texts.base['clients/web/src/ux-demo/gone-demo.tsx'] = '<CatalogExample/>';
  assert.ok(run(['clients/web/src/ux-demo/gone-demo.tsx']).demoTitles.includes(INVENTORY));
  // An edit that keeps the count, an aggregator, a test file and non-demo code add nothing.
  for (const path of [
    'clients/web/src/ux-demo/same-demo.tsx',
    'clients/web/src/ux-demo/catalog.ts',
    'clients/web/src/ux-demo/list-demo.test.ts',
    'clients/web/src/components/list.tsx',
  ])
    assert.equal(run([path]), empty, path);
  // Keep the early witness discoverable even when a whole-demo selection already covers it.
  const whole = { ...empty, files: ['tests/ux-demo.spec.ts'], demoTitles: [] };
  const wholeWithInventory = run(['clients/web/src/ux-demo/list-demo.tsx'], whole);
  assert.deepEqual(wholeWithInventory.files, whole.files);
  assert.deepEqual(wholeWithInventory.demoTitles, []);
  assert.deepEqual(wholeWithInventory.inventoryTitles, [INVENTORY]);
});

test('HS2-SB0EFN runs changed catalog counts before a whole providers file in CI First', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const runtime = 'clients/web/src/app/runtime.tsx';
  const providers = 'clients/web/tests/providers.spec.ts';
  const demo = 'clients/web/src/ux-demo/list-demo.tsx';
  const inventory = 'clients/web/tests/ux-demo.spec.ts';
  const specimens = (count) =>
    Array.from({ length: count }, (_, n) => `export const Example${n} = <CatalogExample />;`).join('\n') + '\n';
  const isInventory = (command) => command.includes('HS2-Z3FMEZ');
  const wholeProviders = "npx playwright test 'tests/providers.spec.ts'";

  f.put(runtime, 'export const root = 1;\n');
  f.put(providers, "const retry = 1;\ntest('provider action', async () => {});\n");
  f.put(demo, specimens(3));
  f.put(inventory, `test('${INVENTORY}', async () => {});\n`);
  f.git('add', 'clients/web');
  f.git('commit', '--quiet', '-m', 'catalog and provider base');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  f.put(runtime, 'export const root = 2;\n');
  f.put(providers, "const retry = 2;\ntest('provider action', async () => {});\n");
  f.put(demo, specimens(4));
  f.git('add', runtime, providers, demo);
  f.git('commit', '--quiet', '-m', 'shared application, provider and demo changes');

  const profile = ciFirstProfile(10, ['tier:T1']);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const commands = plan.checks.map((stage) => stage.command);
  const exact = plan.checks.find((stage) => isInventory(stage.command));
  assert.ok(exact);
  assert.equal(exact.floor, true);
  assert.equal(exact.earlyBrowser, true);
  assert.match(exact.command, /^npx playwright test 'tests\/ux-demo.spec.ts' --grep .* --retries 0$/);
  assert.doesNotMatch(exact.command, /--browser/);
  assert.equal(commands.filter(isInventory).length, 1);
  const fixtureIndex = commands.indexOf('npm run test:fixtures');
  assert.ok(fixtureIndex >= 0);
  assert.ok(fixtureIndex < commands.indexOf(exact.command));
  assert.ok(commands.indexOf(exact.command) < commands.indexOf(wholeProviders));

  const failingRun = [];
  assert.equal(
    runGate({
      ...f.options,
      profile,
      clock: () => 0,
      runner: ({ command }) => {
        failingRun.push(command);
        return { status: isInventory(command) ? 1 : 0 };
      },
    }),
    1,
  );
  assert.equal(failingRun.at(-1), exact.command);
  assert.ok(!failingRun.includes(wholeProviders));

  let time = 0;
  const slowRun = [];
  assert.equal(
    runGate({
      ...f.options,
      profile,
      clock: () => time,
      runner: ({ command }) => {
        slowRun.push(command);
        if (command === wholeProviders) time = 31 * 60_000;
        return { status: 0 };
      },
    }),
    0,
  );
  assert.ok(slowRun.includes(exact.command));
  assert.equal(slowRun.at(-1), wholeProviders);

  const explicit = ciFirstProfile(10, ['tier:T1', 'testing:browser']);
  const explicitPlan = prepare(f.repo, undefined, false, f.options.versions, { profile: explicit });
  const explicitCommands = explicitPlan.checks.map((stage) => stage.command);
  const wholeGroup = explicitCommands.findIndex(
    (command) => command.includes("'tests/providers.spec.ts'") && command.includes("'tests/ux-demo.spec.ts'"),
  );
  assert.ok(wholeGroup >= 0);
  assert.ok(explicitCommands.indexOf(exact.command) >= 0);
  assert.ok(explicitCommands.indexOf(exact.command) < wholeGroup);

  const sharedDemo = 'clients/web/src/ux-demo/app-shell-demo.tsx';
  const withChangedInventory = browserStages(
    [demo, inventory, sharedDemo],
    false,
    [],
    { [inventory]: [INVENTORY] },
    { demoTitles: [INVENTORY], inventoryTitles: [INVENTORY] },
    true,
  ).map((stage) => stage.command);
  assert.deepEqual(
    withChangedInventory.filter((command) => command.includes('labels converted demo')),
    [exact.command],
  );
  assert.ok(withChangedInventory.some((command) => command.includes('operates the project tab bar')));
});

test('HS2-B42XMS planning selects the inventory when a single-word demo entry gains a specimen', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const demo = (count) =>
    [
      "import { CatalogExample } from '@kerfjs/ui';",
      'export const demoModule = {',
      '  entries: {',
      '    list: { render: () => null },',
      '  },',
      '};',
      ...Array.from(
        { length: count },
        (_, index) => `export const Specimen${index} = <CatalogExample label="s${index}" />;`,
      ),
      '',
    ].join('\n');
  f.put('clients/web/src/ux-demo/list-demo.tsx', demo(2));
  f.put(
    'clients/web/tests/ux-demo.spec.ts',
    [
      "import { test } from '@playwright/test';",
      `test('${INVENTORY}', async () => {`,
      "  const examples = [['list', 2]];",
      '});',
      "test('opens the list entry', async ({ page }) => {",
      "  await page.goto('/ux-demo?component=list');",
      '});',
      '',
    ].join('\n'),
  );
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'demo base');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const demoStage = (p) => p.checks.find((stage) => stage.command.includes("'tests/ux-demo.spec.ts' --grep"));
  // An edit that keeps the specimen count runs only the tests that open the entry.
  f.put('clients/web/src/ux-demo/list-demo.tsx', demo(2).replace('s0', 'renamed'));
  f.git('commit', '--quiet', '-am', 'same count');
  const same = prepare(f.repo, undefined, false, f.options.versions);
  assert.ok(demoStage(same), same.checks.map((stage) => stage.command).join('\n'));
  assert.ok(!demoStage(same).command.includes('CatalogExample'));
  // Adding a specimen also runs the inventory that pins each entry's count.
  f.put('clients/web/src/ux-demo/list-demo.tsx', demo(3));
  f.git('commit', '--quiet', '-am', 'one more specimen');
  const added = prepare(f.repo, undefined, false, f.options.versions);
  assert.ok(demoStage(added).command.includes('Kerf CatalogExample'), demoStage(added).command);
  assert.ok(demoStage(added).command.includes('opens the list entry'));
  assert.ok(added.checks.every((stage) => !/'tests\/ux-demo\.spec\.ts'(?! --grep)/.test(stage.command)));
});

const AUDIT = 'every UX demo keeps its editable text fields at 16px or larger';

test('HS2-1DF5PQ the catalog walk resolves to its own test title, or the whole file from a helper', ROOT_TEST_OPTIONS, () => {
  const spec = [
    "test.describe('touch phone audit', () => {",
    `  test('${AUDIT}', async ({ page }) => {`,
    "    const entries = await page.evaluate(async (m) => (await import(m)).flattenCatalog(), '/src/ux-demo/catalog.ts');",
    '  });',
    "  test('another phone check', async () => {});",
    '});',
    'test(',
    "  'a wrapped catalog walk title',",
    '  async () => flattenCatalog(),',
    ');',
  ].join('\n');
  assert.deepEqual(catalogWalkingTitles(spec), {
    titles: [AUDIT, 'a wrapped catalog walk title'].sort(),
    unresolved: false,
  });
  const helper = "const all = () => flattenCatalog();\ntest('uses it', () => all());\n";
  assert.deepEqual(catalogWalkingTitles(helper), { titles: [], unresolved: true });
  const real = readFileSync(new URL('../clients/web/tests/touch-field-font.spec.ts', import.meta.url), 'utf8');
  assert.deepEqual(catalogWalkingTitles(real), { titles: [AUDIT], unresolved: false });
});

test('HS2-1DF5PQ a new or changed demo selects the catalog-walking audit by title', ROOT_TEST_OPTIONS, () => {
  const sources = new Map([
    [
      web('src/ux-demo/announcer-overlay-demo.tsx'),
      'export const demoModule = {\n  entries: {\n    announcer: {},\n  },\n};\n',
    ],
    [web('src/ux-demo/catalog.ts'), "import './announcer-overlay-demo';\nexport const flattenCatalog = () => [];\n"],
    [web('src/components/announcer-overlay.tsx'), 'export const AnnouncerOverlay = () => null;\n'],
    [web('src/unrelated-format.ts'), 'export const format = (n) => String(n);\n'],
  ]);
  const specs = new Map([
    [
      web('tests/touch-field-font.spec.ts'),
      [
        "test.describe('touch phone audit', () => {",
        `  test('${AUDIT}', async ({ page }) => {`,
        "    await page.evaluate(async (m) => (await import(m)).flattenCatalog(), '/src/ux-demo/catalog.ts');",
        '  });',
        "  test('keeps native text fields', async () => {});",
        '});',
      ].join('\n'),
    ],
    [
      web('tests/ux-demo.spec.ts'),
      "test('opens the list entry', async ({ page }) => page.goto('/ux-demo?component=list'));\n",
    ],
  ]);
  const index = (changes) => exerciseIndex(changes.map(web), { sources, specs });
  // A new demo alone, and the demo with its component, select the audit test only, not its file.
  for (const changes of [
    ['src/ux-demo/announcer-overlay-demo.tsx'],
    ['src/components/announcer-overlay.tsx', 'src/ux-demo/announcer-overlay-demo.tsx'],
  ]) {
    const selected = index(changes);
    assert.deepEqual(selected.scopedTitles, { 'tests/touch-field-font.spec.ts': [AUDIT] }, changes.join(' '));
    assert.ok(!selected.files.includes('tests/touch-field-font.spec.ts'));
    assert.ok(selected.reasons.some((reason) => reason.startsWith('HS2-1DF5PQ:')));
  }
  // Registering it through an aggregator still runs the audit beside the whole demo spec.
  const registered = index(['src/ux-demo/announcer-overlay-demo.tsx', 'src/ux-demo/catalog.ts']);
  assert.ok(registered.files.includes('tests/ux-demo.spec.ts'));
  assert.deepEqual(registered.scopedTitles, { 'tests/touch-field-font.spec.ts': [AUDIT] });
  // Non-demo code and demo tests add no audit.
  assert.deepEqual(index(['src/unrelated-format.ts']).scopedTitles, {});
  assert.deepEqual(index(['src/ux-demo/catalog.test.ts']).scopedTitles, {});
  // The planner turns the selection into one bounded grep stage.
  const stages = browserStages(
    [web('src/ux-demo/announcer-overlay-demo.tsx')],
    false,
    [],
    {},
    index(['src/ux-demo/announcer-overlay-demo.tsx']),
  );
  const audit = stages.filter((stage) => stage.command.includes('touch-field-font'));
  assert.equal(audit.length, 1);
  assert.equal(audit[0].command, `npx playwright test 'tests/touch-field-font.spec.ts' --grep '${AUDIT}'`);
});

test('HS2-5340N1 a failed suite stage reruns only its failed cases on the same inputs', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const reportPath = join(f.repo, '.git', 'synthetic-playwright.json');
  const target = (stage) => stage.command.startsWith("npx playwright test 'tests/contracts.spec.ts'");
  const reportFor = (stage) =>
    target(stage) ? { kind: 'playwright', path: reportPath, root: join(f.repo, 'clients/web') } : null;
  const report = (cases) =>
    JSON.stringify({
      suites: [
        {
          title: 'contracts.spec.ts',
          file: 'contracts.spec.ts',
          specs: cases.map(([line, title, status]) => ({
            title,
            file: 'contracts.spec.ts',
            line,
            tests: [
              {
                projectName: 'chromium',
                status: status === 'passed' ? 'expected' : 'unexpected',
                results: [{ status, duration: 3 }],
              },
            ],
          })),
        },
      ],
    });
  let script = [];
  const seen = [];
  const runner = (stage, stageReport) => {
    if (!stageReport) {
      seen.push(stage.command);
      return { status: 0 };
    }
    const [status, cases, signal] = script.shift();
    seen.push(stage.command);
    if (cases) writeFileSync(reportPath, report(cases));
    return { status, signal };
  };
  const logs = [];
  const options = { ...f.options, runner, reportFor, log: (line) => logs.push(line) };
  const contract = () =>
    seen.filter((command) => command.startsWith('npx playwright test') && command.includes('contracts'));

  // Full run: one pass, two failures. The gate fails and records only the failures.
  script = [
    [
      1,
      [
        [3, 'passes', 'passed'],
        [9, 'fails', 'failed'],
        [20, 'flakes', 'failed'],
      ],
    ],
  ];
  assert.equal(runGate(options), 1);
  assert.match(contract()[0], /^npx playwright test 'tests\/contracts\.spec\.ts'/);
  assert.ok(
    logs.some((line) => /2 of 3 case\(s\) failed; the next attempt on these inputs reruns only them/.test(line)),
  );
  const before = seen.length;

  // Targeted rerun: one recovers, one still fails. Earlier passing stages are reused.
  script = [
    [
      1,
      [
        [9, 'fails', 'failed'],
        [20, 'flakes', 'passed'],
      ],
    ],
  ];
  assert.equal(runGate(options), 1);
  assert.equal(seen.length, before + 1, 'only the narrowed contract stage ran');
  assert.equal(seen.at(-1), "npx playwright test '/contracts.spec.ts:9' '/contracts.spec.ts:20'");
  assert.ok(logs.some((line) => /Rerun only 2 failed of 3 case\(s\)/.test(line)));

  // The remaining failure passes; later stages run and the receipt records both flakes.
  script = [[0, [[9, 'fails', 'passed']]]];
  assert.equal(runGate(options), 0);
  assert.ok(contract().includes("npx playwright test '/contracts.spec.ts:9'"));
  assert.ok(
    !contract()
      .slice(1)
      .some((command) => command.includes("'tests/contracts.spec.ts'")),
    'never the whole suite again',
  );
  assert.ok(logs.some((line) => /Passed with 2 flaky case\(s\) recorded in the receipt/.test(line)));
  assert.equal(runGate({ ...f.options, verify: true }), 0);
  const cache = join(f.repo, '.git/hotsheet-local-gate');
  const receipt = JSON.parse(
    readFileSync(join(cache, `${prepare(f.repo, undefined, false, f.options.versions).key}.json`), 'utf8'),
  );
  assert.deepEqual(receipt.flaky, [
    '[chromium] contracts.spec.ts:20 › flakes',
    '[chromium] contracts.spec.ts:9 › fails',
  ]);
});

test('HS2-664XN4 an interrupted nextest report forces the next attempt to run the whole stage', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const command = 'cargo nextest run --all-features --status-level leak';
  const report = {
    kind: 'nextest',
    path: join(f.repo, '.git', 'nextest.xml'),
    transcriptPath: join(f.repo, '.git', 'nextest.log'),
    root: f.repo,
  };
  const attempts = [];
  const options = {
    ...f.options,
    full: true,
    reportFor: (stage) => (stage.command === command ? report : null),
    runner: (stage, stageReport) => {
      if (!stageReport) return { status: 0 };
      attempts.push(stage.command);
      if (attempts.length > 1) return { status: 0 };
      writeFileSync(
        report.path,
        '<testsuites tests="2">' +
          '<testcase classname="bin" name="fails"><failure message="assertion failure"/></testcase>' +
          '<testcase classname="bin" name="stops"><failure type="test abort">process aborted with signal 2 (SIGINT)</failure></testcase>' +
          '</testsuites>',
      );
      writeFileSync(
        report.transcriptPath,
        '    Starting 3 tests across 1 binary\n     Summary [ 0.3s] 2 tests run: 2 failed\n',
      );
      return { status: 100 };
    },
  };
  assert.equal(runGate(options), 100);
  assert.equal(existsSync(report.transcriptPath), false);
  assert.equal(runGate(options), 0);
  assert.deepEqual(attempts, [command, command]);
});

test('HS2-7KCRKQ interrupted full and narrowed Playwright runs force a full-stage rerun', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const root = join(f.repo, 'clients/web');
  const path = join(f.repo, '.git', 'synthetic-playwright.json');
  const report = (cases) =>
    JSON.stringify({
      suites: [
        {
          title: 'contracts.spec.ts',
          file: 'contracts.spec.ts',
          specs: cases.map(([line, title, status, attempt]) => ({
            title,
            file: 'contracts.spec.ts',
            line,
            tests: [
              {
                projectName: 'chromium',
                status,
                expectedStatus: 'passed',
                results: attempt ? [{ status: attempt, duration: 1 }] : [],
              },
            ],
          })),
        },
      ],
    });
  const failed = [9, 'fails', 'unexpected', 'failed'];
  const commands = [];
  let status;
  let cases;
  const options = {
    ...f.options,
    reportFor: (stage) =>
      stage.command.startsWith("npx playwright test 'tests/contracts.spec.ts'")
        ? { kind: 'playwright', path, root }
        : null,
    runner: (stage, stageReport) => {
      if (!stageReport) return { status: 0 };
      commands.push(stage.command);
      writeFileSync(path, report(cases));
      return { status };
    },
  };

  // The runner reports a real failure alongside work that was stopped or never started.
  cases = [failed, [20, 'stopped', 'skipped', 'interrupted'], [21, 'unrun', 'skipped']];
  status = 1;
  assert.equal(runGate(options), 1);
  const full = commands.at(-1);
  assert.match(full, /^npx playwright test 'tests\/contracts\.spec\.ts'/);

  // An ordinary complete failure still narrows the next attempt.
  cases = [failed];
  assert.equal(runGate(options), 1);
  assert.equal(commands.at(-1), full);

  // A shell can report the interruption as a numeric exit even with a complete-looking report.
  status = 130;
  assert.equal(runGate(options), 130);
  assert.equal(commands.at(-1), "npx playwright test '/contracts.spec.ts:9'");

  status = 0;
  cases = [[9, 'fails', 'expected', 'passed']];
  assert.equal(runGate(options), 0);
  assert.equal(commands.at(-1), full);
});

test('HS2-5340N1 an unprovable failure or changed inputs rerun the whole suite stage', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const reportPath = join(f.repo, '.git', 'synthetic-playwright.json');
  const target = (stage) => stage.command.startsWith("npx playwright test 'tests/contracts.spec.ts'");
  const reportFor = (stage) =>
    target(stage) ? { kind: 'playwright', path: reportPath, root: join(f.repo, 'clients/web') } : null;
  const failing = JSON.stringify({
    suites: [
      {
        title: 'contracts.spec.ts',
        file: 'contracts.spec.ts',
        specs: [
          {
            title: 'fails',
            file: 'contracts.spec.ts',
            line: 9,
            tests: [{ projectName: 'chromium', status: 'unexpected', results: [{ status: 'failed', duration: 1 }] }],
          },
        ],
      },
    ],
  });
  let next;
  const commands = [];
  const runner = (stage, stageReport) => {
    if (!stageReport) return { status: 0 };
    commands.push(stage.command);
    const { status, body, signal } = next;
    rmSync(reportPath, { force: true });
    if (body) writeFileSync(reportPath, body);
    return { status, signal };
  };
  const progressRows = [];
  const options = { ...f.options, runner, reportFor,
    jobPlanKey: gateJobKey(prepare(f.repo, undefined, false, f.options.versions).checks),
    jobWrite: (line) => progressRows.push(JSON.parse(line.slice('HOTSHEET_JOB_V1 '.length))),
  };
  const whole = (command) => command.startsWith("npx playwright test 'tests/contracts.spec.ts'");

  for (const [reason, outcome] of [
    ['no report', { status: 1 }],
    ['interrupted', { status: null, signal: 'SIGINT', body: failing }],
    ['exit without a failed case', { status: 1, body: JSON.stringify({ suites: [] }) }],
  ]) {
    next = outcome;
    assert.notEqual(runGate(options), 0, reason);
    next = { status: 1 };
    assert.equal(runGate(options), 1, reason);
    assert.ok(whole(commands.at(-1)), `${reason}: the next attempt reran the whole stage`);
  }

  next = { status: 1, body: failing };
  assert.equal(runGate(options), 1);
  // HS2-YD292M: a zero exit without the required narrowed report is still a failed check.
  next = { status: 0 };
  assert.equal(runGate(options), 1);
  assert.equal(progressRows.at(-1).status, 'failed');
  f.put('clients/web/src/example.ts', 'export const value = 4;\n');
  f.git('commit', '--quiet', '-am', 'changed inputs');
  next = { status: 0, body: failing.replace('"unexpected"', '"expected"').replace('"failed"', '"passed"') };
  assert.equal(runGate(options), 0);
  assert.ok(whole(commands.at(-1)), 'changed inputs invalidate the targeted record');
});

test('HS2-XTQHPK every gate stage inherits the OS keychain kill switch', ROOT_TEST_OPTIONS, () => {
  // Importing the gate sets it on process.env, which every stage and spawned binary inherits.
  assert.equal(process.env.HOTSHEET_NATIVE_SECRETS, 'deny');
  const source = readFileSync(new URL('./local-gate.mjs', import.meta.url), 'utf8');
  assert.match(source, /^process\.env\.HOTSHEET_NATIVE_SECRETS = 'deny';$/m);
});

test('HS2-RS0SYH runs every nextest stage without fail-fast so its report lists every case', ROOT_TEST_OPTIONS, () => {
  const nextest = { kind: 'nextest' };
  const full = 'cargo nextest run --all-features --status-level leak';
  assert.equal(instrumentedCommand(full, nextest), `${full} --no-fail-fast`);
  // A narrowed rerun keeps its filter and also runs every requested case.
  const narrowed = `${full} -E '(binary_id(=a) & test(=b))'`;
  assert.equal(instrumentedCommand(narrowed, nextest), `${narrowed} --no-fail-fast`);
  // Already present: unchanged, never doubled.
  assert.equal(instrumentedCommand(`${full} --no-fail-fast`, nextest), `${full} --no-fail-fast`);
  // Options go before a test-binary passthrough.
  assert.equal(
    instrumentedCommand('cargo nextest run -p x -- --ignored', nextest),
    'cargo nextest run -p x --no-fail-fast -- --ignored',
  );
  // Other runners keep their reporter instrumentation; an unreported stage is untouched.
  assert.equal(
    instrumentedCommand('npx playwright test a.spec.ts', { kind: 'playwright' }, {}),
    'npx playwright test a.spec.ts --reporter=line,json',
  );
  assert.equal(
    instrumentedCommand('npm run test:unit', { kind: 'vitest', path: '/r/v.json' }),
    "npm run test:unit -- --reporter=default --reporter=json --outputFile.json='/r/v.json'",
  );
  assert.equal(instrumentedCommand('cargo fmt --all --check', null), 'cargo fmt --all --check');
});

test('HS2-JJ0V2F gate keeps JSON and line output with opt-in local attempt progress', ROOT_TEST_OPTIONS, () => {
  const command = 'npx playwright test a.spec.ts';
  const report = { kind: 'playwright' };
  const local = { HOTSHEET_PLAYWRIGHT_PROGRESS_DIR: '/private/synthetic/run' };
  assert.equal(
    instrumentedCommand(command, report, local),
    `${command} --reporter=line,json,../../scripts/playwright-shard-progress.mjs`,
  );
  assert.equal(instrumentedCommand(command, report, { ...local, CI: '1' }), `${command} --reporter=line,json`);
  assert.equal(instrumentedCommand(`${command} --list`, report, local), `${command} --list --reporter=line,json`);
});

/** HS2-ZGS7JP: a CI First profile for a T2 ticket, with the smallest configurable budget. */
function ciFirstProfile(minutes = 1, tags = ['tier:T2']) {
  return bestEffortProfile(profileFromTags({ qualified_id: 'git:HS2-ZGS7JP', tags }), {
    preset: 'ci-first',
    source: 'project',
    integration: 'serial',
    local_gate: 'best-effort',
    local_budget_minutes: minutes,
    push_without_receipt: true,
  });
}

test('HS2-PQVRR1 CI First validates feature coverage before an affected Rust suite', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('crates/hotsheet-cli/src/lib.rs', 'pub fn synthetic_gate_change() {}\n');
  f.git('add', 'crates/hotsheet-cli/src/lib.rs');
  f.git('commit', '--quiet', '-m', 'synthetic Rust change');
  const profile = ciFirstProfile(10);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const coverage = 'node scripts/check-test-coverage.mjs';
  const nextest = 'cargo nextest run --all-features --status-level leak';
  const commands = plan.checks.map((stage) => stage.command);
  assert.ok(commands.includes(nextest), 'Rust source selects nextest');
  assert.ok(commands.indexOf(coverage) < commands.indexOf(nextest), 'coverage validates before nextest starts');

  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    return { status: stage.command === coverage ? 1 : 0 };
  };
  assert.equal(runGate({ ...f.options, profile, runner }), 1);
  assert.ok(ran.includes(coverage), 'the validator ran');
  assert.ok(!ran.includes(nextest), 'a coverage failure stops the gate before the broad Rust suite');
});

test('HS2-140YMZ CI First validates route/OpenAPI completeness before an affected Rust suite', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('crates/hotsheet-server/src/lib.rs', 'pub fn synthetic_route_change() {}\n');
  f.git('add', 'crates/hotsheet-server/src/lib.rs');
  f.git('commit', '--quiet', '-m', 'synthetic server route change');
  const profile = ciFirstProfile(10);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const coverage = 'node scripts/check-test-coverage.mjs';
  const openapi = 'node scripts/check-openapi-routes.mjs';
  const nextest = 'cargo nextest run --all-features --status-level leak';
  const commands = plan.checks.map((stage) => stage.command);
  assert.ok(commands.indexOf(coverage) < commands.indexOf(openapi));
  assert.ok(commands.indexOf(openapi) < commands.indexOf(nextest));
  assert.equal(plan.checks.find((stage) => stage.command === openapi)?.cwd, 'clients/web');
  assert.ok(!plan.deferred.some((stage) => stage.command === openapi), 'the early check is selected');

  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    return { status: stage.command === openapi ? 1 : 0 };
  };
  assert.equal(runGate({ ...f.options, profile, runner }), 1);
  assert.ok(ran.includes(openapi), 'the validator ran');
  assert.ok(!ran.includes(nextest), 'a route mismatch stops the gate before broad Rust tests');
});

test('HS2-B5GH05 selects all affected native stages and reports cross-target omissions', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('crates/hotsheet-cli/src/lib.rs', 'pub fn changed() {}\n');
  f.git('add', 'crates/hotsheet-cli/src/lib.rs');
  f.git('commit', '--quiet', '-m', 'synthetic Rust change');
  const profile = ciFirstProfile();
  const windows = 'node scripts/windows-cfg-check.mjs';
  const ordinary = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.ok(ordinary.checks.some((stage) => stage.command === windows));
  for (const full of [false, true]) {
    const native = prepare(f.repo, undefined, full, f.options.versions, { profile, hostOnly: true });
    const commands = native.checks.map((stage) => stage.command);
    assert.ok(commands.includes('cargo lint'));
    assert.ok(commands.includes('cargo nextest run --all-features --status-level leak'));
    assert.ok(commands.includes('npm run build'));
    assert.ok(!commands.includes(windows));
    assert.equal(native.mode, full ? 'full' : 'selected');
    assert.equal(native.bestEffort, false);
    assert.equal(native.budgetMs, null);
    assert.deepEqual(native.deferred, []);
    assert.deepEqual(native.hostOnly.omittedChecks, [{ cwd: '.', command: windows, target: 'x86_64-pc-windows-gnu' }]);
    assert.ok(native.hostOnly.omittedTargets.includes(process.platform === 'linux' ? 'macos-arm64' : 'linux-arm64'));
    assert.equal(native.hostOnly.arch, process.arch);
  }
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { profile, hostOnly: true, budgetMs: 1 }),
    /--host-only cannot be combined with --budget/,
  );
  assert.throws(
    () => prepare(f.repo, undefined, false, f.options.versions, { hostOnly: true, smoke: true }),
    /--smoke cannot be combined/,
  );
});

test('HS2-B5GH05 runs after the CI First clock expires and isolates host-only receipts', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile();
  const ordinary = { ...f.options, profile };
  const host = { ...ordinary, hostOnly: true };
  const prepareFor = (options) => prepare(f.repo, undefined, false, f.options.versions, options);
  const plan = prepareFor(host);
  const ordinaryPlan = prepareFor(ordinary);
  const marker = join(f.repo, f.git('rev-parse', '--git-path', 'hotsheet-root-gate'), plan.tree);
  let now = 0;
  const ran = [];
  const lines = [];
  const runner = (stage) => {
    now += 60_001;
    ran.push(stage.command);
    return { status: 0 };
  };
  assert.equal(runGate({ ...ordinary, runner, clock: () => now }), 0);
  assert.ok(existsSync(marker), 'normal verification writes the ordinary gate marker');
  assert.throws(() => runGate({ ...host, verify: true }), /No valid exact-input local gate receipt/);
  assert.ok(existsSync(marker), 'host-only verification never clears the ordinary marker');
  rmSync(marker);

  ran.length = 0;
  assert.equal(runGate({ ...host, runner, clock: () => now, log: (line) => lines.push(line) }), 0);
  assert.deepEqual(
    ran,
    plan.checks.map((stage) => stage.command),
  );
  assert.ok(!existsSync(marker), 'host-only verification leaves the ordinary marker alone');
  assert.match(lines.join('\n'), /Host-only verification/);
  const receipt = JSON.parse(readFileSync(join(plan.cache, `${plan.key}.json`), 'utf8'));
  assert.deepEqual(receipt.hostOnly, plan.hostOnly);
  assert.equal(runGate({ ...host, verify: true }), 0);
  rmSync(join(ordinaryPlan.cache, `${ordinaryPlan.key}.json`));
  assert.throws(() => runGate({ ...ordinary, verify: true }), /No valid exact-input local gate receipt/);
});

test('HS2-VDYCMQ / HS2-RVDN7V runs changed source inventories after budget exhaustion', ROOT_TEST_OPTIONS, (t) => {
  const cases = [
    {
      changes: ['clients/web/src/components/new-row.tsx'],
      policy: ['npx vitest run --project unit src/each-collection-policy.test.ts'],
      broad: 'npm run test:unit',
    },
    {
      changes: ['crates/hotsheet-ticketing/src/new/git_call.rs'],
      policy: ['node scripts/rust-source-policy.mjs one-path-spelling workspace-bin-snapshot ticketing-git-execution',
        'node scripts/rust-source-policy.mjs --workspace-scans',
      ],
      broad: 'cargo nextest run --all-features --status-level leak',
    },
    {
      changes: ['crates/hotsheet-server/tests/opencode_v2_terminal.rs'],
      policy: ['node scripts/rust-source-policy.mjs one-path-spelling workspace-bin-snapshot',
        'node scripts/rust-source-policy.mjs --workspace-scans',
      ],
      broad: 'cargo nextest run --all-features --status-level leak',
    },
    { changes: ['clients/web/src/components/unrelated.spec.tsx', 'docs/README.md'], policy: [] },
  ];
  for (const { changes, policy, broad } of cases) {
    const f = fixture(t);
    f.put('clients/web/src/each-collection-policy.test.ts', 'readFileSync(readdirSync(sourceRoot)[0]);');
    f.git('add', 'clients/web/src/each-collection-policy.test.ts');
    f.git('commit', '--quiet', '-m', 'unchanged source inventory');
    f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    for (const path of changes) f.put(path, '// synthetic source');
    f.git('add', ...changes);
    f.git('commit', '--quiet', '-m', 'change inventoried paths');
    const profile = ciFirstProfile();
    const planned = prepare(f.repo, undefined, false, f.options.versions, { profile });
    const inventoryCommands = (commands) =>
      commands.filter((command) => /rust-source-policy|each-collection-policy/.test(command));
    assert.deepEqual(inventoryCommands(planned.checks.map(({ command }) => command)), policy);
    assert.ok(planned.checks.filter(({ command }) => policy.includes(command)).every(staticCheckStage));
    let now = 0;
    const ran = [];
    assert.equal(
      runGate({
        ...f.options,
        profile,
        clock: () => now,
        runner: ({ command }) => {
          now += 60_000;
          ran.push(command);
          return { status: 0 };
        },
      }),
      0,
    );
    assert.deepEqual(inventoryCommands(ran), policy);
    if (broad) {
      assert.ok(!ran.includes(broad));
      const receipt = JSON.parse(readFileSync(join(planned.cache, `${planned.key}.json`), 'utf8'));
      assert.ok(receipt.deferred.includes(broad), `${broad} is still reported as deferred`);
    }
  }
});

test('HS2-ZGS7JP best effort budgets a T2 ticket, needs no analyzed selection or plan, and lists deferrals', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile();
  assert.equal(profile.budgetMs, 60_000);
  assert.equal(profile.tier, 'T2');
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.equal(plan.bestEffort, true);
  assert.equal(plan.budgetMs, 60_000, 'T2 keeps the best-effort budget instead of an unbounded selection');
  assert.ok(plan.checks.length > 2, 'the mandatory floor is planned');
  assert.ok(plan.deferred.length > 0, 'unknown-cost affected checks are deferred to CI');
  assert.ok(plan.deferred.every((stage) => /deferred to CI/.test(stage.budgetReason)));
  // A requested T2 stage is an additive request, never a required selection.
  const build = 'clients/web::npm run build';
  const requested = prepare(f.repo, undefined, false, f.options.versions, { profile, analyzed: [build] });
  assert.ok(requested.checks.some((stage) => `${stage.cwd}::${stage.command}` === build));
  // A ticket's own test-budget tag can only shorten the strategy budget.
  assert.equal(ciFirstProfile(10, ['tier:T1', 'test-budget:2m']).budgetMs, 120_000);
  assert.equal(ciFirstProfile(1, ['tier:T1', 'test-budget:2m']).budgetMs, 60_000);

  // A fake clock: each stage takes 25 s, so the budget is spent during the static checks. HS2-C8PWWV:
  // static checks run first and the clock never defers them; the suites after them are deferred.
  const started = plan.checks.filter((stage) => staticCheckStage(stage)).length;
  assert.ok(started > 3 && started < plan.checks.length);
  assert.ok(plan.checks.slice(started).every((stage) => !staticCheckStage(stage)));
  let now = 0;
  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    now += 25_000;
    return { status: 0 };
  };
  const lines = [];
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now, log: (line) => lines.push(line) }), 0);
  assert.equal(ran.length, started, 'suites start until the budget has elapsed, then stop');
  const receipt = JSON.parse(readFileSync(join(plan.cache, `${plan.key}.json`), 'utf8'));
  const ids = plan.checks.map((stage) => `${stage.cwd}::${stage.command}`);
  assert.deepEqual(receipt.bestEffort.ran, ids.slice(0, started));
  assert.deepEqual(receipt.bestEffort.runtimeDeferred, ids.slice(started));
  assert.equal(receipt.bestEffort.budgetMs, 60_000);
  assert.equal(receipt.bestEffort.strategy, 'ci-first');
  for (const stage of plan.checks.slice(started)) assert.ok(receipt.deferred.includes(stage.command));
  for (const stage of plan.deferred) assert.ok(receipt.deferred.includes(stage.command));
  assert.match(lines.join('\n'), new RegExp(`Best-effort gate \\(HS2-ZGS7JP\\): ${started} check\\(s\\) ran`));
  assert.match(lines.join('\n'), /deferred to CI: \n/);

  // Verification accepts the best-effort receipt; a new run spends a fresh budget on the
  // runtime-deferred stages and reuses the stages that already passed.
  assert.equal(runGate({ ...f.options, profile, verify: true }), 0);
  ran.length = 0;
  now = 0;
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 0);
  assert.deepEqual(
    ran,
    plan.checks.slice(started, started + 3).map((stage) => stage.command),
  );
});

test('HS2-JRCAGB a timing update changes the next plan without discarding an in-flight gate', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile();
  const path = join(f.repo, '.git', 'hotsheet-gate-timings.json');
  const contract = "npx playwright test 'tests/contracts.spec.ts'";
  const observation = (ms) => ({
    cwd: 'clients/web',
    command: contract,
    status: 0,
    ms,
    files: [{ key: playwrightWholeFileKey('contracts.spec.ts'), ms }],
  });
  recordCompletedGate(path, [observation(5_000)]);

  const plan = () => prepare(f.repo, undefined, false, f.options.versions, { profile });
  const before = plan();
  assert.ok(before.checks.some((stage) => stage.command === contract));
  const ran = [];
  const runner = (stage) => {
    if (!ran.length) {
      recordCompletedGate(
        path,
        Array.from({ length: 4 }, () => observation(200_000)),
      );
      const next = plan();
      assert.equal(next.tree, before.tree);
      assert.equal(next.base, before.base);
      assert.ok(next.deferred.some((check) => check.command.includes('tests/contracts.spec.ts')));
      assert.notEqual(next.key, before.key);
    }
    ran.push(stage.command);
    return { status: 0 };
  };

  assert.equal(runGate({ ...f.options, profile, runner, clock: () => 0 }), 0);
  assert.ok(ran.includes(contract));
  const receipt = JSON.parse(readFileSync(join(before.cache, `${before.key}.json`), 'utf8'));
  assert.equal(receipt.tree, before.tree);
  assert.ok(receipt.bestEffort.ran.includes(`clients/web::${contract}`));
});

test('HS2-PTDKWV a passing receipt stays verifiable after timing-only reselection, and only then', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile();
  const timings = join(f.repo, '.git', 'hotsheet-gate-timings.json');
  const contract = "npx playwright test 'tests/contracts.spec.ts'";
  const observation = (ms) => ({
    cwd: 'clients/web',
    command: contract,
    status: 0,
    ms,
    files: [{ key: playwrightWholeFileKey('contracts.spec.ts'), ms }],
  });
  recordCompletedGate(timings, [observation(5_000)]);
  const plan = () => prepare(f.repo, undefined, false, f.options.versions, { profile });
  const passed = plan();
  assert.ok(passed.checks.some((stage) => stage.command === contract), 'the fast contract unit is selected');
  let runs = 0;
  const runner = () => {
    runs += 1;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => 0 }), 0);
  const ran = runs;
  const receipt = JSON.parse(readFileSync(join(passed.cache, `${passed.key}.json`), 'utf8'));
  assert.match(receipt.timingSnapshot, /^[0-9a-f]{64}$/, 'the receipt names the timing it planned with');

  // The run's own observations (here, much slower) move the optional contract unit out of the plan.
  recordCompletedGate(timings, Array.from({ length: 4 }, () => observation(200_000)));
  const moved = plan();
  assert.equal(moved.tree, passed.tree);
  assert.notEqual(moved.key, passed.key, 'timing-only reselection changes the live plan key');
  assert.ok(moved.deferred.some((stage) => stage.command.includes('tests/contracts.spec.ts')));

  const lines = [];
  assert.equal(runGate({ ...f.options, profile, runner, verify: true, log: (line) => lines.push(line) }), 0);
  assert.match(lines.join('\n'), /Timing estimates changed[\s\S]*already passed/);
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => 0 }), 0, 'a bare push check reuses it too');
  assert.equal(runs, ran, 'no stage reran');

  // Every non-timing identity still fails closed.
  const refuse = (options, why) =>
    assert.throws(() => runGate({ ...f.options, profile, runner, verify: true, ...options }), /No valid exact-input/, why);
  refuse({ versions: [['synthetic-toolchain', '2']] }, 'a changed tool');
  refuse({ profile: ciFirstProfile(2) }, 'a changed budget policy');
  const snapshot = join(passed.cache, `timing-${receipt.timingSnapshot}.json.gz`);
  const original = readFileSync(snapshot);
  writeFileSync(snapshot, 'not a snapshot');
  refuse({}, 'a corrupted snapshot');
  writeFileSync(snapshot, gzipSync(JSON.stringify({ version: 1, stages: {}, files: {}, attempts: [] })));
  refuse({}, 'a snapshot whose content no longer matches its digest');
  rmSync(snapshot);
  refuse({}, 'a missing snapshot');
  writeFileSync(snapshot, original);
  assert.equal(runGate({ ...f.options, profile, runner, verify: true }), 0, 'the intact snapshot verifies again');
  f.put('clients/web/src/example.ts', 'export const value = 3;\n');
  assert.throws(() => runGate({ ...f.options, profile, runner, verify: true }), /clean checkout/, 'a dirty tree');
  f.git('commit', '--quiet', '-am', 'another client change');
  refuse({}, 'changed input blobs');
  assert.equal(runs, ran);
});

test('hs2_c8pwwv_web_test_change_runs_web_eslint_before_suites_and_past_the_clock', ROOT_TEST_OPTIONS, (t) => {
  // HS2-CSPDW8's change set: web specs, a shared tests/ helper and a src/ policy test only.
  const f = fixture(t);
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  for (const path of [
    'clients/web/src/eslint-policy.test.ts',
    'clients/web/tests/project-tab-warm-cache.spec.ts',
    'clients/web/tests/providers.spec.ts',
    'clients/web/tests/server-event-fixtures.ts',
  ])
    f.put(path, 'export const synthetic = 1;\n');
  f.git('add', 'clients/web');
  f.git('commit', '--quiet', '-m', 'synthetic web test change');
  const profile = ciFirstProfile(1, ['tier:T1']);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const ids = plan.checks.map((stage) => `${stage.cwd}::${stage.command}`);
  const lint = ids.indexOf('clients/web::npm run lint:web');
  assert.ok(lint >= 0, 'a tests/ or src/ change selects web ESLint');
  assert.ok(ids.includes('clients/web::npm run format:sources:check'));
  assert.ok(ids.includes('clients/web::npm run typecheck'));
  const firstSuite = plan.checks.findIndex((stage) => !staticCheckStage(stage));
  assert.ok(firstSuite > lint, 'web ESLint runs before every suite');
  assert.ok(plan.checks.slice(firstSuite).every((stage) => !staticCheckStage(stage)));

  // Every stage takes 25 s, so the budget is spent after the third static check; the remaining
  // static checks still run, and only the suites are deferred to CI.
  let now = 0;
  const ran = [];
  const runner = (stage) => {
    ran.push(`${stage.cwd}::${stage.command}`);
    now += 25_000;
    return { status: 0 };
  };
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 0);
  assert.deepEqual(ran, ids.slice(0, firstSuite));
  const receipt = JSON.parse(readFileSync(join(plan.cache, `${plan.key}.json`), 'utf8'));
  assert.deepEqual(receipt.bestEffort.runtimeDeferred, ids.slice(firstSuite));
});

test('hs2_c8pwwv_a_failing_suite_cannot_hide_web_eslint', ROOT_TEST_OPTIONS, (t) => {
  // A full gate (as for a stack that touches scripts/) whose Rust suite fails still ran web ESLint.
  const f = fixture(t);
  const plan = prepare(f.repo, undefined, true, f.options.versions);
  const ids = plan.checks.map((stage) => `${stage.cwd}::${stage.command}`);
  const nextest = ids.indexOf('.::cargo nextest run --all-features --status-level leak');
  for (const check of [
    '.::cargo fmt --all --check',
    '.::cargo lint',
    'clients/web::npm run format:sources:check',
    'clients/web::npm run lint:web',
    'clients/web::npm run typecheck',
    'migrator::npm run lint',
    'spikes/kerf-webawesome::npm run lint',
  ])
    assert.ok(ids.indexOf(check) >= 0 && ids.indexOf(check) < nextest, `${check} runs before cargo nextest`);
  const ran = [];
  const runner = (stage) => {
    ran.push(`${stage.cwd}::${stage.command}`);
    return { status: stage.command.startsWith('cargo nextest') ? 1 : 0 };
  };
  assert.equal(runGate({ ...f.options, full: true, runner }), 1);
  assert.ok(ran.includes('clients/web::npm run lint:web'), 'web ESLint ran before the suite failed');
});

test('HS2-ZGS7JP a failing best-effort stage still fails the gate and records no receipt', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const profile = ciFirstProfile(10);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  assert.equal(runGate({ ...f.options, profile, runner: () => ({ status: 1 }) }), 1);
  assert.equal(existsSync(join(plan.cache, `${plan.key}.json`)), false);
  assert.throws(() => runGate({ ...f.options, profile, verify: true }), /No valid/);
});

test('HS2-NP5T0A reports runtime-deferred browser evidence without changing the plan', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('clients/web/playwright.config.ts', "export default defineConfig({ use: { browserName: 'chromium' } });");
  f.put('clients/web/package.json', JSON.stringify({ scripts: { 'test:fixtures': 'node build.mjs' } }));
  for (const name of ['ci', 'platforms']) f.put(`.github/workflows/${name}.yml`, 'jobs: {}\n');
  f.git('add', 'clients/web/playwright.config.ts', 'clients/web/package.json', '.github');
  f.git('commit', '--quiet', '-m', 'synthetic browser configuration');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const spec = 'tests/owned-browser-flow.spec.ts';
  f.put(`clients/web/${spec}`, "test('checks the owned browser flow', async () => {});\n");
  f.git('add', `clients/web/${spec}`);
  f.git('commit', '--quiet', '-m', 'synthetic browser flow');
  const profile = ciFirstProfile();
  const preparePlan = () => prepare(f.repo, undefined, false, f.options.versions, { profile });
  const plan = preparePlan();
  const browser = plan.checks.find((stage) => stage.command.includes(spec));
  assert.ok(browser);
  assert.ok(plan.browserCoverage.local.stages.some((stage) => stage.command === browser.command));

  let time = 0;
  const lines = [];
  const run = (runner, clock) => runGate({ ...f.options, profile, runner, clock, log: (line) => lines.push(line) });
  const receiptPath = (planned) => join(planned.cache, `${planned.key}.json`);
  const readReceipt = (planned) => JSON.parse(readFileSync(receiptPath(planned), 'utf8'));
  assert.equal(
    run((stage) => {
      assert.ok(!stage.command.includes(spec), 'the browser must remain unstarted');
      if (stage.command === 'npm run test:fixtures') time = 60_001;
      return { status: 0 };
    }, () => time),
    0,
  );
  const first = readReceipt(plan);
  assert.deepEqual(first.browserCoverage.local, { stages: [], summary: 'no Playwright tests' });
  assert.ok(first.browserCoverage.deferred.stages.some((stage) => stage.command === browser.command));
  assert.ok(first.bestEffort.runtimeDeferred.includes(`clients/web::${browser.command}`));
  assert.ok(lines.includes('Browser engines run locally: no Playwright tests'));
  assert.match(lines.find((line) => line.startsWith('Browser engines deferred to CI:')), /owned-browser-flow/);

  const nextPlan = preparePlan();
  const restartedStages = [];
  lines.length = 0;
  assert.equal(
    run((stage) => {
      restartedStages.push(stage.command);
      return { status: 0 };
    }, () => 0),
    0,
  );
  assert.ok(!restartedStages.includes('npm run test:fixtures'), 'the completed fixture should be reused');
  assert.ok(restartedStages.some((command) => command.includes(spec)));
  const next = readReceipt(nextPlan);
  assert.ok(next.browserCoverage.local.stages.some((stage) => stage.command === browser.command));
  assert.ok(!next.browserCoverage.deferred.stages.some((stage) => stage.command === browser.command));
  assert.match(lines.find((line) => line.startsWith('Browser engines run locally:')), /owned-browser-flow/);
});

test('HS2-FXY4M2 browser stages rank changed specs, named regressions, exercised and heuristic cases', ROOT_TEST_OPTIONS, () => {
  const changedSpec = 'clients/web/tests/drawer-tab-order.spec.ts';
  const stages = browserStages(
    [changedSpec, 'clients/web/src/components/app-shell.css', 'clients/web/src/terminal-view.ts'],
    false,
    [],
    { [changedSpec]: ['closes a range'] },
    { files: ['tests/ticket-reader-stack.spec.ts'], demoTitles: ['opens the demo'], reasons: [] },
  );
  const byFile = (file) => stages.find((stage) => stage.browser?.file === file);
  assert.deepEqual(byFile('tests/drawer-tab-order.spec.ts').browser.alternatives, [
    { pattern: 'closes a range', rank: BROWSER_RANK.changed },
  ]);
  assert.deepEqual(byFile('tests/mobile-layout.spec.ts').browser.alternatives.map((entry) => entry.rank), [
    BROWSER_RANK.regression,
    BROWSER_RANK.regression,
  ]);
  assert.equal(byFile('tests/ux-demo.spec.ts').browser.alternatives[0].rank, BROWSER_RANK.exercised);
  const provider = byFile('tests/providers.spec.ts');
  assert.equal(
    provider.command,
    `npx playwright test tests/providers.spec.ts --grep '${provider.browser.alternatives.map((entry) => entry.pattern).join('|')}'`,
    'the grep alternatives reproduce the unchanged provider command',
  );
  const whole = stages.find((stage) => stage.browser?.files);
  assert.deepEqual(whole.browser.files, [
    { file: 'tests/contracts.spec.ts', rank: BROWSER_RANK.baseline },
    { file: 'tests/shell-composition.spec.ts', rank: BROWSER_RANK.baseline },
    { file: 'tests/terminal-feedback.spec.ts', rank: BROWSER_RANK.heuristic },
    { file: 'tests/ticket-reader-stack.spec.ts', rank: BROWSER_RANK.exercised },
  ]);
  // A changed spec without identified titles, and a contract change, raise their file ranks.
  const ranks = (changes) => browserStages(changes, false).find((stage) => stage.browser?.files).browser.files;
  assert.deepEqual(ranks(['clients/web/tests/new-flow.spec.ts']).find((entry) => entry.file.includes('new-flow')), {
    file: 'tests/new-flow.spec.ts',
    rank: BROWSER_RANK.changed,
  });
  assert.deepEqual(ranks(['docs/contracts/v1/openapi.yaml']), [
    { file: 'tests/contracts.spec.ts', rank: BROWSER_RANK.regression },
  ]);
});

test('HS2-FXY4M2 CI First caps browser files after the floor and names the deferrals in log and receipt', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put('clients/web/tests/example.spec.ts', "import { test } from '@playwright/test';\ntest('example', async () => {});\n");
  f.put('clients/web/src/terminal-view.ts', 'export const terminal = 1;\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'synthetic spec and terminal change');
  // Synthetic per-file timings: contracts fits the one-minute budget; the rest do not.
  writeFileSync(
    join(f.repo, '.git', 'hotsheet-gate-timings.json'),
    JSON.stringify({
      version: 1,
      stages: {},
      files: {
        [playwrightWholeFileKey('contracts.spec.ts')]: [{ ms: 30_000, host: 'local' }],
        [playwrightWholeFileKey('shell-composition.spec.ts')]: [{ ms: 30_000, host: 'local' }],
        [playwrightWholeFileKey('terminal-feedback.spec.ts')]: [{ ms: 200_000, host: 'local' }],
      },
      imports: {},
      attempts: [],
    }),
  );
  const profile = ciFirstProfile(1);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const browser = plan.checks.filter((stage) => stage.command.startsWith('npx playwright test '));
  assert.deepEqual(
    browser.map((stage) => [stage.command, stage.budgetReason]),
    [
      ["npx playwright test 'tests/example.spec.ts'", 'HS2-FXY4M2: changed spec tests always run first'],
      ["npx playwright test 'tests/contracts.spec.ts'", 'HS2-FXY4M2: browser cases within the best-effort budget'],
    ],
  );
  const deferredBrowser = plan.deferred.filter((stage) => stage.command.startsWith('npx playwright test '));
  assert.deepEqual(
    deferredBrowser.map((stage) => stage.command),
    ["npx playwright test 'tests/shell-composition.spec.ts' 'tests/terminal-feedback.spec.ts'"],
  );
  assert.deepEqual(plan.browserBudget.deferredCases, ['tests/shell-composition.spec.ts', 'tests/terminal-feedback.spec.ts']);

  const lines = [];
  assert.equal(runGate({ ...f.options, profile, runner: () => ({ status: 0 }), clock: () => 0, log: (line) => lines.push(line) }), 0);
  const log = lines.join('\n');
  assert.match(log, /Browser cases \(HS2-FXY4M2\): 1 changed-spec, 0 changed-module and 1 budgeted case\(s\) planned/);
  assert.match(log, /2 deferred to CI:\n {2}tests\/shell-composition\.spec\.ts\n {2}tests\/terminal-feedback\.spec\.ts/);
  const receipt = JSON.parse(readFileSync(join(plan.cache, `${plan.key}.json`), 'utf8'));
  assert.ok(receipt.deferred.includes(deferredBrowser[0].command));
  assert.deepEqual(receipt.bestEffort.browser.deferredCases, plan.browserBudget.deferredCases);
  assert.equal(
    browserBudgetLine({
      mandatory: 0,
      kept: 1,
      selected: 2,
      deferred: 0,
      plannedMs: 10,
      remainingMs: -5,
      keptOverBudgetMs: 10,
      keptOverBudgetCases: ['tests/x.spec.ts --grep one'],
      deferredCases: [],
    }),
    'Browser cases (HS2-FXY4M2): 0 changed-spec, 1 changed-module and 2 budgeted case(s) planned in 10ms of the 0ms left after the floor; 1 kept over budget by 10ms:\n  tests/x.spec.ts --grep one; 0 deferred to CI',
  );
});

test('HS2-5XX64Y a hookless startup change selects the provider cases bound to it', ROOT_TEST_OPTIONS, () => {
  const sources = new Map([
    [web('src/features/project-lifecycle.ts'), 'export const reveal = () => undefined;\n'],
    [web('src/app/runtime.tsx'), "import { reveal } from '../features/project-lifecycle';\n"],
  ]);
  const specs = new Map([
    [
      web('tests/providers.spec.ts'),
      [
        "test('keeps the selection while it opens (HS2-CN0CS7, HS2-A3J61P)', async () => {});",
        'test(',
        "  'a wrapped startup title (HS2-CN0CS7)',",
        '  async () => {},',
        ');',
        "test('an unrelated case', async () => {});",
      ].join('\n'),
    ],
  ]);
  for (const path of ['src/features/project-lifecycle.ts', 'src/app/runtime.tsx']) {
    const index = exerciseIndex([web(path)], { sources, specs });
    assert.deepEqual(index.providerTitles, [
      'a wrapped startup title (HS2-CN0CS7)',
      'keeps the selection while it opens (HS2-CN0CS7, HS2-A3J61P)',
    ]);
    assert.equal(index.providerWhole, false);
    assert.ok(index.reasons.some((reason) => reason.startsWith('HS2-5XX64Y')));
  }
  // An unbound hookless module still selects nothing.
  assert.deepEqual(exerciseIndex([web('src/other.ts')], { sources, specs }).providerTitles, []);
  // A marker that no longer resolves runs the whole spec rather than nothing.
  const renamed = new Map([[web('tests/providers.spec.ts'), "test('an unrelated case', async () => {});"]]);
  const fallback = exerciseIndex([web('src/app/runtime.tsx')], { sources, specs: renamed });
  assert.deepEqual(fallback.files, ['tests/providers.spec.ts']);
});

test('HS2-5XX64Y the HS2-A3J61P change selects the HS2-CN0CS7 startup case in the real repo', ROOT_TEST_OPTIONS, () => {
  for (const path of ['src/app/runtime.tsx', 'src/features/project-lifecycle.ts', 'src/remote-tab-reveal.ts']) {
    const index = exerciseIndexForRepo(repoRoot, [web(path)]);
    assert.ok(
      index.providerTitles.some((title) => title.includes('HS2-CN0CS7')),
      `${path} selects the HS2-CN0CS7 provider case`,
    );
  }
});

test('HS2-5XX64Y every lifecycle binding names real paths and markers that resolve in its spec', ROOT_TEST_OPTIONS, () => {
  for (const binding of LIFECYCLE_BINDINGS) {
    for (const path of binding.paths) assert.ok(existsSync(join(repoRoot, path)), `${path} exists`);
    const spec = readFileSync(join(repoRoot, 'clients/web', binding.spec), 'utf8');
    for (const marker of binding.markers)
      assert.ok(markedTitles(spec, marker).length > 0, `${marker} names a test in ${binding.spec}`);
  }
});

test('HS2-N6QQYX browser witnesses never select a quarantined title Playwright grep-inverts', ROOT_TEST_OPTIONS, () => {
  const quarantined = 'keeps primary 138-ticket interactions within the painted UI budget @quarantine HS2-WGZMQE';
  const exercised = { specs: [], providerTitles: [quarantined, 'records a launch'] };
  const stages = browserStages(['clients/web/src/state.ts'], false, [quarantined], {}, exercised, true);
  const commands = stages.map((stage) => stage.command).join('\n');
  assert.ok(!commands.includes('@quarantine'), commands);
  assert.ok(commands.includes('records a launch'), commands);
  const onlyQuarantined = { specs: [], providerTitles: [quarantined] };
  const only = browserStages(['clients/web/src/state.ts'], false, [quarantined], {}, onlyQuarantined, true);
  assert.ok(!only.map((stage) => stage.command).join('\n').includes('@quarantine'));
});

// HS2-H03GBF: the 2026-12-10 escape, reproduced end to end. A changed root tooling test reads a tracked
// repository file that scripts/root-test-fixtures.json does not declare. Under CI First the budget is
// spent before any suite starts, so the whole tooling stage is deferred to CI, yet the gate still fails
// locally: the changed test runs under the real read-tracking preload with the static checks.
test('HS2-H03GBF a changed root test with an undeclared read fails locally under the CI First budget', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  for (const path of ['scripts/root-test-reads.mjs', 'scripts/root-test-reads-preload.mjs', 'clients/web/scripts/repository-env.mjs'])
    f.put(path, readFileSync(new URL(`../${path}`, import.meta.url), 'utf8'));
  f.put('scripts/root-test-fixtures.json', '{\n  "version": 1,\n  "directories": {},\n  "fixtures": {}\n}\n');
  f.put('docs/synthetic-fixture.md', 'Synthetic fixture the test reads.\n');
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'synthetic read tracking');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const changed = 'scripts/platform-matrix.test.mjs';
  f.put(
    changed,
    "import { readFileSync } from 'node:fs';\nimport test from 'node:test';\n" +
      "test('reads an undeclared fixture', () => { readFileSync(new URL('../docs/synthetic-fixture.md', import.meta.url)); });\n",
  );
  f.git('add', changed);
  f.git('commit', '--quiet', '-m', 'synthetic root test change');

  const profile = ciFirstProfile(1, ['tier:T1']);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const floor = 'node --test --import ./scripts/root-test-reads-preload.mjs scripts/platform-matrix.test.mjs';
  const tooling = plan.checks.find((stage) => stage.group === 'tooling');
  assert.equal(plan.mode, 'full', 'a root script change keeps the full fallback');
  assert.ok(tooling, 'the whole tooling stage is still planned');
  const index = plan.checks.findIndex((stage) => stage.command === floor);
  assert.ok(index >= 0, plan.checks.map((stage) => stage.command).join('\n'));
  assert.ok(staticCheckStage(plan.checks[index]), 'the clock never defers it');
  assert.ok(index < plan.checks.indexOf(tooling), 'it runs before the deferrable tooling stage');

  // The run itself: every stage "takes" ten minutes, so the one-minute budget is spent by the first
  // stage and every suite, the whole tooling stage included, is deferred. Only the floor really runs.
  const env = { ...withoutGitRepositoryEnv(process.env) };
  // This file's own test runner and read recorder must not leak into the stage's processes.
  for (const name of ['NODE_TEST_CONTEXT', 'HOTSHEET_ROOT_TEST_FILE', 'HOTSHEET_ROOT_TEST_READS_LOG', 'HOTSHEET_ROOT_TEST_READS_RECORD', 'NODE_OPTIONS'])
    delete env[name];
  let now = 0;
  const ran = [];
  let stderr = '';
  const runner = (stage) => {
    ran.push(stage.command);
    now += 600_000;
    if (stage.command !== floor) return { status: 0 };
    const result = spawnSync('sh', ['-c', stage.command], { cwd: join(f.repo, stage.cwd), env, encoding: 'utf8' });
    stderr += `${result.stdout}${result.stderr}`;
    return { status: result.status };
  };
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 1, 'the undeclared read fails the gate');
  assert.ok(ran.includes(floor));
  assert.ok(!ran.includes(tooling.command), 'the whole tooling stage was deferred, as in the escape');
  assert.match(stderr, /HS2-WC74CR: scripts\/platform-matrix\.test\.mjs read repository files? that/);
  assert.match(stderr, /docs\/synthetic-fixture\.md/);

  // Declaring the read passes the same floor.
  f.put(
    'scripts/root-test-fixtures.json',
    '{\n  "version": 1,\n  "directories": {},\n  "fixtures": {\n' +
      '    "clients/web/scripts/repository-env.mjs": ["platform-matrix"],\n' +
      '    "docs/synthetic-fixture.md": ["platform-matrix"]\n  }\n}\n',
  );
  f.git('add', 'scripts/root-test-fixtures.json');
  f.git('commit', '--quiet', '-m', 'declare the fixture');
  now = 0;
  ran.length = 0;
  stderr = '';
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 0, stderr);
  assert.ok(ran.includes(floor));
});

// HS2-FR24AC: the 2026-12-10 web escape, reproduced in a synthetic repository. A spec gains an
// uncommented sub-budget action cap (HS2-4DCFMG). Under CI First the budget is spent before any suite
// starts, so `npm run test:unit` is deferred to CI, yet the gate still fails locally: the policy tests
// the spec change reaches run with the static checks. The runner stands in for Vitest with the
// policy's own rule, a cap under the 60 s budget without its reason comment.
test('HS2-FR24AC a spec with an uncommented sub-budget cap fails locally under the CI First budget', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  f.put(
    'clients/web/src/playwright-config.test.ts',
    "import { readdirSync } from 'node:fs';\nreaddirSync(new URL('../tests/', import.meta.url));\n",
  );
  f.put('clients/web/src/eslint-policy.test.ts', "readFileSync(new URL('../tests/synthetic.spec.ts', import.meta.url));\n");
  f.put('clients/web/tests/synthetic.spec.ts', "await page.click('#a');\n");
  f.git('add', '.');
  f.git('commit', '--quiet', '-m', 'synthetic web policy tests');
  f.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
  const spec = 'clients/web/tests/synthetic.spec.ts';
  f.put(spec, "await page.getByRole('button').click({ timeout: 2_000 });\n");
  f.git('add', spec);
  f.git('commit', '--quiet', '-m', 'synthetic spec change');

  const profile = ciFirstProfile(1, ['tier:T1']);
  const plan = prepare(f.repo, undefined, false, f.options.versions, { profile });
  const floor =
    'npx vitest run --project eslint-policy --project unit src/eslint-policy.test.ts src/playwright-config.test.ts';
  const index = plan.checks.findIndex((stage) => stage.command === floor);
  assert.ok(index >= 0, plan.checks.map((stage) => stage.command).join('\n'));
  assert.ok(staticCheckStage(plan.checks[index]), 'the clock never defers it');
  const unit = plan.checks.findIndex((stage) => stage.command.includes('npm run test:unit'));
  assert.ok(unit < 0 || index < unit, 'it runs before the deferrable web unit suite');

  // Every stage "takes" ten minutes, so the one-minute budget is spent by the first stage and every
  // suite is deferred. Only the floor's verdict matters.
  const capped = () => /\btimeout\s*:\s*2_000\b/u.test(readFileSync(join(f.repo, spec), 'utf8'));
  let now = 0;
  const ran = [];
  const runner = (stage) => {
    ran.push(stage.command);
    now += 600_000;
    return { status: stage.command === floor && capped() ? 1 : 0 };
  };
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 1, 'the uncommented cap fails the gate');
  assert.ok(ran.includes(floor));
  assert.ok(!ran.some((command) => command.includes('npm run test:unit')), 'the web unit suite was deferred, as in the escape');

  // Naming the cap's reason passes the same floor.
  f.put(spec, "// Sub-budget action cap (HS2-4DCFMG): bounds one retry.\nawait page.getByRole('button').click({ timeout: 2_001 });\n");
  f.git('add', spec);
  f.git('commit', '--quiet', '-m', 'name the cap');
  now = 0;
  ran.length = 0;
  assert.equal(runGate({ ...f.options, profile, runner, clock: () => now }), 0);
  assert.ok(ran.includes(floor));
});
