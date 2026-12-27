import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  copyFileSync,
  existsSync,
  linkSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  BROWSER_SHARDS,
  browserShards,
  CORE_TARGETS,
  MACOS_BROWSER_MAX_PARALLEL,
  planOutputs,
  selectTargets,
  TAURI_TARGETS,
} from './platform-matrix.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const workflow = readFileSync(new URL('../.github/workflows/platforms.yml', import.meta.url), 'utf8');
const gasPreprocessor = readFileSync(new URL('./install-windows-arm64-gas-preprocessor.ps1', import.meta.url), 'utf8');
const awsLcCompiler = readFileSync(new URL('./configure-windows-arm64-aws-lc.ps1', import.meta.url), 'utf8');
const dav1dPort = (file) => readFileSync(new URL(`../.github/vcpkg-ports/dav1d/${file}`, import.meta.url), 'utf8');
const ids = (entries) => entries.map(({ target }) => target);
const avifAction = '.github/actions/install-linux-avif-build-dependencies';
const avifStep = `uses: ./${avifAction}`;
const aptRetry = 'bash .github/scripts/apt-install-retry.sh';
const platformsPlaywrightAction = '.github/actions/install-platforms-playwright';
const platformsPlaywrightStep = `uses: ./${platformsPlaywrightAction}`;

test('HS2-31RGRK covers the maintainer platform set with stable target ids and runners', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(
    CORE_TARGETS.map(({ target, runner }) => [target, runner]),
    [
      ['linux-x86_64', 'ubuntu-latest'],
      ['linux-arm64', 'ubuntu-24.04-arm'],
      ['windows-x86_64', 'windows-latest'],
      ['windows-arm64', 'windows-11-arm'],
      ['macos-arm64', 'macos-latest'],
    ],
  );
  assert.deepEqual(
    ids(TAURI_TARGETS),
    ids(CORE_TARGETS).map((id) => `tauri-${id}`),
  );
  for (const entry of CORE_TARGETS.filter(({ os }) => os === 'windows'))
    assert.equal(entry.vcpkg_triplet, `${entry.arch === 'arm64' ? 'arm64' : 'x64'}-windows-static-md`);
  for (const entry of TAURI_TARGETS)
    assert.equal(entry.bundle_args, entry.os === 'macos' ? '--bundles app' : '--no-bundle');
});

test('HS2-31RGRK selects all, groups, and single targets, and rejects unknown ids', ROOT_TEST_OPTIONS, () => {
  const all = selectTargets('all');
  assert.equal(all.core.length, 5);
  assert.equal(all.tauri.length, 5);
  assert.deepEqual(selectTargets(''), all, 'a scheduled run has no input and selects everything');
  assert.deepEqual(selectTargets(undefined), all);
  assert.deepEqual(selectTargets('core').tauri, []);
  assert.deepEqual(ids(selectTargets('tauri').tauri), ids(TAURI_TARGETS));
  assert.deepEqual(selectTargets('tauri').core, []);
  const some = selectTargets(' windows-arm64, tauri-macos-arm64 windows-arm64 ');
  assert.deepEqual(ids(some.core), ['windows-arm64']);
  assert.deepEqual(ids(some.tauri), ['tauri-macos-arm64']);
  assert.throws(() => selectTargets('linux-x86_64,solaris'), /Unknown platform target "solaris"/);
});

test('HS2-31RGRK never emits an empty matrix', ROOT_TEST_OPTIONS, () => {
  const lines = planOutputs('linux-arm64');
  assert.ok(lines.includes('has_core=true'));
  assert.ok(lines.includes('has_tauri=false'));
  assert.ok(lines.includes(`tauri=${JSON.stringify({ include: [] })}`));
  assert.match(workflow, /if: needs\.plan\.outputs\.has_core == 'true'/);
  assert.match(workflow, /if: needs\.plan\.outputs\.has_tauri == 'true'/);
});

test('HS2-6CVSWX plans duration-balanced browser shards for every selected core target', ROOT_TEST_OPTIONS, () => {
  assert.ok(BROWSER_SHARDS >= 4, 'two workers ran past 180 minutes; each shard needs a fraction of the suite');
  const core = selectTargets('core').core;
  const shards = browserShards(core);
  assert.equal(shards.length, core.length * BROWSER_SHARDS);
  for (const entry of core) {
    const own = shards.filter((shard) => shard.target === entry.target);
    assert.deepEqual(
      own.map((shard) => shard.shard),
      Array.from({ length: BROWSER_SHARDS }, (_, index) => index + 1),
    );
    for (const shard of own) {
      assert.equal(shard.total, BROWSER_SHARDS);
      assert.equal(shard.runner, entry.runner, 'a shard runs on its own platform');
      assert.equal(shard.os, entry.os);
      assert.equal(shard.test_wrapper, entry.test_wrapper);
    }
  }
  const lines = planOutputs('macos-arm64');
  assert.ok(
    lines.includes(`browsers_macos=${JSON.stringify({ include: browserShards(selectTargets('macos-arm64').core) })}`),
  );
  assert.ok(lines.includes(`browser_shards=${BROWSER_SHARDS}`));
  assert.ok(planOutputs('tauri').includes(`browsers=${JSON.stringify({ include: [] })}`));
});

test('HS2-1G56ZD runs macOS browser shards at most two at a time with the same steps', ROOT_TEST_OPTIONS, () => {
  // The plan splits shards by OS; an OS group that is not selected is skipped, never an empty matrix.
  const outputs = (selection) => Object.fromEntries(planOutputs(selection).map((line) => line.split(/=(.*)/su, 2)));
  const all = outputs('all');
  const shards = (key) => JSON.parse(all[key]).include;
  assert.deepEqual(
    [...shards('browsers'), ...shards('browsers_macos')].toSorted((a, b) =>
      `${a.target}/${a.shard}`.localeCompare(`${b.target}/${b.shard}`),
    ),
    browserShards(selectTargets('all').core).toSorted((a, b) =>
      `${a.target}/${a.shard}`.localeCompare(`${b.target}/${b.shard}`),
    ),
    'every shard is planned exactly once',
  );
  assert.ok(shards('browsers').length > 0 && shards('browsers').every(({ os }) => os !== 'macos'));
  assert.ok(shards('browsers_macos').length > 0 && shards('browsers_macos').every(({ os }) => os === 'macos'));
  assert.equal(all.has_browsers, 'true');
  assert.equal(all.has_browsers_macos, 'true');
  assert.equal(outputs('macos-arm64').has_browsers, 'false');
  assert.equal(outputs('linux-x86_64').has_browsers_macos, 'false');

  const section = (from, to) => workflow.slice(workflow.indexOf(`\n  ${from}:`), workflow.indexOf(`\n  ${to}:`));
  const linux = section('browsers', 'browsers-macos'),
    macos = section('browsers-macos', 'browser-report');
  assert.match(workflow, /has_browsers: \$\{\{ steps\.plan\.outputs\.has_browsers \}\}/);
  assert.match(workflow, /browsers_macos: \$\{\{ steps\.plan\.outputs\.browsers_macos \}\}/);
  assert.match(workflow, /has_browsers_macos: \$\{\{ steps\.plan\.outputs\.has_browsers_macos \}\}/);
  assert.match(linux, /if: \$\{\{ !cancelled\(\) && needs\.plan\.outputs\.has_browsers == 'true' \}\}/);
  assert.doesNotMatch(linux, /max-parallel/, 'Linux and Windows shards stay fully parallel');
  assert.match(linux, /\n {4}steps: &browser-shard-steps\n/);
  assert.match(macos, /needs: \[plan, core\]/);
  assert.match(macos, /if: \$\{\{ !cancelled\(\) && needs\.plan\.outputs\.has_browsers_macos == 'true' \}\}/);
  assert.match(macos, /matrix: \$\{\{ fromJSON\(needs\.plan\.outputs\.browsers_macos\) \}\}/);
  assert.match(macos, /runs-on: \$\{\{ matrix\.runner \}\}/);
  assert.match(macos, /fail-fast: false/);
  assert.equal(Number(/\n {6}max-parallel: (\d+)\n/u.exec(macos)?.[1]), MACOS_BROWSER_MAX_PARALLEL);
  assert.ok(MACOS_BROWSER_MAX_PARALLEL >= 1 && MACOS_BROWSER_MAX_PARALLEL < BROWSER_SHARDS);
  assert.match(macos, /\n {4}steps: \*browser-shard-steps\n/, 'the macOS shards alias the one step list');
  // Same display names, so platform-failure-report.mjs and release-platform-gate.mjs still match.
  for (const job of [linux, macos])
    assert.match(
      job,
      /\n {4}name: \$\{\{ matrix\.target \}\} browsers \(shard \$\{\{ matrix\.shard \}\}\/\$\{\{ matrix\.total \}\}\)\n/,
    );
  assert.match(workflow, /needs: \[plan, intel-gpu, core, browsers, browsers-macos, browser-report, tauri\]/);
});

test(
  'HS2-JMPW92 keeps the creds-gated live tier local-only, with no workflow or live secrets',
  ROOT_TEST_OPTIONS,
  () => {
    // The maintainer chose local-only live tests for the beta: `op run --env-file=.env --` (docs/12).
    assert.equal(existsSync(new URL('../.github/workflows/live.yml', import.meta.url)), false);
    for (const name of ['platforms.yml', 'ci.yml', 'ci-quick.yml', 'release.yml']) {
      const text = readFileSync(new URL(`../.github/workflows/${name}`, import.meta.url), 'utf8');
      assert.doesNotMatch(
        text,
        /HOTSHEET_(?:GITHUB|GITLAB|JIRA)_LIVE_|HOTSHEET_LIVE_RUNNER|HOTSHEET_(?:CODEX|CLAUDE)_LIVE\b/,
        name,
      );
      assert.doesNotMatch(text, /--run-ignored/, name);
    }
  },
);

test('HS2-SX2YWN installs each package from its own directory so npm keeps the runner cache', ROOT_TEST_OPTIONS, () => {
  // A CLI --prefix also moves npm's global npmrc, which holds C:\npm\cache on hosted Windows.
  const workflows = ['platforms.yml', 'ci.yml', 'ci-quick.yml', 'release.yml'].map((name) =>
    readFileSync(new URL(`../.github/workflows/${name}`, import.meta.url), 'utf8'),
  );
  for (const text of workflows) assert.doesNotMatch(text, /npm (ci|install)\b[^\n]*--prefix/);
  const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  browsers:'));
  const tauri = workflow.slice(workflow.indexOf('\n  tauri:'), workflow.indexOf('\n  failure-tickets:'));
  for (const job of [core, tauri]) {
    assert.match(job, /\n {10}\(cd migrator && npm ci\)\n/);
    assert.match(job, /\n {10}\(cd clients\/web && npm ci\)\n/);
  }
});

test('HS2-CWP7G0 runs real screen saver hosting only on macOS ARM64 Core', ROOT_TEST_OPTIONS, () => {
  const name = 'Check native screen saver hosting (macOS)';
  const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  browsers:'));
  const dependencies = core.indexOf('(cd clients/web && npm ci)');
  const begin = core.indexOf(`\n      - name: ${name}\n`);
  assert.ok(dependencies >= 0 && begin > dependencies);
  const step = core.slice(begin, core.indexOf('\n      - name:', begin + 1));
  assert.match(step, /!cancelled\(\) && steps\.ready\.outcome == 'success' && matrix\.target == 'macos-arm64'/);
  assert.match(step, /run: bash clients\/macos-screensaver\/check\.sh --build-web\s*$/);
  assert.equal(workflow.split(name).length, 2);
});

test('HS2-6CVSWX runs the platform browser suite in shards and merges one report per target', ROOT_TEST_OPTIONS, () => {
  const section = (from, to) => workflow.slice(workflow.indexOf(`\n  ${from}:`), workflow.indexOf(`\n  ${to}:`));
  const core = section('core', 'browsers'),
    browsers = section('browsers', 'browser-report'),
    report = section('browser-report', 'tauri');
  assert.match(workflow, /browsers: \$\{\{ steps\.plan\.outputs\.browsers \}\}/);
  assert.match(workflow, /browser_shards: \$\{\{ steps\.plan\.outputs\.browser_shards \}\}/);

  // Core builds the fixture binaries once and hands all five over with their executable bits.
  assert.match(
    core,
    /for name in hotsheet-cli hotsheet-migrate hotsheet-server hotsheet-terminal-broker hs-fake-agent; do/,
  );
  assert.match(core, /if \[ "\$\{#files\[@\]\}" -ne 5 \]/);
  assert.match(core, /tar -cf - "\$\{files\[@\]\}" > "\$RUNNER_TEMP\/browser-fixtures\.tar"/);
  assert.match(core, /if: \$\{\{ !cancelled\(\) && steps\.fixtures\.outcome == 'success' \}\}/);

  // Each shard: its own platform runner, the core job's binaries, the duration plan and a blob report.
  assert.match(browsers, /needs: \[plan, core\]/);
  assert.match(browsers, /matrix: \$\{\{ fromJSON\(needs\.plan\.outputs\.browsers\) \}\}/);
  assert.match(browsers, /runs-on: \$\{\{ matrix\.runner \}\}/);
  assert.match(browsers, /fail-fast: false/);
  assert.match(browsers, /name: platform-browser-fixtures-\$\{\{ matrix\.target \}\}/);
  assert.match(browsers, /tar -xf - < "\$RUNNER_TEMP\/browser-fixtures\/browser-fixtures\.tar"/);
  assert.match(browsers, /--total \$\{\{ matrix\.total \}\} --shard \$\{\{ matrix\.shard \}\}/);
  assert.match(browsers, /PLAYWRIGHT_BLOB_OUTPUT_NAME: report-\$\{\{ matrix\.shard \}\}\.zip/);
  assert.match(browsers, /HOTSHEET_PLAYWRIGHT_RETRIES: '2'/);
  assert.match(browsers, /name: platform-blob-\$\{\{ matrix\.target \}\}-\$\{\{ matrix\.shard \}\}/);
  const run = browsers.split('\n').find((line) => line.includes('${{ matrix.test_wrapper }} npx playwright test "'));
  assert.ok(run, 'Linux shards keep the Secret Service wrapper');
  assert.match(run, /--reporter=dot,blob$/);
  assert.ok(run.includes('"${witness[@]}"'), 'macOS adds the diagnostic wrapper to the single existing command');
  assert.equal(browsers.split('\n').filter((line) => line.includes('npx playwright test "')).length, 1);
  const step = browsers.slice(browsers.indexOf('- name: Run shard'));
  const minutes = Number(/timeout-minutes: (\d+)/.exec(step)?.[1]);
  const job = Number(/\n    timeout-minutes: (\d+)/.exec(browsers)?.[1]);
  assert.ok(minutes >= 90 && minutes < job, `a shard step bound (${minutes}) sits inside its job bound (${job})`);

  // One merged report per target: every shard required, then the retry and engine reports.
  assert.match(report, /needs: \[plan, browsers, browsers-macos\]/);
  assert.match(report, /matrix: \$\{\{ fromJSON\(needs\.plan\.outputs\.core\) \}\}/);
  assert.match(report, /pattern: platform-blob-\$\{\{ matrix\.target \}\}-\*/);
  assert.match(report, /mv "\$dir" "playwright-blob-\$\{dir##\*-\}"/);
  assert.match(
    report,
    /verify-playwright-shards\.mjs clients\/web\/all-blob-reports clients\/web\/verified-blob-reports \$\{\{ needs\.plan\.outputs\.browser_shards \}\}/,
  );
  assert.match(report, /PLAYWRIGHT_JSON_OUTPUT_NAME: playwright-report\.json/);
  assert.match(report, /npx playwright merge-reports --reporter=json,junit,list \.\/verified-blob-reports/);
  const order = [
    'verify-playwright-shards.mjs',
    'merge-reports',
    'playwright-retries.mjs playwright-report.json',
    'browser-engines.mjs --report playwright-report.json',
  ].map((needle) => report.indexOf(needle));
  assert.ok(
    order.every((index) => index > 0),
    'every report step is present',
  );
  assert.deepEqual(
    order,
    order.toSorted((a, b) => a - b),
  );
});

test('HS2-F1T0F3 packages each native browser fixture name once', ROOT_TEST_OPTIONS, (t) => {
  const block = workflow
    .split('      - name: Package the browser fixture binaries\n')[1]
    .split('      - name: Upload the browser fixture binaries')[0];
  assert.match(block, /FIXTURE_OS: \$\{\{ matrix\.os \}\}/u);
  if (process.platform === 'win32') return;

  const script = block
    .split('        run: |\n')[1]
    .trimEnd()
    .split('\n')
    .map((line) => line.slice(10))
    .join('\n');
  const unpack = /\n {6}- name: Unpack the browser fixture binaries\n {8}run: (.+)\n/u.exec(workflow)?.[1];
  assert.ok(unpack, 'the browsers job unpacks the fixture archive');
  const root = mkdtempSync(join(tmpdir(), 'hotsheet-platform-fixture-archive-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const names = ['hotsheet-cli', 'hotsheet-migrate', 'hotsheet-server', 'hotsheet-terminal-broker', 'hs-fake-agent'];
  const cases = [
    { name: 'windows with both names', os: 'windows', suffix: '.exe', missing: false },
    { name: 'linux native', os: 'linux', suffix: '', missing: false },
    { name: 'macos native', os: 'macos', suffix: '', missing: false },
    { name: 'windows missing exe', os: 'windows', suffix: '.exe', missing: true },
    { name: 'linux missing bare name', os: 'linux', suffix: '', missing: true },
  ];
  for (const { name, os, suffix, missing } of cases) {
    const worktree = join(root, name);
    const target = join(worktree, 'target/debug');
    // HS2-HKWEB1: a relative `D:` path is the host:path shape GNU tar refuses as an archive operand.
    const runner = 'D:runner temp';
    mkdirSync(target, { recursive: true });
    mkdirSync(join(worktree, runner));
    for (const tool of names) {
      for (const extension of ['', '.exe']) {
        if (missing && tool === 'hotsheet-server' && extension === suffix) continue;
        writeFileSync(join(target, tool + extension), tool + extension, { mode: 0o755 });
      }
    }
    const result = spawnSync('/bin/bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', script], {
      cwd: worktree,
      env: { PATH: process.env.PATH, RUNNER_TEMP: runner, FIXTURE_OS: os },
      encoding: 'utf8',
    });
    const archive = join(worktree, runner, 'browser-fixtures.tar');
    assert.equal(result.status, missing ? 1 : 0, `${name}\n${result.stdout}\n${result.stderr}`);
    if (missing) {
      assert.match(result.stdout, /Expected five fixture binaries, found 4:/u);
      assert.equal(existsSync(archive), false, name);
      continue;
    }

    const entries = execFileSync('tar', ['-tf', archive], { encoding: 'utf8' }).trim().split('\n');
    assert.deepEqual(
      entries,
      names.map((tool) => `target/debug/${tool}${suffix}`),
      name,
    );
    // The shard runs the workflow's own unpack step against the downloaded artifact directory.
    const extracted = join(worktree, 'browser shard');
    mkdirSync(join(extracted, runner, 'browser-fixtures'), { recursive: true });
    copyFileSync(archive, join(extracted, runner, 'browser-fixtures/browser-fixtures.tar'));
    const unpacked = spawnSync('/bin/bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', unpack], {
      cwd: extracted,
      env: { PATH: process.env.PATH, RUNNER_TEMP: runner },
      encoding: 'utf8',
    });
    assert.equal(unpacked.status, 0, `${name}\n${unpacked.stderr}`);
    for (const entry of entries) {
      const fixture = join(extracted, entry);
      assert.equal(statSync(fixture).mode & 0o100, 0o100, entry);
      assert.equal(readFileSync(fixture, 'utf8'), entry.slice('target/debug/'.length));
    }
  }
});

test('HS2-HKWEB1 never hands tar a runner path as its archive operand', ROOT_TEST_OPTIONS, () => {
  // Git Bash's GNU tar on Windows parses a `D:\a\_temp` archive operand as host `D` and exits 128.
  // Bash opens the archive instead, so every tar on every runner reads or writes it through stdio.
  const operands = [...workflow.matchAll(/\btar\s+(-[A-Za-z]*f[A-Za-z]*|--file(?:=|\s))\s*("?[^\s"]*"?)/gu)];
  assert.ok(operands.length >= 2, 'the package and unpack steps both run tar');
  for (const [line, , operand] of operands) assert.equal(operand, '-', `tar archive operand must be stdio: ${line}`);
});

test('HS2-TNV95E selects the focused Intel GPU job only by its explicit id', ROOT_TEST_OPTIONS, () => {
  for (const [selection, core, tauri] of [
    ['all', 5, 5],
    ['core', 5, 0],
    ['tauri', 0, 5],
    ['', 5, 5],
    [undefined, 5, 5],
  ]) {
    const planned = selectTargets(selection);
    assert.equal(planned.core.length, core, selection);
    assert.equal(planned.tauri.length, tauri, selection);
    assert.deepEqual(planned.intelGpu, [], selection);
    assert.ok(planOutputs(selection).includes('has_intel_gpu=false'), selection);
  }
  const intel = [{ target: 'macos-intel-gpu', runner: 'macos-26-intel' }];
  assert.deepEqual(selectTargets('macos-intel-gpu'), { core: [], tauri: [], intelGpu: intel });
  assert.deepEqual(selectTargets('all,macos-intel-gpu').intelGpu, intel);
  assert.ok(planOutputs('macos-intel-gpu').includes('has_intel_gpu=true'));
  assert.ok(planOutputs('macos-intel-gpu').includes(`intel_gpu=${JSON.stringify({ include: intel })}`));

  const job = workflow.slice(workflow.indexOf('\n  intel-gpu:'), workflow.indexOf('\n  core:'));
  assert.match(job, /if: needs\.plan\.outputs\.has_intel_gpu == 'true'/);
  assert.match(job, /test "\$\(uname -m\)" = x86_64/);
  assert.ok(job.includes('brew install dav1d meson ninja nasm pkgconf webp'));
  assert.ok(job.includes('webp_lib="$(brew --prefix webp)/lib"'));
  assert.ok(job.includes('export RUSTFLAGS="$RUSTFLAGS -L native=$webp_lib"'));
  assert.match(job, /--success-output immediate -E 'test\(hs2_tnv95e\)'/);
});

test('HS2-31RGRK keeps the platform workflow out of the per-commit CI gate', ROOT_TEST_OPTIONS, () => {
  assert.match(workflow, /^name: Platforms$/m, 'scripts/ci-gate.mjs counts only the CI workflow');
  const triggers = workflow.slice(workflow.indexOf('\non:'), workflow.indexOf('\npermissions:'));
  assert.match(triggers, /\n {2}schedule:/);
  assert.match(triggers, /\n {2}workflow_dispatch:/);
  assert.match(triggers, /\n {2}workflow_call:/);
  assert.doesNotMatch(triggers, /\n {2}(push|pull_request):/);
});

test('HS2-BCCF8J installs a verified gas-preprocessor for both native Windows arm64 jobs', ROOT_TEST_OPTIONS, () => {
  for (const job of [
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:')),
    workflow.slice(workflow.indexOf('\n  tauri:')),
  ]) {
    const install = job.indexOf('Install gas-preprocessor for MSVC ARM assembly (Windows arm64)');
    assert.ok(install > job.indexOf('Install the AVIF decoder for the native build (Windows)'));
    assert.ok(install < job.indexOf('Set up Node'));
    assert.match(job.slice(install, job.indexOf('Set up Node')), /matrix\.os == 'windows' && matrix\.arch == 'arm64'/);
    assert.match(
      job.slice(install, job.indexOf('Set up Node')),
      /run: \.\/scripts\/install-windows-arm64-gas-preprocessor\.ps1/,
    );
  }
  assert.match(gasPreprocessor, /d09971fad329d32df19f5bbafe88cf2f0ed04ed7/);
  assert.match(gasPreprocessor, /78ad06351ac8be513fb6e6291d9bb8f667899625c2649093e3b08f59fae950a2/);
  assert.match(gasPreprocessor, /Get-FileHash -Algorithm SHA256 -Path \$script/);
  assert.match(gasPreprocessor, /perl -c \$script/);
  assert.match(gasPreprocessor, /\$env:GITHUB_PATH/);
});

test('HS2-J2NV0Y retries only transient gas-preprocessor download failures, boundedly', ROOT_TEST_OPTIONS, () => {
  assert.equal(gasPreprocessor.match(/Invoke-WebRequest/g)?.length, 1, 'one download call, inside the retry loop');
  assert.match(gasPreprocessor, /\$maxAttempts = 5\n/);
  const loop = gasPreprocessor.slice(gasPreprocessor.indexOf('for ($attempt = 1;'), gasPreprocessor.indexOf('$digest ='));
  assert.match(loop, /Invoke-WebRequest -Uri \$uri -OutFile \$script -TimeoutSec \d+\n\s+break/);
  assert.match(
    loop,
    /\$transient = \(\$null -eq \$status\) -or \(\$status -ge 500\) -or \(\$status -eq 408\) -or \(\$status -eq 429\)/,
  );
  // A permanent status, or the last attempt, rethrows the original error.
  assert.match(loop, /if \(-not \$transient -or \$attempt -ge \$maxAttempts\) \{ throw \}/);
  assert.match(loop, /\$delay = \[int\]\[math\]::Pow\(2, \$attempt\)\n/);
  assert.match(loop, /Start-Sleep -Seconds \$delay/);
  // Verification still follows the loop, so a retried download is checked like the first.
  assert.ok(gasPreprocessor.indexOf('for ($attempt = 1;') < gasPreprocessor.indexOf('Get-FileHash -Algorithm SHA256'));
});

test('HS2-MX0N0G patches the pinned converter to resolve tbz and tbnz numeric targets', ROOT_TEST_OPTIONS, () => {
  const oldPattern = /\$oldBranchPattern = '([^']+)'/.exec(gasPreprocessor)?.[1];
  const newPattern = /\$newBranchPattern = '([^']+)'/.exec(gasPreprocessor)?.[1];
  assert.equal(oldPattern, 'cbn?z|adr|tbz');
  assert.equal(newPattern, 'cbn?z|adr|tbn?z');
  assert.match(gasPreprocessor, /\$source = \$source\.Replace\(\$oldBranchPattern, \$newBranchPattern\)/);
  assert.match(gasPreprocessor, /1b4a7519ff4746ca26a6129bb799356d2d1394e68daff2fc693d8df37030fc99/);
  assert.match(gasPreprocessor, /Patched gas-preprocessor does not match the expected SHA-256/);

  const branchTarget = (pattern, instruction) =>
    new RegExp(`^(?:${pattern})\\s+x14,\\s*#0,\\s*(\\d+[bf])$`).exec(instruction)?.[1];
  assert.equal(branchTarget(oldPattern, 'tbnz x14, #0, 8f'), undefined, 'pinned upstream misses tbnz');
  assert.equal(branchTarget(newPattern, 'tbnz x14, #0, 8f'), '8f');
  assert.equal(branchTarget(newPattern, 'tbz x14, #0, 7f'), '7f');
});

test('HS2-GY4938 installs dav1d from the pinned overlay port with the MSVC 14.52 header fix', ROOT_TEST_OPTIONS, () => {
  for (const job of [
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:')),
    workflow.slice(workflow.indexOf('\n  tauri:')),
  ]) {
    const avif = job.indexOf('Install the AVIF decoder for the native build (Windows)');
    const step = job.slice(avif, job.indexOf('- name:', avif + 1));
    assert.match(step, /\$ports = Join-Path \$env:GITHUB_WORKSPACE '\.github\/vcpkg-ports'/);
    assert.match(step, /& \$vcpkg install "--overlay-ports=\$ports" "dav1d:\$env:TRIPLET"/);
  }
  const manifest = JSON.parse(dav1dPort('vcpkg.json'));
  assert.equal(manifest.name, 'dav1d');
  assert.equal(manifest.version, '1.5.4');
  assert.ok(manifest['port-version'] >= 1);
  const portfile = dav1dPort('portfile.cmake');
  assert.match(portfile, /PATCHES msvc-has-include-next\.patch/);
  assert.doesNotMatch(portfile, /vcpkg_download_distfile/, 'the fix is vendored, not downloaded');
  const patch = dav1dPort('msvc-has-include-next.patch');
  assert.match(patch, /^From a34e0685b9111b9eb1d7835ea7bea5b425dced73 /);
  assert.match(patch, /\+#ifndef __has_include_next\n\+#define __has_include_next\(x\) 0\n\+#endif/);
});

test('HS2-C9PNCK every build gets the patched libdav1d-sys, so Windows CI forces no include', ROOT_TEST_OPTIONS, () => {
  // HS2-ZW0PVE: MSVC 14.52 rejects the vendored dav1d 1.4.3 compat stdatomic.h (C7780). The fix
  // lives in the patched crate every local and CI build uses, not in a CI-only CFLAGS step.
  for (const job of [
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:')),
    workflow.slice(workflow.indexOf('\n  tauri:')),
  ]) {
    const avif = job.indexOf('Install the AVIF decoder for the native build (Windows)');
    assert.ok(avif > 0);
    const step = job.slice(avif, job.indexOf('- name:', avif + 1));
    assert.doesNotMatch(step, /CFLAGS|has-include-next-fallback/);
  }
  assert.doesNotMatch(workflow, /has-include-next-fallback|CFLAGS=-FI/);
  assert.equal(existsSync(new URL('../.github/msvc/has-include-next-fallback.h', import.meta.url)), false);
  const manifest = readFileSync(new URL('../Cargo.toml', import.meta.url), 'utf8');
  assert.match(manifest, /\n\[patch\.crates-io\]\nlibdav1d-sys = \{ path = "third_party\/libdav1d-sys" \}\n/);
  assert.match(manifest, /\nexclude = \["third_party\/libdav1d-sys"\]\n/);
  const patched = new URL('../third_party/libdav1d-sys/', import.meta.url);
  assert.match(readFileSync(new URL('Cargo.toml', patched), 'utf8'), /\nversion = "0\.7\.1\+libdav1d\.1\.4\.3"\n/);
  // Upstream dav1d a34e0685, which first ships in dav1d 1.5.5, before the guarded include_next.
  assert.match(
    readFileSync(new URL('vendor/include/compat/msvc/stdatomic.h', patched), 'utf8'),
    /#ifndef __has_include_next\n#define __has_include_next\(x\) 0\n#endif\n\n#if defined\(__clang__\) && __has_include_next\(<stdatomic\.h>\)/,
  );
});

test('HS2-PN8D9F the patched libdav1d-sys builds dav1d with the C runtime Rust links on MSVC', ROOT_TEST_OPTIONS, () => {
  // Meson's default b_vscrt=from_buildtype gives a --buildtype debug dav1d /MDd (MSVCRTD), which
  // conflicts with Rust's release CRT in every link (LNK4098). The owner is the crate's meson call.
  const build = readFileSync(new URL('../third_party/libdav1d-sys/build.rs', import.meta.url), 'utf8');
  const selection = build.indexOf('if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {');
  assert.ok(selection > 0, 'the CRT selection is MSVC-only');
  const meson = build.indexOf('let s = meson');
  assert.ok(selection < meson, 'the option reaches the meson setup invocation');
  const block = build.slice(selection, meson);
  assert.match(block, /env::var\("CARGO_CFG_TARGET_FEATURE"\)/);
  assert.match(block, /\.any\(\|f\| f == "crt-static"\)/);
  assert.match(block, /if crt_static \{ "-Db_vscrt=mt" \} else \{ "-Db_vscrt=md" \}/);
  assert.doesNotMatch(build, /b_vscrt=mtd|b_vscrt=mdd|from_buildtype"|NODEFAULTLIB/);
  // No CI-only CRT override hides the owner (HS2-C9PNCK keeps CFLAGS out of the Windows steps).
  assert.doesNotMatch(workflow, /b_vscrt|NODEFAULTLIB|\/MD\b/);
});

test('HS2-XW91TJ selects a verified ARM64 assembler for aws-lc-sys', ROOT_TEST_OPTIONS, () => {
  for (const job of [
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:')),
    workflow.slice(workflow.indexOf('\n  tauri:')),
  ]) {
    const avif = job.indexOf('Install the AVIF decoder for the native build (Windows)');
    const configure = job.indexOf('Select clang-cl for aws-lc-sys assembly (Windows arm64)');
    assert.ok(avif >= 0 && configure > avif && configure < job.indexOf('Set up Node'));
    assert.match(job.slice(avif, configure), /CC=cl/);
    assert.match(
      job.slice(configure, job.indexOf('Set up Node')),
      /matrix\.os == 'windows' && matrix\.arch == 'arm64'/,
    );
    assert.match(
      job.slice(configure, job.indexOf('Set up Node')),
      /run: \.\/scripts\/configure-windows-arm64-aws-lc\.ps1/,
    );
  }
  assert.match(awsLcCompiler, /VC\/Tools\/Llvm\/ARM64\/bin\/clang-cl\.exe/);
  assert.match(awsLcCompiler, /--target=aarch64-pc-windows-msvc \/c \$probe/);
  assert.match(awsLcCompiler, /\$LASTEXITCODE -eq 0/);
  assert.match(awsLcCompiler, /AWS_LC_SYS_CC=\$compiler/);
  assert.doesNotMatch(awsLcCompiler, /NO_ASM|PREBUILT_NASM/);
});

test('HS2-HK3RMC sends rav1e ARM assembly to the same verified clang-cl in both native jobs', ROOT_TEST_OPTIONS, () => {
  for (const job of [
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:')),
    workflow.slice(workflow.indexOf('\n  tauri:')),
  ]) {
    const configure = job.indexOf('Select clang-cl for aws-lc-sys assembly (Windows arm64)');
    assert.ok(configure >= 0 && configure < job.indexOf('Set up Node'));
    assert.match(
      job.slice(configure, job.indexOf('Set up Node')),
      /matrix\.os == 'windows' && matrix\.arch == 'arm64'/,
      'the compiler override must stay restricted to Windows ARM64',
    );
  }
  assert.match(awsLcCompiler, /& \$candidate --target=aarch64-pc-windows-msvc \/c \$probe "\/Fo\$object"/);
  assert.match(awsLcCompiler, /\$LASTEXITCODE -eq 0 -and \(Test-Path -LiteralPath \$object -PathType Leaf\)/);
  assert.match(awsLcCompiler, /"AWS_LC_SYS_CC=\$compiler" \| Out-File -FilePath \$env:GITHUB_ENV/);
  assert.match(awsLcCompiler, /"CC=\$compiler" \| Out-File -FilePath \$env:GITHUB_ENV/);
  assert.doesNotMatch(awsLcCompiler, /CC=cl|NO_ASM|PREBUILT_NASM/);
});

test('HS2-31RGRK reports every target separately without masking failures', ROOT_TEST_OPTIONS, () => {
  // Core, browser shards, merged browser reports and Tauri (HS2-6CVSWX added the two browser jobs;
  // HS2-1G56ZD split the macOS shards into their own job with the same names).
  assert.equal(workflow.match(/fail-fast: false/g)?.length, 5);
  assert.equal(workflow.match(/name: \$\{\{ matrix\.target \}\}/g)?.length, 6, 'stable job names for HS2-C6P32J');
  assert.doesNotMatch(workflow, /^\s*continue-on-error:/m, 'a known-failing target reports red');
  assert.match(workflow, /node scripts\/platform-matrix\.mjs --targets "\$TARGETS"/);
});

test('HS2-31RGRK runs the full suite on every core target', ROOT_TEST_OPTIONS, () => {
  const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
  for (const step of [
    'cargo fmt --all --check',
    'run: cargo lint',
    'cargo nextest run --all-features',
    'npm run lint',
    'npm run typecheck',
    'npm run test:unit',
    'npm run build',
    'npm run test:coverage',
    'npm run test:fixtures',
    'name: platform-browser-fixtures-${{ matrix.target }}',
    'name: platform-reports-${{ matrix.target }}',
  ])
    assert.ok(core.includes(step), `core target is missing ${step}`);
  // HS2-6CVSWX: the full browser suite runs in the sharded browsers job, not in core.
  assert.doesNotMatch(
    workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  browsers:')),
    /npx playwright test/,
  );
  const browsers = workflow.slice(workflow.indexOf('\n  browsers:'), workflow.indexOf('\n  browser-report:'));
  assert.ok(browsers.includes('npx playwright test "${{ steps.plan.outputs.selection }}" --fully-parallel'));
  assert.match(core, /arch: \$\{\{ matrix\.msvc_arch \}\}/);
  assert.match(core, /dav1d:\$env:TRIPLET/);
});

test('HS2-D4HJZC runs every platform Rust test after the first failure', ROOT_TEST_OPTIONS, () => {
  const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
  const rust = core.split('\n').find((line) => line.includes('cargo nextest run --all-features'));
  assert.ok(rust, 'the core target runs the Rust suite');
  assert.match(rust, /--no-fail-fast$/, 'nextest fail-fast would hide later native results');
});

test(
  'HS2-CY9WM2 HS2-6HVBN1 builds Linux and Windows Rust tests with line tables only and reports disk use on failure',
  ROOT_TEST_OPTIONS,
  () => {
    const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
    const steps = core.split('\n      - ');
    const step = (name) => steps.find((text) => text.startsWith(`name: ${name}`)) ?? '';
    const index = (name) => steps.findIndex((text) => text.startsWith(`name: ${name}`));
    const reduce = step('Reduce Rust debug info and incremental output (Linux and Windows)');
    // HS2-6HVBN1: the Windows x64 full-debug test build filled its 150 GB D: drive.
    assert.match(reduce, /if: matrix\.os == 'linux' \|\| matrix\.os == 'windows'\n/);
    for (const line of [
      'CARGO_PROFILE_DEV_DEBUG=line-tables-only',
      'CARGO_PROFILE_TEST_DEBUG=line-tables-only',
      'CARGO_INCREMENTAL=0',
    ])
      assert.ok(reduce.includes(`echo "${line}"`), line);
    assert.match(reduce, />> "\$GITHUB_ENV"/);
    // Before the first cargo build of the job, so every build shares one profile.
    for (const later of ['Clippy', 'Rust tests']) assert.ok(index('Reduce Rust debug info') < index(later), later);
    assert.ok(index('Reduce Rust debug info') > index('Free runner disk (Linux)'));

    const diagnostic = step('Disk usage at failure (Linux and Windows)');
    assert.match(
      diagnostic,
      /if: \$\{\{ failure\(\) && \(matrix\.os == 'linux' \|\| matrix\.os == 'windows'\) \}\}/,
    );
    assert.match(diagnostic, /timeout-minutes: \d+/);
    // Windows' `/` is C: while the checkout and `target` are on D:.
    assert.match(diagnostic, /\bdf -h \/ \.\n/);
    assert.match(diagnostic, /du -xsh target/);
    assert.match(diagnostic, /tail -n \d+/, 'the diagnostic output stays bounded');
    // It must run before the reclaim step deletes the evidence.
    assert.ok(index('Rust tests') < index('Disk usage at failure'));
    assert.ok(index('Disk usage at failure') < index('Reclaim Rust test build output (Linux and Windows)'));
  },
);

test('HS2-31RGRK keeps the Windows CRT diagnostics after the native build', ROOT_TEST_OPTIONS, () => {
  const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
  const order = [
    'cargo nextest run --all-features',
    'node scripts/windows-crt-directives.mjs --target target --output target/crt-directives/report.json',
    'node scripts/windows-crt-link-correlation.mjs --target target --directives target/crt-directives/report.json --output target/crt-directives/link-correlation.json',
    'name: windows-crt-link-correlation-${{ matrix.target }}',
  ].map((step) => core.indexOf(step));
  assert.ok(
    order.every((at) => at > 0),
    'both reports and their upload stay in the Windows targets',
  );
  assert.deepEqual(
    [...order].sort((a, b) => a - b),
    order,
  );
  assert.doesNotMatch(core, /NODEFAULTLIB|crt-static|\/MDd?\b/i);
});

test(
  'HS2-WSE3FJ opts the Windows targets into the ignored native Credential Manager round trip',
  ROOT_TEST_OPTIONS,
  () => {
    const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
    const step = core.slice(core.indexOf('Exercise the native Credential Manager round trip (Windows)'));
    assert.match(step, /matrix\.os == 'windows'/);
    assert.match(step, /run: cargo test -p hotsheet-ticketing windows_credential_manager_round_trip -- --ignored\n/);
    assert.ok(
      core.indexOf('windows_credential_manager_round_trip') < core.indexOf('node scripts/windows-crt-directives.mjs'),
      'the CRT diagnostic follows every native build',
    );
    const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
    assert.doesNotMatch(ci, /runs-on: (windows|macos)|ubuntu-24\.04-arm/, 'per-commit CI runs Linux x86_64 only');
  },
);

test('HS2-31RGRK builds and tests the Tauri desktop shell as its own targets', ROOT_TEST_OPTIONS, () => {
  const tauri = workflow.slice(workflow.indexOf('\n  tauri:'));
  assert.match(tauri, /npm run desktop:prepare/);
  assert.match(tauri, /cargo nextest run --manifest-path clients\/web\/src-tauri\/Cargo\.toml/);
  assert.match(tauri, /npx tauri build --ci \$\{\{ matrix\.bundle_args \}\}/);
  assert.match(tauri, /libwebkit2gtk-4\.1-dev/);
  assert.doesNotMatch(tauri, /APPLE_SIGNING_IDENTITY|TAURI_SIGNING_PRIVATE_KEY/, 'the daily build is unsigned');
});

test('HS2-947AVT runs the desktop shell tests from its own nextest config', ROOT_TEST_OPTIONS, () => {
  const tauri = workflow.slice(workflow.indexOf('\n  tauri:'));
  const step = tauri.match(/run: (cargo nextest run --manifest-path clients\/web\/src-tauri\/Cargo\.toml.*)$/m)?.[1];
  assert.ok(step, 'the tauri target runs the desktop nextest suite');
  // The root config's overrides name server and jobs packages; nextest rejects a filter that
  // matches no package in the desktop workspace, so it reads its own workspace config.
  assert.doesNotMatch(step, /--config-file/);
  const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
  const desktop = read('clients/web/src-tauri/.config/nextest.toml');
  const root = read('.config/nextest.toml');
  const packages = [...read('clients/web/src-tauri/Cargo.toml').matchAll(/^name = "([^"]+)"$/gm)].map((m) => m[1]);
  for (const [, name] of desktop.matchAll(/package\(=?([^)]+)\)/g))
    assert.ok(packages.includes(name), `desktop nextest config names unknown package ${name}`);
  assert.doesNotMatch(desktop, /binary\(/, 'desktop config names no root-workspace binary');
  // Same hang, leak and JUnit settings as the root (HS2-TT8E7S, HS2-FXF07C, HS2-3PX1E4).
  for (const key of ['slow-timeout', 'leak-timeout', 'path'])
    assert.equal(
      desktop.match(new RegExp(`^${key} = (.*)$`, 'm'))?.[1],
      root.match(new RegExp(`^${key} = (.*)$`, 'm'))?.[1],
      `${key} matches the root nextest config`,
    );
});

test('HS2-H37V5P formats and lints the desktop shell workspace on every Tauri target', ROOT_TEST_OPTIONS, () => {
  const tauri = workflow.slice(workflow.indexOf('\n  tauri:'));
  const at = (step) => {
    const index = tauri.indexOf(step);
    assert.notEqual(index, -1, `tauri target is missing ${step}`);
    return index;
  };
  at('run: cargo fmt --manifest-path clients/web/src-tauri/Cargo.toml --check');
  // Clippy needs the staged sidecars that the prepare step writes.
  assert.ok(at('npm run desktop:prepare') < at('run: cargo lint-desktop'));
  const config = readFileSync(new URL('../.cargo/config.toml', import.meta.url), 'utf8');
  const alias = config.match(/^lint-desktop = "(.*)"$/m)?.[1];
  assert.ok(alias, '.cargo/config.toml defines the lint-desktop alias');
  assert.match(alias, /^clippy --manifest-path clients\/web\/src-tauri\/Cargo\.toml --all-targets --all-features /);
  // Same deny set as the workspace `cargo lint` (Rust lint rule).
  const deny = (line) => line.slice(line.indexOf(' -- '));
  assert.equal(deny(alias), deny(config.match(/^lint = "(.*)"$/m)?.[1] ?? ''));
});

test(
  'HS2-WTETE8 installs Playwright browsers before the web unit tests that launch Chromium',
  ROOT_TEST_OPTIONS,
  () => {
    const step = (name) => {
      const at = workflow.indexOf(`- name: ${name}`);
      assert.notEqual(at, -1, `missing step: ${name}`);
      return at;
    };
    const browsers = step('Install Playwright Chromium, WebKit, and their dependencies');
    // The binaries project's local-host and stable-dev e2e tests run inside this step.
    assert.ok(browsers < step('Web client lint, typecheck, unit tests, and production build'));
    assert.ok(step('Prefer the Ubuntu archive for Playwright dependencies') < browsers);
    assert.ok(browsers < step('Build isolated browser fixtures'));
  },
);

test(
  'HS2-D2JKW8 bounds only Mac Platforms typecheck heap and preserves step failures',
  { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
  () => {
    const step = workflow
      .split('\n      - ')
      .find((text) => text.startsWith('name: Web client lint, typecheck, unit tests, and production build'));
    const commands = step?.match(/\n        run: \|\n((?: {10}[^\n]*\n)+)/)?.[1];
    assert.ok(commands, 'the actual Platforms Core web step can be exercised');

    const script = `
      npm() {
        printf '%s|%s|%s\n' "$*" "\${NODE_OPTIONS-}" "\${HOTSHEET_VITEST_BUILD-}"
        if [[ "$*" == 'run typecheck' ]]; then return "$TYPECHECK_STATUS"; fi
      }
      ${commands}
    `;
    const inherited = '--trace-warnings';
    const cap = '--max-old-space-size=4096';
    const unitCommand =
      'run test:unit -- --reporter=default --reporter=json --outputFile.json=target/vitest-report.json';
    for (const [os, options, status] of [
      ['macOS', inherited, 0],
      ['macOS', undefined, 0],
      ['Linux', inherited, 0],
      ['Windows', inherited, 0],
      ['macOS', inherited, 43],
    ]) {
      const result = spawnSync('/bin/bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', script], {
        encoding: 'utf8',
        env: {
          RUNNER_OS: os,
          TYPECHECK_STATUS: String(status),
          ...(options ? { NODE_OPTIONS: options } : {}),
        },
      });
      const typecheckOptions = os === 'macOS' ? [options, cap].filter(Boolean).join(' ') : options;
      assert.equal(result.status, status, result.stderr);
      assert.deepEqual(result.stdout.trimEnd().split('\n'), [
        `run lint|${options ?? ''}|`,
        `run typecheck|${typecheckOptions}|`,
        ...(status === 0 ? [`${unitCommand}|${options ?? ''}|always`, `run build|${options ?? ''}|`] : []),
      ]);
    }
  },
);

test('HS2-VK3FC7 configures the Ubuntu archive before both browser shard installs', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const shard = ci.slice(ci.indexOf('\n  browser-full:'), ci.indexOf('\n  browser-full-report:'));
  const archive = shard.indexOf('run: bash .github/scripts/prefer-ubuntu-archive.sh');
  const native = shard.indexOf(avifStep);
  const browser = shard.indexOf('npx playwright install --with-deps chromium webkit');
  assert.ok(native > archive && archive >= 0, 'configure APT before fetching native build dependencies');
  assert.ok(browser > native, 'install browser dependencies after native build dependencies');
});

test(
  'HS2-VK3FC7 chooses a working Ubuntu index and bounds HTTP and HTTPS package stalls',
  { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
  (t) => {
    const script = readFileSync(new URL('../.github/scripts/prefer-ubuntu-archive.sh', import.meta.url), 'utf8');
    const canonical = 'https://archive.ubuntu.com/ubuntu';
    const azure = 'http://azure.archive.ubuntu.com/ubuntu';
    const configure = (canonicalResponse, azureResponse, source) => {
      const apt = mkdtempSync(join(tmpdir(), 'hotsheet-apt-'));
      t.after(() => rmSync(apt, { recursive: true, force: true }));
      const selector = join(apt, 'prefer-ubuntu-archive.sh');
      const output = source ? join(apt, 'sources.list.d', 'ubuntu.sources') : join(apt, 'apt-mirrors.txt');
      const timeoutConfig = join(apt, 'apt.conf.d', '99hotsheet-playwright-archive');
      writeFileSync(selector, script);
      mkdirSync(join(apt, 'apt.conf.d'));
      if (source) mkdirSync(join(apt, 'sources.list.d'));
      if (source !== null) writeFileSync(output, source ?? '');
      const configureArchive = () =>
        execFileSync(
          'bash',
          [
            '-c',
            `source "$1"
          apt=$2 canonical_response=$3 azure_response=$4
          curl() {
            printf '%s\\n' "$*" >> "$apt/probes"
            local response
            case "$*" in
              *https://archive.ubuntu.com/ubuntu/dists/resolute/InRelease) response=$canonical_response ;;
              *http://azure.archive.ubuntu.com/ubuntu/dists/resolute/InRelease) response=$azure_response ;;
              *) return 2 ;;
            esac
            case "$response" in
              signed) printf '%s\\n' '-----BEGIN PGP SIGNED MESSAGE-----' 'Hash: SHA512' ;;
              html) printf '%s\\n' '<html>mirror error</html>' ;;
              *) return 28 ;;
            esac
          }
          sudo() { "$@"; }
          configure_ubuntu_archive "$apt" resolute`,
            'fixture',
            selector,
            apt,
            canonicalResponse,
            azureResponse,
          ],
          { stdio: ['ignore', 'pipe', 'pipe'] },
        );
      if (source === null) {
        assert.throws(configureArchive, (error) => {
          assert.equal(error.status, 1);
          assert.match(error.stderr.toString(), /Ubuntu apt sources were not found/u);
          return true;
        });
        assert.throws(() => readFileSync(timeoutConfig), { code: 'ENOENT' });
        return;
      }
      configureArchive();
      assert.equal(readFileSync(timeoutConfig, 'utf8'), 'Acquire::http::Timeout "8";\nAcquire::https::Timeout "8";\n');
      return {
        configuration: readFileSync(output, 'utf8'),
        probes: readFileSync(join(apt, 'probes'), 'utf8').trim().split('\n'),
      };
    };
    const order = (first, second) => `${first}/\tpriority:1\n${second}/\tpriority:2\n`;
    const healthy = configure('signed', 'signed');
    assert.equal(healthy.configuration, order(canonical, azure));
    assert.equal(healthy.probes.length, 1);
    assert.match(healthy.probes[0], /--connect-timeout 3 --max-time 8 .*\/dists\/resolute\/InRelease$/u);
    assert.equal(configure('unavailable', 'signed').configuration, order(azure, canonical));
    assert.equal(configure('html', 'signed').configuration, order(azure, canonical));
    assert.equal(configure('unavailable', 'unavailable').configuration, order(canonical, azure));

    const source = `Types: deb\nURIs: ${canonical}/\nSuites: resolute resolute-updates\nSigned-By: /usr/share/keyrings/ubuntu.gpg\n`;
    assert.equal(configure('unavailable', 'signed', source).configuration, source.replace(canonical, azure));
    assert.equal(configure('signed', 'signed', source.replace(canonical, azure)).configuration, source);
    configure('signed', 'signed', null);
  },
);

test(
  'HS2-F2WBD7 excludes only the standalone Microsoft prod list on hosted Ubuntu 26.04',
  { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
  (t) => {
    const script = readFileSync(new URL('../.github/scripts/prefer-ubuntu-archive.sh', import.meta.url), 'utf8');
    const known =
      '# Managed by the package\ndeb [arch=amd64,arm64,armhf signed-by=/usr/share/keyrings/microsoft-prod.gpg] https://packages.microsoft.com/ubuntu/26.04/prod resolute main\n';
    const other = 'deb https://packages.microsoft.com/repos/edge stable main\n';
    const ubuntu =
      'Types: deb\nURIs: https://archive.ubuntu.com/ubuntu/\nSuites: resolute resolute-updates resolute-security\nSigned-By: /usr/share/keyrings/ubuntu.gpg\n';
    const cases = [
      ['exact list', 'github-hosted', 'resolute', known, null, true],
      ['missing list', 'github-hosted', 'resolute', null, null, false],
      ['already disabled', 'github-hosted', 'resolute', null, known, false],
      ['different repository', 'github-hosted', 'resolute', other, null, false],
      ['mixed list', 'github-hosted', 'resolute', known + other, null, false],
      ['occupied disabled path', 'github-hosted', 'resolute', known, other, false],
      ['self-hosted runner', 'self-hosted', 'resolute', known, null, false],
      ['previous Ubuntu suite', 'github-hosted', 'noble', known, null, false],
    ];
    for (const [label, runner, suite, contents, previous, moved] of cases) {
      const apt = mkdtempSync(join(tmpdir(), 'hotsheet-browser-apt-'));
      t.after(() => rmSync(apt, { recursive: true, force: true }));
      const selector = join(apt, 'prefer-ubuntu-archive.sh');
      const sources = join(apt, 'sources.list.d');
      const list = join(sources, 'microsoft-prod.list');
      const disabled = `${list}.disabled`;
      const ubuntuSource = join(sources, 'ubuntu.sources');
      const otherList = join(sources, 'microsoft-edge.list');
      mkdirSync(sources);
      mkdirSync(join(apt, 'apt.conf.d'));
      writeFileSync(selector, script);
      writeFileSync(ubuntuSource, ubuntu);
      writeFileSync(otherList, other);
      if (contents !== null) writeFileSync(list, contents);
      if (previous !== null) writeFileSync(disabled, previous);

      execFileSync(
        'bash',
        [
          '-c',
          `source "$1"
          export RUNNER_ENVIRONMENT="$4"
          curl() { printf '%s\\n' '-----BEGIN PGP SIGNED MESSAGE-----'; }
          sudo() { "$@"; }
          configure_ubuntu_archive "$2" "$3"
          configure_ubuntu_archive "$2" "$3"`,
          'fixture',
          selector,
          apt,
          suite,
          runner,
        ],
        { stdio: ['ignore', 'pipe', 'pipe'] },
      );
      const contentsAt = (path) => (existsSync(path) ? readFileSync(path, 'utf8') : null);
      assert.equal(contentsAt(list), moved ? null : contents, label);
      assert.equal(contentsAt(disabled), moved ? contents : previous, label);
      assert.equal(contentsAt(ubuntuSource), ubuntu, label);
      assert.equal(contentsAt(otherList), other, label);
    }
  },
);

test('HS2-MM68CT names the MSVC linker after activating MSVC in every Windows job', ROOT_TEST_OPTIONS, () => {
  const activate = '- name: Activate the MSVC compiler for native AVIF libraries (Windows)';
  const point = '- name: Point rustc at the MSVC linker (Windows)';
  const count = (needle) => workflow.split(needle).length - 1;
  assert.equal(count(point), count(activate));
  assert.ok(count(point) >= 2, 'both the core and Tauri Windows jobs set the linker');
  for (let at = workflow.indexOf(activate); at !== -1; at = workflow.indexOf(activate, at + 1)) {
    const next = workflow.indexOf('- name:', at + activate.length);
    assert.equal(workflow.indexOf(point, at), next, 'the linker step directly follows MSVC activation');
  }
  // It selects the VC tools link.exe and exports the host target's cargo linker variable.
  assert.match(workflow, /VC\\Tools\\MSVC/);
  assert.match(workflow, /'CARGO_TARGET_' \+ \(\$hostTriple\.ToUpper\(\) -replace '-', '_'\) \+ '_LINKER'/);
  // Native build scripts resolve link.exe from PATH, so Git's coreutils link.exe is moved aside.
  assert.equal(workflow.split("Where-Object { $_.Source -like '*\\Git\\usr\\bin\\*' }").length - 1, count(point));
});

test('HS2-CTC6BA and HS2-3SF6DQ bound Rust caches and free runner disk before restore', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const job = (id, next) => ci.slice(ci.indexOf(`\n  ${id}:`), ci.indexOf(`\n  ${next}:`));
  for (const [id, next, cacheKey] of [
    ['check', 'coverage', 'check'],
    ['coverage', 'browser-full', 'coverage-registry'],
  ]) {
    const body = job(id, next);
    const at = (needle) => {
      const index = body.indexOf(needle);
      assert.notEqual(index, -1, `${id}: missing ${needle}`);
      return index;
    };
    // An unbounded actions/cache of `target` reached 8 GB compressed and ran the runner out of disk.
    assert.doesNotMatch(body, /actions\/cache@/, `${id}: cache Rust artifacts only through rust-cache`);
    assert.match(body, new RegExp(`uses: Swatinem/rust-cache@v2\\n\\s+with:\\n\\s+shared-key: ${cacheKey}\\n`));
    const free = at('- name: Free runner disk\n        run: bash .github/scripts/free-runner-disk.sh');
    assert.ok(free < at('- name: Install the pinned toolchain'), `${id}: free disk before any install`);
    assert.ok(
      at('- name: Install the pinned toolchain') < at('uses: Swatinem/rust-cache@v2'),
      'rust-cache keys on rustc',
    );
    const report = at('- name: Report free disk after the cache restore\n        run: df -h /');
    assert.ok(at('uses: Swatinem/rust-cache@v2') < report);
    assert.ok(report < at('- name: Install cargo-'), `${id}: report free disk before the build`);
  }
  // HS2-TRGXPQ: the test job builds with line tables too and logs capacity around its run.
  const check = job('check', 'windows-cfg');
  assert.match(check, /CARGO_PROFILE_DEV_DEBUG: line-tables-only\n\s+CARGO_PROFILE_TEST_DEBUG: line-tables-only/);
  assert.match(check, /trap 'report_rust_test_capacity after \|\| true' EXIT\n\s+report_rust_test_capacity before/);
  const coverage = job('coverage', 'browser-full');
  assert.match(coverage, /shared-key: coverage-registry\n\s+cache-targets: false\n\s+cache-bin: false/);
  assert.match(coverage, /CARGO_PROFILE_DEV_DEBUG: line-tables-only\n\s+CARGO_PROFILE_TEST_DEBUG: line-tables-only/);
  // Browser jobs keep their own small cache and never fall back to another job's key. The two
  // browser jobs and the live-server suites job (HS2-2ZE24K: same CLI and server build) share it.
  assert.doesNotMatch(ci, /^\s+\$\{\{ runner\.os \}\}-cargo-$/m);
  const browserKeys = ci.match(
    /key: \$\{\{ runner\.os \}\}-cargo-browser-\$\{\{ hashFiles\('\*\*\/Cargo\.lock'\) \}\}\n/g,
  );
  assert.equal(browserKeys?.length, 3);
  assert.equal(ci.match(/restore-keys: \$\{\{ runner\.os \}\}-cargo-browser-\n/g)?.length, 3);

  const script = readFileSync(new URL('../.github/scripts/free-runner-disk.sh', import.meta.url), 'utf8');
  assert.equal(script.match(/^df -h \/$/gm)?.length, 2, 'free space is logged before and after cleanup');
  for (const path of ['/usr/share/dotnet', '/usr/local/lib/android', '/opt/ghc', '/opt/hostedtoolcache/CodeQL'])
    assert.ok(script.includes(`  ${path}\n`), `removes ${path}`);
  assert.match(script, /if \[ -e "\$path" \]; then/, 'each removal is guarded');
});

test(
  'HS2-P9S2VT frees Linux runner disk before the build and reclaims Rust test output before the web suites',
  ROOT_TEST_OPTIONS,
  () => {
    const core = workflow.slice(workflow.indexOf('\n  core:'), workflow.indexOf('\n  tauri:'));
    const at = (needle) => {
      const index = core.indexOf(needle);
      assert.notEqual(index, -1, `core: missing ${needle}`);
      return index;
    };
    const free = at(
      "- name: Free runner disk (Linux)\n        if: matrix.os == 'linux'\n        run: bash .github/scripts/free-runner-disk.sh",
    );
    assert.ok(free < at('- name: Cache cargo + target'), 'free disk before the cache restore');
    const reclaim = at(
      "- name: Reclaim Rust test build output (Linux and Windows)\n        if: ${{ !cancelled() && (matrix.os == 'linux' || matrix.os == 'windows') }}\n        run: bash .github/scripts/free-rust-test-output.sh",
    );
    // The profile reads the nextest JUnit report first; every web, fixture and browser step follows.
    assert.ok(at('- name: Slowest Rust tests') < reclaim);
    assert.ok(reclaim < at('- name: Web client lint, typecheck, unit tests, and production build'));
    assert.ok(reclaim < at('- name: Build isolated browser fixtures'));
    // HS2-6CVSWX: the browser shards run on their own runners, which free their disk first.
    const browsers = workflow.slice(workflow.indexOf('\n  browsers:'), workflow.indexOf('\n  browser-report:'));
    assert.ok(
      browsers.indexOf("- name: Free runner disk (Linux)\n        if: matrix.os == 'linux'") <
        browsers.indexOf('- name: Install Playwright Chromium'),
    );

    const script = readFileSync(new URL('../.github/scripts/free-rust-test-output.sh', import.meta.url), 'utf8');
    assert.equal(script.match(/^df -h \/$/gm)?.length, 2, 'free space is logged before and after');
    assert.match(script, /for path in target\/clippy target\/debug\/incremental; do/);
    // Only extensionless test executables go; dependency libraries stay for the binary rebuild.
    assert.match(script, /find target\/debug\/deps -maxdepth 1 -type f ! -name '\*\.\*' -delete/);
    // HS2-M784BD: Windows hashed test executables go with their same-stem debug file.
    assert.match(script, /rm -f "\$executable" "\$\{executable%\.exe\}\.pdb"/);
    assert.match(script, /^df -h \.$/m, 'the checkout filesystem (D: on Windows) is logged');
    assert.doesNotMatch(script, /rm -rf target(\/debug)?(\/deps)?\s*$/m, 'never removes the whole target or deps');
    assert.doesNotMatch(script, /rm -rf[^\n]*target\/nextest/, 'the JUnit report stays for the upload step');
  },
);

test(
  'HS2-V1EKWV frees compiler-job disk after Nextest and before rebuilding isolated web fixtures',
  ROOT_TEST_OPTIONS,
  () => {
    const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
    const check = ci.slice(ci.indexOf('\n  check:'), ci.indexOf('\n  windows-cfg:'));
    const ordered = [
      'cargo nextest run --all-features',
      '--nextest target/nextest/default/junit.xml',
      'run: bash .github/scripts/free-rust-test-output.sh',
      'run: cargo build --bin hotsheet-cli',
      'report_capacity before || true',
      'HOTSHEET_VITEST_BUILD=always npm run test:unit',
      'cp target/nextest/default/junit.xml target/ci-timings/nextest-junit.xml',
    ];
    let previous = -1;
    for (const step of ordered) {
      const position = check.indexOf(step);
      assert.ok(position > previous, `missing or out of order: ${step}`);
      previous = position;
    }
    assert.match(check, /web_test_tmp=\$\(node -p "require\('node:os'\)\.tmpdir\(\)"\)/);
    assert.ok(check.includes('df -B1 "$GITHUB_WORKSPACE" "$RUNNER_TEMP" "$web_test_tmp" /tmp'));
    assert.ok(check.includes('df -i "$GITHUB_WORKSPACE" "$RUNNER_TEMP" "$web_test_tmp" /tmp'));
    assert.ok(check.includes("trap 'report_capacity after || true' EXIT"));
  },
);

test(
  'HS2-V1EKWV reclaim keeps named binaries, linker inputs, and JUnit; HS2-M784BD removes Windows test executables',
  { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' },
  (t) => {
    const root = mkdtempSync(join(tmpdir(), 'hs2-reclaim-test-output-'));
    t.after(() => rmSync(root, { force: true, recursive: true }));
    const retired = [
      'target/clippy/check',
      'target/debug/incremental/cache',
      'target/debug/deps/test-abc',
      // HS2-M784BD: a Windows test executable and its debug file.
      'target/debug/deps/http-0123456789abcdef.exe',
      'target/debug/deps/http-0123456789abcdef.pdb',
    ];
    const kept = [
      // HS2-M784BD: a Windows proc-macro and its linker and debug outputs stay.
      'target/debug/deps/peer_derive-0123456789abcdef.dll',
      'target/debug/deps/peer_derive-0123456789abcdef.dll.lib',
      'target/debug/deps/peer_derive-0123456789abcdef.dll.exp',
      'target/debug/deps/peer_derive-0123456789abcdef.pdb',
      'target/debug/deps/peer-0123456789abcdef.d',
      'target/debug/deps/libpeer.rlib',
      'target/debug/deps/libpeer.rmeta',
      'target/debug/deps/libpeer.so',
      'target/debug/deps/libpeer.d',
      'target/debug/build/fixture/output',
      'target/nextest/default/junit.xml',
    ];
    for (const path of [...retired, ...kept]) {
      const file = join(root, path);
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, path);
    }
    for (const name of ['hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate']) {
      const hashed = `target/debug/deps/${name}-abc`;
      const named = `target/debug/${name}`;
      writeFileSync(join(root, hashed), name);
      linkSync(join(root, hashed), join(root, named));
      retired.push(hashed);
    }

    const script = fileURLToPath(new URL('../.github/scripts/free-rust-test-output.sh', import.meta.url));
    execFileSync('bash', [script], { cwd: root });
    for (const path of retired) assert.equal(existsSync(join(root, path)), false, path);
    for (const path of kept) assert.equal(readFileSync(join(root, path), 'utf8'), path);
    for (const name of ['hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate'])
      assert.equal(readFileSync(join(root, 'target/debug', name), 'utf8'), name);
  },
);

test('HS2-G172SG installs Linux native dependency sets through the bounded retry helper', ROOT_TEST_OPTIONS, () => {
  const steps = workflow
    .split(/\n(?= {6}- name: )/u)
    .filter((step) => step.includes(avifStep) || step.includes(`${aptRetry} libdav1d-dev`));
  assert.equal(steps.length, 4, 'the Linux core, browser, Tauri, and failure reporter use the helper');
  assert.equal(steps.filter((step) => /if: matrix\.os == 'linux'/u.test(step)).length, 3);
  assert.equal(steps.filter((step) => /if: steps\.access\.outputs\.ready == 'true'/u.test(step)).length, 1);
  for (const step of steps) {
    assert.match(step, /timeout-minutes: 30\n/u);
  }
  assert.equal(steps.filter((step) => step.includes(avifStep)).length, 3);
  assert.equal(
    steps.filter((step) => step.includes(`${aptRetry} libdav1d-dev libsecret-tools gnome-keyring dbus-user-session`))
      .length,
    1,
  );
});

test(
  'HS2-G172SG re-runs apt-get update between bounded attempts; HS2-QXX81G recovers from one timeout',
  {
    ...ROOT_TEST_OPTIONS,
    skip: process.platform === 'win32' || !['/usr/bin/timeout', '/bin/timeout'].some((path) => existsSync(path)),
  },
  (t) => {
    const script = fileURLToPath(new URL('../.github/scripts/apt-install-retry.sh', import.meta.url));
    const dir = mkdtempSync(join(tmpdir(), 'hotsheet-apt-retry-'));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const fake = join(dir, 'apt-get');
    // The fake records each call and answers from a per-call list of exit codes,
    // reproducing the 404 (exit 100) a mid-publish mirror returns after a fresh update.
    // `events` also records the reaper, lock checks and dpkg in order (HS2-QXX81G).
    writeFileSync(
      fake,
      [
        '#!/usr/bin/env bash',
        'n=$(( $(cat "$FAKE_DIR/n" 2>/dev/null || echo 0) + 1 ))',
        'echo "$n" > "$FAKE_DIR/n"',
        `printf '%s\\n' "$*" >> "$FAKE_DIR/calls"`,
        `printf 'apt %s\\n' "$*" >> "$FAKE_DIR/events"`,
        'code=$(sed -n "${n}p" "$FAKE_DIR/codes")',
        'if [[ "$code" == hang ]]; then sleep 30; fi',
        'exit "${code:-0}"',
        '',
      ].join('\n'),
      { mode: 0o755 },
    );
    const dpkg = join(dir, 'dpkg');
    writeFileSync(
      dpkg,
      ['#!/usr/bin/env bash', `printf 'dpkg %s\\n' "$*" >> "$FAKE_DIR/events"`, 'exit "${FAKE_DPKG_CODE:-0}"', ''].join(
        '\n',
      ),
      { mode: 0o755 },
    );
    // HS2-5ZM1TR: an apt directory whose Ubuntu archive file is not named ubuntu.sources,
    // beside a third-party feed the helper must leave out.
    const aptDir = join(dir, 'etc-apt');
    mkdirSync(join(aptDir, 'sources.list.d'), { recursive: true });
    writeFileSync(
      join(aptDir, 'sources.list.d', 'azure-ubuntu.sources'),
      'Types: deb\nURIs: mirror+file:/etc/apt/apt-mirrors.txt\nSuites: resolute\nComponents: main\n',
    );
    writeFileSync(
      join(aptDir, 'sources.list.d', 'microsoft-prod.list'),
      'deb https://packages.microsoft.com/ubuntu/26.04/prod resolute main\n',
    );
    // HS2-QXX81G: every apt call retries a stalled connection itself; checked once, then stripped.
    const acquire = '-o Acquire::Retries=3 -o Acquire::http::Timeout=60 -o Acquire::https::Timeout=60 ';
    const normalize = (call) => {
      const named = call.replace(
        /^-o Dir::Etc::SourceList=(\S+)\/none\.list -o Dir::Etc::SourceParts=\1 /u,
        '<ubuntu-parts> ',
      );
      assert.ok(named.includes(acquire), `apt call carries the acquire options: ${call}`);
      return named.replace(acquire, '');
    };
    const verb = (call) => {
      const args = call.replace(/^<ubuntu-parts> /u, '');
      return args.includes('--download-only') ? 'download' : args.split(' ')[0];
    };
    const run = (codes, packages = ['libdav1d-dev', 'nasm'], apt = aptDir, env = {}) => {
      for (const name of ['calls', 'events', 'n']) rmSync(join(dir, name), { force: true });
      writeFileSync(join(dir, 'codes'), `${codes.join('\n')}\n`);
      const result = spawnSync('bash', [script, ...packages], {
        env: {
          ...process.env,
          APT_RETRY_SUDO: '',
          APT_RETRY_APT_GET: fake,
          APT_RETRY_DPKG: dpkg,
          APT_RETRY_BACKOFF_SECONDS: '0',
          APT_RETRY_ATTEMPT_SECONDS: '1',
          APT_RETRY_APT_DIR: apt,
          APT_RETRY_REAP_CMD: 'echo reap >> "$FAKE_DIR/events"',
          APT_RETRY_LOCK_CMD: 'echo locks >> "$FAKE_DIR/events"; exit 1',
          APT_RETRY_LOCK_WAIT_SECONDS: '1',
          APT_RETRY_LOCK_POLL_SECONDS: '1',
          FAKE_DIR: dir,
          ...env,
        },
        encoding: 'utf8',
      });
      const lines = (name) =>
        existsSync(join(dir, name)) ? readFileSync(join(dir, name), 'utf8').trim().split('\n').filter(Boolean) : [];
      // The parts directory is a fresh temporary one; name it once so calls compare exactly.
      const calls = lines('calls').map(normalize);
      const events = lines('events').map((event) =>
        event.startsWith('apt ') ? verb(normalize(event.slice(4))) : event,
      );
      return {
        status: result.status,
        stdout: result.stdout,
        stderr: result.stderr,
        calls,
        verbs: calls.map(verb),
        events,
      };
    };
    const sources = '<ubuntu-parts>';

    // HS2-QXX81G: download first (no dpkg runs), then install from the cache.
    const first = run([0, 0, 0]);
    assert.equal(first.status, 0);
    assert.deepEqual(first.calls, [
      `${sources} update`,
      `${sources} install -y --download-only libdav1d-dev nasm`,
      `${sources} install -y libdav1d-dev nasm`,
    ]);

    const retried = run([0, 100, 0, 0, 0]);
    assert.match(retried.stdout, /Ubuntu apt sources: \S+\/azure-ubuntu\.sources\n/u);
    assert.doesNotMatch(retried.stdout, /microsoft/u);
    assert.equal(retried.stderr.match(/::warning::/gu)?.length, 1);
    assert.deepEqual(
      { status: retried.status, verbs: retried.verbs },
      { status: 0, verbs: ['update', 'download', 'update', 'download', 'install'] },
    );
    assert.deepEqual(run([100, 0, 0, 0]).verbs, ['update', 'update', 'download', 'install']);
    // A failed install from the cache retries the whole attempt too.
    assert.deepEqual(run([0, 0, 100, 0, 0, 0]).verbs, [
      'update',
      'download',
      'install',
      'update',
      'download',
      'install',
    ]);

    const exhausted = run([0, 100, 0, 100, 0, 100]);
    assert.equal(exhausted.status, 1);
    assert.deepEqual(exhausted.verbs, ['update', 'download', 'update', 'download', 'update', 'download']);
    assert.match(exhausted.stderr, /::error::apt-get install failed after three bounded attempts: libdav1d-dev nasm/u);
    assert.equal(exhausted.stderr.match(/::warning::/gu)?.length, 3);

    // HS2-QXX81G: a download that outlasts the bound is reaped, the locks are awaited, and it retries once.
    const slow = run([0, 'hang', 0, 0, 0]);
    assert.equal(slow.status, 0, slow.stderr);
    assert.deepEqual(slow.events, ['update', 'download', 'reap', 'locks', 'update', 'download', 'install']);
    assert.match(
      slow.stderr,
      /::warning::apt-get download timed out after 1s on attempt 1; waiting for apt to release its locks/u,
    );
    assert.doesNotMatch(slow.stderr, /::error::/u);

    // A second timeout ends the step instead of retrying again.
    const twice = run([0, 'hang', 0, 'hang']);
    assert.equal(twice.status, 124);
    assert.deepEqual(twice.events, ['update', 'download', 'reap', 'locks', 'update', 'download']);
    assert.match(
      twice.stderr,
      /::error::apt-get download timed out after 1s again on attempt 2; not retrying a second timeout/u,
    );

    // Locks that never clear end the step after the bounded wait, without a retry.
    const held = run([0, 'hang', 0, 0, 0], undefined, undefined, {
      APT_RETRY_LOCK_CMD: 'echo locks >> "$FAKE_DIR/events"; exit 0',
    });
    assert.equal(held.status, 124);
    assert.deepEqual(held.events, ['update', 'download', 'reap', 'locks', 'locks']);
    assert.match(held.stderr, /::error::apt and dpkg locks still held 1s after the timeout; not retrying/u);

    // An install (dpkg) timeout repairs the interrupted dpkg run before the retry.
    const dpkgTimeout = run([0, 0, 'hang', 0, 0, 0]);
    assert.equal(dpkgTimeout.status, 0, dpkgTimeout.stderr);
    assert.deepEqual(dpkgTimeout.events, [
      'update',
      'download',
      'install',
      'reap',
      'locks',
      'dpkg --configure -a',
      'update',
      'download',
      'install',
    ]);
    const unrepaired = run([0, 0, 'hang', 0, 0, 0], undefined, undefined, { FAKE_DPKG_CODE: '1' });
    assert.equal(unrepaired.status, 124);
    assert.deepEqual(unrepaired.events, ['update', 'download', 'install', 'reap', 'locks', 'dpkg --configure -a']);
    assert.match(unrepaired.stderr, /::error::dpkg --configure -a did not repair the interrupted install/u);

    // HS2-5ZM1TR: with no Ubuntu archive file, the system sources are used, with a warning.
    const bare = join(dir, 'bare-apt');
    mkdirSync(join(bare, 'sources.list.d'), { recursive: true });
    const fallback = run([0, 0, 0], ['nasm'], bare);
    assert.equal(fallback.status, 0);
    assert.deepEqual(fallback.calls, ['update', 'install -y --download-only nasm', 'install -y nasm']);
    assert.match(fallback.stderr, /::warning::No Ubuntu archive source found/u);

    const empty = run([], []);
    assert.equal(empty.status, 2);
    assert.deepEqual(empty.calls, []);
  },
);

// HS2-QXX81G: the reaper never signals dpkg, and every lock the retry needs is awaited.
test('HS2-QXX81G reaps only apt processes and waits on every apt and dpkg lock', ROOT_TEST_OPTIONS, () => {
  const text = readFileSync(new URL('../.github/scripts/apt-install-retry.sh', import.meta.url), 'utf8');
  const reaper = text.slice(text.indexOf('reap_apt() {'), text.indexOf('# Wait, bounded'));
  assert.match(reaper, /pkill "-\$signal" -x apt-get/u);
  assert.match(reaper, /pkill "-\$signal" -f '\^\/usr\/lib\/apt\/methods\/'/u);
  assert.doesNotMatch(reaper, /pkill[^\n]*dpkg/u);
  const locks = text.match(/^locks=\((.*)\)$/mu)?.[1].split(' ');
  assert.deepEqual(locks, [
    '/var/lib/dpkg/lock-frontend',
    '/var/lib/dpkg/lock',
    '/var/cache/apt/archives/lock',
    '/var/lib/apt/lists/lock',
  ]);
  // Defaults: a 120 s lock wait and 480 s per command; the 30-minute step bound caps the worst case.
  assert.match(text, /lock_wait_seconds=\$\{APT_RETRY_LOCK_WAIT_SECONDS:-120\}/u);
  assert.match(text, /attempt_seconds=\$\{APT_RETRY_ATTEMPT_SECONDS:-480\}/u);
});

// HS2-RHH42B: the per-commit gate and Platforms install through the same retry helper.
test('HS2-RHH42B leaves no single-shot apt-get install in ci.yml or platforms.yml', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  // platforms.yml also installs native libraries for the ticket reporter (HS2-C6P32J).
  const expected = { 'ci.yml': 5, 'platforms.yml': 4 };
  for (const [name, text] of [
    ['ci.yml', ci],
    ['platforms.yml', workflow],
  ]) {
    const raw = text.split('\n').filter((line) => /\bapt-get\s+(\S+\s+)*(install|update)\b/u.test(line));
    // Comments may name apt-get; no command line may run it.
    assert.deepEqual(
      raw.filter((line) => !line.trimStart().startsWith('#')),
      [],
      `${name}: install apt packages through .github/scripts/apt-install-retry.sh`,
    );
    assert.doesNotMatch(text, /^\s+[^#\n]*\bsudo apt(-get)? /mu, `${name}: no direct sudo apt command`);
    const steps = text
      .split(/\n(?= {6}- name: )/u)
      .filter((step) => step.includes(aptRetry) || step.includes(avifStep));
    assert.equal(
      steps.length,
      expected[name],
      `${name}: every apt step uses the retry helper directly or through the action`,
    );
    for (const step of steps) {
      // The helper bounds each command; the step bound caps three attempts and the backoff.
      assert.match(step, /\n {8}timeout-minutes: 30\n/u, `${name}: ${step.split('\n')[0].trim()} has a step bound`);
      if (!step.includes(avifStep)) assert.match(step, /bash \.github\/scripts\/apt-install-retry\.sh [a-z0-9]/u);
    }
  }
  // The check job's Secret Service packages install with its native step, before the tests.
  const check = ci.slice(ci.indexOf('\n  check:'), ci.indexOf('\n  windows-cfg:'));
  const install = check.indexOf(avifStep);
  assert.ok(install > 0 && install < check.indexOf('cargo nextest run --all-features'));
  assert.match(check, /extra-packages: zsh libsecret-tools gnome-keyring dbus-user-session\n/u);
});

test('HS2-63ZK8W builds the canonical isolated fixtures before the required WebKit cases', ROOT_TEST_OPTIONS, () => {
  const scripts = JSON.parse(readFileSync(new URL('../clients/web/package.json', import.meta.url), 'utf8')).scripts;
  const build = scripts['test:fixtures'];
  assert.match(build, /^cd \.\.\/\.\. && cargo build /u);
  for (const name of ['hotsheet-cli', 'hotsheet-server', 'hotsheet-terminals']) assert.ok(build.includes(`-p ${name}`));
  assert.ok(build.includes('--bins --features hotsheet-aitools/test-permission-vault'));
  assert.equal(scripts['test:e2e'], 'npm run test:fixtures && playwright test');

  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const job = ci.match(/ {2}webkit-popup:[\s\S]*?(?=\n {2}check:)/u)?.[0] ?? '';
  assert.ok(job.includes('rustup show'));
  assert.ok(job.includes('actions/cache@v5'));
  assert.ok(job.includes("hashFiles('**/Cargo.lock')"));
  // HS2-CVTKX7: the named WebKit step delegates its package set to the HS2-MPS1DT action.
  const avifSteps = job.split(/\n {6}- /u).filter((step) => step.includes(avifStep));
  assert.equal(avifSteps.length, 1);
  assert.match(
    avifSteps[0],
    /^name: Install native fixture build dependencies\n {8}timeout-minutes: 30\n {8}uses: [^\n]+\n {8}with:\n {10}pipefail: 'false'\n/u,
  );
  assert.equal(job.match(/run: npm run test:fixtures/gu)?.length ?? 0, 1, 'build isolated fixtures exactly once');
  assert.ok(job.indexOf('Install native fixture build dependencies') < job.indexOf('run: npm run test:fixtures'));
  const avif = readFileSync(new URL(`../${avifAction}/action.yml`, import.meta.url), 'utf8');
  assert.ok(avif.includes('using: composite'));
  assert.ok(avif.includes(`${aptRetry} libdav1d-dev meson ninja-build cmake nasm`));
  assert.ok(
    job.indexOf('run: npm run test:fixtures') < job.indexOf('run: npm run test:ci:webkit'),
    'build isolated fixtures before required WebKit cases',
  );
  // HS2-N0W6GX: the grown WebKit suite needs a 10-minute deadline. HS2-B0VRFA: it runs as two
  // shards, each with that same deadline, so the set never outgrows one step's cap.
  assert.match(job, /timeout-minutes: 10\n\s+run: npm run test:ci:webkit -- --shard=1\/2 --reporter=line\n/u);
  assert.match(job, /timeout-minutes: 10\n\s+run: npm run test:ci:webkit -- --shard=2\/2 --reporter=line\n/u);
  assert.equal(job.match(/run: npm run test:ci:webkit/gu)?.length ?? 0, 2, 'exactly two WebKit shard steps');
});

test('HS2-M6VHW4 full browser shards build every canonical fixture package', ROOT_TEST_OPTIONS, () => {
  const scripts = JSON.parse(readFileSync(new URL('../clients/web/package.json', import.meta.url), 'utf8')).scripts;
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const job = ci.match(/\n {2}browser-full:[\s\S]*?(?=\n {2}[a-z][a-z-]*:)/u)?.[0] ?? '';
  const builds = [...job.matchAll(/\n {8}run: (cargo build[^\n]+)\n/gu)];
  assert.equal(builds.length, 1, 'build the shared fixture set once per shard');
  const build = builds[0][1];
  const packages = (command) => [...command.matchAll(/(?:^|\s)-p ([a-z0-9-]+)/gu)].map((match) => match[1]).sort();
  assert.deepEqual(packages(build), packages(scripts['test:fixtures']), 'a clean shard needs every fixture owner');
  assert.ok(build.includes('--bins --features hotsheet-aitools/test-permission-vault'));
  assert.ok(job.indexOf(build) < job.indexOf('name: Run shard '), 'build before real-server flows');
});

test(
  'HS2-4DWH0H reserves the WebKit test deadline after bounded setup and fixture compilation',
  ROOT_TEST_OPTIONS,
  () => {
    const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
    const job = ci.match(/ {2}webkit-popup:[\s\S]*?(?=\n {2}check:)/u)?.[0] ?? '';
    const jobMinutes = Number(job.match(/\n {4}timeout-minutes: (\d+)\n/u)?.[1]);
    const steps = job.split(/\n {6}- /u);
    const budgets = [
      'Install native fixture build dependencies',
      'Install Playwright WebKit and Linux dependencies',
      'Build isolated browser fixtures',
      'Verify popup anchor recovery in WebKit',
    ].map((name) => {
      const step = steps.find((entry) => entry.startsWith(`name: ${name}\n`)) ?? '';
      const minutes = Number(step.match(/\n {8}timeout-minutes: (\d+)\n/u)?.[1]);
      assert.ok(Number.isInteger(minutes) && minutes > 0, `${name} has an explicit finite budget`);
      return minutes;
    });
    assert.equal(budgets[3], 10, 'setup must not expand the browser test deadline');
    assert.ok(
      jobMinutes >= budgets.reduce((total, minutes) => total + minutes, 0) + 10,
      'the job allows every phase budget plus checkout, caches, npm and reporting overhead',
    );
  },
);

test(
  'HS2-MPS1DT shares Linux AVIF setup with each caller’s original package order and exit status',
  ROOT_TEST_OPTIONS,
  (t) => {
    const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
    const action = readFileSync(new URL(`../${avifAction}/action.yml`, import.meta.url), 'utf8');
    const base = ['libdav1d-dev', 'meson', 'ninja-build', 'cmake', 'nasm'];
    const secretService = 'libsecret-tools gnome-keyring dbus-user-session';
    const webkit = 'libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev patchelf';
    const archive = 'Prefer the Ubuntu archive for Playwright dependencies';
    const decoder = 'Install the AVIF decoder';
    const fixture = 'Install native fixture build dependencies';
    const linux = "matrix.os == 'linux'";
    const callers = [
      {
        source: ci,
        job: 'webkit-popup',
        name: fixture,
        after: archive,
        before: 'Install Playwright WebKit and Linux dependencies',
      },
      {
        source: ci,
        job: 'check',
        name: decoder,
        after: 'Install cargo-nextest',
        before: 'Format',
        extras: `zsh ${secretService}`,
      },
      {
        source: ci,
        job: 'coverage',
        name: decoder,
        after: 'Install cargo-llvm-cov + nextest',
        before: 'Install git-filter-repo for compaction tests',
        extras: secretService,
      },
      {
        source: ci,
        job: 'browser-full',
        name: decoder,
        after: archive,
        before: 'Build the isolated binaries that the real-server flows spawn',
        extras: secretService,
      },
      {
        source: ci,
        job: 'live-server-suites',
        name: decoder,
        after: archive,
        before: 'Build the CLI, server and migrate binaries the suites spawn',
      },
      {
        source: workflow,
        job: 'core',
        name: 'Install native build and Secret Service dependencies (Linux)',
        after: 'Install cargo-nextest',
        before: 'Install native build dependencies (macOS)',
        condition: linux,
        extras: secretService,
        pipefail: true,
      },
      {
        source: workflow,
        job: 'tauri',
        name: 'Install native build and WebKitGTK dependencies (Linux)',
        after: 'Install cargo-nextest',
        before: 'Install native build dependencies (macOS)',
        condition: linux,
        extras: webkit,
        pipefail: true,
      },
      {
        source: workflow,
        job: 'failure-tickets',
        name: fixture,
        after: 'Prepare identifier-only ticket updates',
        before: 'Build the headless Hot Sheet CLI',
        condition: "steps.access.outputs.ready == 'true'",
      },
    ];
    assert.match(action, /^ {2}using: composite$/mu);
    assert.ok(action.includes("shell: ${{ inputs.pipefail == 'false' && 'bash -e {0}' || 'bash' }}"));
    assert.ok(action.includes('HOTSHEET_AVIF_EXTRA_PACKAGES: ${{ inputs.extra-packages }}'));
    assert.match(action, /extra-packages:\n {4}description: [^\n]+\n {4}default: ''\n/u);
    assert.match(action, /pipefail:\n {4}description: [^\n]+\n {4}default: 'true'\n/u);
    const script = action.split('      run: |\n')[1];
    assert.ok(script, 'the action runs the apt retry helper');

    const sandbox = process.platform === 'win32' ? null : mkdtempSync(join(tmpdir(), 'hotsheet-avif-action-'));
    if (sandbox) {
      t.after(() => rmSync(sandbox, { recursive: true, force: true }));
      const stub = join(sandbox, '.github/scripts/apt-install-retry.sh');
      mkdirSync(dirname(stub), { recursive: true });
      writeFileSync(stub, 'printf "%s\\n" "$@"\nexit "$HOTSHEET_FAKE_APT_STATUS"\n');
    }

    for (const { source, job, name, after, before, condition, extras = '', pipefail = false } of callers) {
      const section = source.split(/\n(?= {2}[a-z][a-z0-9-]*:\n)/u).find((part) => part.startsWith(`  ${job}:\n`));
      assert.ok(section, job);
      const start = section.indexOf(`      - name: ${name}\n`);
      const checkout = section.indexOf('uses: actions/checkout@');
      const previous = section.indexOf(`      - name: ${after}\n`);
      assert.ok(checkout >= 0 && checkout < start, `${job}: checkout precedes the local action`);
      assert.ok(previous >= 0 && previous < start, job);
      assert.ok(start < section.indexOf(`      - name: ${before}\n`), job);
      const step = section
        .slice(start)
        .match(/^.*\n(?: {8,}[^\n]+\n)*/u)?.[0]
        .trimEnd()
        .split('\n')
        .filter((line) => !line.trimStart().startsWith('#'))
        .join('\n');
      const options = [
        ...(extras ? [`          extra-packages: ${extras}`] : []),
        ...(pipefail ? [] : ["          pipefail: 'false'"]),
      ];
      assert.equal(
        step,
        [
          `      - name: ${name}`,
          ...(condition ? [`        if: ${condition}`] : []),
          '        timeout-minutes: 30',
          `        ${avifStep}`,
          ...(options.length ? ['        with:', ...options] : []),
        ].join('\n'),
        job,
      );
      if (!sandbox) continue;

      const callerPackages = step.match(/^ {10}extra-packages: (.*)$/mu)?.[1] ?? '';
      const flags = step.includes("pipefail: 'false'") ? ['-e'] : ['--noprofile', '--norc', '-eo', 'pipefail'];
      for (const status of [0, 100]) {
        const result = spawnSync('bash', [...flags, '-c', script], {
          cwd: sandbox,
          encoding: 'utf8',
          env: {
            ...process.env,
            HOTSHEET_AVIF_EXTRA_PACKAGES: callerPackages,
            HOTSHEET_FAKE_APT_STATUS: String(status),
          },
        });
        assert.equal(result.status, status, `${job}: ${result.stderr}`);
        assert.deepEqual(result.stdout.trimEnd().split('\n'), [...base, ...(extras ? extras.split(' ') : [])], job);
      }
    }
  },
);

test('HS2-TK1XRE shares the Linux font step and preserves each caller', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const actionPath = '.github/actions/pin-linux-browser-font';
  const action = readFileSync(new URL(`../${actionPath}/action.yml`, import.meta.url), 'utf8');
  const uses = `        uses: ./${actionPath}`;
  const platformStep = "Pin the browsers' UI font to Liberation Sans (Linux)";
  const section = (text, from, to) => text.slice(text.indexOf(`\n  ${from}:`), text.indexOf(`\n  ${to}:`));
  const callers = [
    {
      job: section(ci, 'browser-full', 'browser-full-report'),
      name: "Pin the browsers' UI font to metric-compatible Liberation Sans",
      before: 'Plan shard ',
      install: 'npx playwright install --with-deps chromium webkit',
      options: ['        with:', "          pipefail: 'false'"],
      condition: [],
    },
    {
      job: section(workflow, 'core', 'browsers'),
      name: platformStep,
      before: 'Web client lint, typecheck, unit tests, and production build',
      options: [],
      condition: ["        if: ${{ !cancelled() && steps.browsers.outcome == 'success' && matrix.os == 'linux' }}"],
    },
    {
      job: section(workflow, 'browsers', 'browser-report'),
      name: platformStep,
      before: 'Download the browser fixture binaries',
      options: [],
      condition: ["        if: matrix.os == 'linux'"],
    },
  ];
  assert.match(action, /^ {2}using: composite$/mu);
  assert.match(action, /^ {4}default: 'true'$/mu);
  assert.ok(action.includes("shell: ${{ inputs.pipefail == 'false' && 'bash -e {0}' || 'bash' }}"));
  assert.deepEqual(
    action
      .split('      run: |\n')[1]
      ?.trim()
      .split('\n')
      .map((line) => line.trim()),
    [
      'bash .github/scripts/apt-install-retry.sh fonts-liberation',
      'mkdir -p ~/.config/fontconfig',
      'cp .github/fontconfig/fonts.conf ~/.config/fontconfig/fonts.conf',
      "fc-match system-ui | grep -q 'Liberation Sans'",
    ],
  );
  assert.doesNotMatch(ci + workflow, /apt-install-retry\.sh fonts-liberation/u);
  for (const { job, name, before, install = platformsPlaywrightStep, options, condition } of callers) {
    const header = `      - name: ${name}`;
    const font = job.indexOf(header);
    const checkout = job.indexOf('uses: actions/checkout@');
    const installBrowsers = job.indexOf(install);
    assert.ok(checkout >= 0 && checkout < installBrowsers && installBrowsers < font, name);
    assert.ok(font < job.indexOf(`      - name: ${before}`), name);
    const step = job
      .slice(font)
      .match(/^.*\n(?: {8,}[^\n]+\n)*/u)?.[0]
      .trimEnd();
    assert.equal(step, [header, ...condition, '        timeout-minutes: 30', uses, ...options].join('\n'));
  }
});

test('HS2-RM28SF preserves Git-filter-repo callers and virtual environment behavior', ROOT_TEST_OPTIONS, (t) => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const actionPath = '.github/actions/install-git-filter-repo';
  const action = readFileSync(new URL(`../${actionPath}/action.yml`, import.meta.url), 'utf8');
  const callers = [
    { source: ci, job: 'check', after: 'Clippy', before: 'Test', nativePython3: true },
    {
      source: ci,
      job: 'coverage',
      after: 'Install the AVIF decoder',
      before: 'Collect Rust coverage',
      nativePython3: true,
    },
    {
      source: workflow,
      job: 'core',
      after: 'Select clang-cl for aws-lc-sys assembly (Windows arm64)',
      before: 'Set up Node',
      nativePython3: false,
    },
  ];
  assert.match(action, /^ {2}using: composite$/mu);
  assert.match(action, /python3-bin:\n {4}description: [^\n]+\n {4}default: 'false'\n/u);
  assert.ok(action.includes("shell: ${{ inputs.python3-bin == 'true' && 'bash -e {0}' || 'bash' }}"));
  assert.ok(action.includes('HOTSHEET_FILTER_REPO_PYTHON3_BIN: ${{ inputs.python3-bin }}'));
  const script = action.split('      run: |\n')[1];
  assert.ok(script, 'the action runs the pinned installer');
  assert.equal((ci + workflow).split(`uses: ./${actionPath}`).length - 1, callers.length);
  for (const { source, job, after, before, nativePython3 } of callers) {
    const section = source.split(/\n(?= {2}[a-z][a-z0-9-]*:\n)/u).find((part) => part.startsWith(`  ${job}:\n`));
    assert.ok(section, job);
    const header = '      - name: Install git-filter-repo for compaction tests\n';
    const start = section.indexOf(header);
    const previous = section.indexOf(`      - name: ${after}\n`);
    const checkout = section.indexOf('uses: actions/checkout@');
    assert.ok(checkout >= 0 && checkout < previous && previous < start, job);
    assert.ok(start < section.indexOf(`      - name: ${before}\n`), job);
    const step = section
      .slice(start)
      .match(/^.*\n(?: {8,}[^\n]+\n)*/u)?.[0]
      .trimEnd();
    assert.equal(
      step,
      [
        header.trimEnd(),
        `        uses: ./${actionPath}`,
        ...(nativePython3 ? ['        with:', "          python3-bin: 'true'"] : []),
      ].join('\n'),
      job,
    );
  }
  if (process.platform === 'win32') return;

  const sandbox = mkdtempSync(join(tmpdir(), 'hotsheet-filter-repo-action-'));
  t.after(() => rmSync(sandbox, { recursive: true, force: true }));
  const fakePip = join(sandbox, 'fake pip');
  const fakePython = `#!/bin/bash
printf '%s\\n' "$0" "$@" >> "$HOTSHEET_INSTALL_LOG"
if [ "$HOTSHEET_VENV_STATUS" -ne 0 ]; then exit "$HOTSHEET_VENV_STATUS"; fi
bin="$3/$HOTSHEET_VENV_LAYOUT"
/bin/mkdir -p "$bin"
/bin/cp "$HOTSHEET_FAKE_PIP" "$bin/pip"
/bin/cp "$HOTSHEET_FAKE_PIP" "$bin/python"
`;
  writeFileSync(
    fakePip,
    `#!/bin/bash
printf '%s\\n' "$0" "$@" >> "$HOTSHEET_INSTALL_LOG"
/bin/cat "$GITHUB_PATH" >> "$HOTSHEET_INSTALL_LOG"
exit "$HOTSHEET_PIP_STATUS"
`,
    { mode: 0o755 },
  );
  const cases = [
    {
      name: 'CI prefers its explicit python3',
      nativePython3: true,
      commands: ['python', 'python3'],
      selected: 'python3',
      layout: 'bin',
    },
    {
      name: 'Platforms prefers python',
      nativePython3: false,
      commands: ['python', 'python3'],
      selected: 'python',
      layout: 'bin',
    },
    {
      name: 'Platforms falls back to python3',
      nativePython3: false,
      commands: ['python3'],
      selected: 'python3',
      layout: 'bin',
    },
    {
      name: 'Platforms supports the Windows venv layout',
      nativePython3: false,
      commands: ['python'],
      selected: 'python',
      layout: 'Scripts',
    },
  ];
  for (const { name, nativePython3, commands, selected, layout } of cases) {
    for (const [venvStatus, pipStatus] of [
      [0, 0],
      [37, 0],
      [0, 63],
    ]) {
      const fixture = mkdtempSync(join(sandbox, 'caller-'));
      const tools = join(fixture, 'owned tools');
      mkdirSync(tools);
      for (const command of commands) writeFileSync(join(tools, command), fakePython, { mode: 0o755 });
      const runner = join(fixture, 'runner temp');
      const venv = join(runner, 'git-filter-repo');
      const bin = join(venv, layout);
      const githubPath = join(fixture, 'github path');
      const log = join(fixture, 'calls');
      writeFileSync(githubPath, 'existing path\n');
      const flags = nativePython3 ? ['-e'] : ['--noprofile', '--norc', '-eo', 'pipefail'];
      const result = spawnSync('/bin/bash', [...flags, '-c', script], {
        cwd: fixture,
        encoding: 'utf8',
        env: {
          PATH: tools,
          RUNNER_TEMP: runner,
          GITHUB_PATH: githubPath,
          HOTSHEET_FILTER_REPO_PYTHON3_BIN: String(nativePython3),
          HOTSHEET_INSTALL_LOG: log,
          HOTSHEET_FAKE_PIP: fakePip,
          HOTSHEET_VENV_LAYOUT: layout,
          HOTSHEET_VENV_STATUS: String(venvStatus),
          HOTSHEET_PIP_STATUS: String(pipStatus),
        },
      });
      const status = venvStatus || pipStatus;
      assert.equal(result.status, status, `${name}: ${result.stderr}`);
      assert.deepEqual(
        readFileSync(log, 'utf8').trimEnd().split('\n'),
        [
          join(tools, selected),
          '-m',
          'venv',
          venv,
          ...(venvStatus
            ? []
            : [
                join(bin, nativePython3 ? 'pip' : 'python'),
                ...(nativePython3 ? [] : ['-m', 'pip']),
                'install',
                'git-filter-repo==2.47.0',
                'existing path',
              ]),
        ],
        name,
      );
      assert.equal(readFileSync(githubPath, 'utf8'), status ? 'existing path\n' : `existing path\n${bin}\n`, name);
    }
  }
});

test(
  'HS2-SWNXDX preserves the two Platforms Playwright install steps and their Bash retry outcomes',
  ROOT_TEST_OPTIONS,
  (t) => {
    const action = readFileSync(new URL(`../${platformsPlaywrightAction}/action.yml`, import.meta.url), 'utf8');
    const script = action.split('      run: |\n')[1];
    assert.ok(script, 'the action runs the Platforms installer');
    assert.match(action, /^ {2}using: composite$/mu);
    assert.match(action, /\n {6}shell: bash\n {6}working-directory: clients\/web\n/u);
    assert.doesNotMatch(action, /^inputs:/mu);
    assert.equal(workflow.split(platformsPlaywrightStep).length - 1, 2);
    for (const job of ['core', 'browsers']) {
      const section = workflow.split(/\n(?= {2}[a-z][a-z0-9-]*:\n)/u).find((part) => part.startsWith(`  ${job}:\n`));
      assert.ok(section, job);
      const header = '      - name: Install Playwright Chromium, WebKit, and their dependencies\n';
      const start = section.indexOf(header);
      const checkout = section.indexOf('uses: actions/checkout@');
      const archive = section.indexOf('      - name: Prefer the Ubuntu archive for Playwright dependencies\n');
      const font = section.indexOf("      - name: Pin the browsers' UI font to Liberation Sans (Linux)\n");
      assert.ok(checkout >= 0 && checkout < archive && archive < start && start < font, job);
      const step = section
        .slice(start)
        .match(/^.*\n(?: {8,}[^\n]+\n)*/u)?.[0]
        .trimEnd();
      assert.equal(
        step,
        [
          header.trimEnd(),
          ...(job === 'core'
            ? ['        id: browsers', "        if: ${{ !cancelled() && steps.ready.outcome == 'success' }}"]
            : []),
          '        timeout-minutes: 30',
          `        ${platformsPlaywrightStep}`,
        ].join('\n'),
        job,
      );
    }
    if (process.platform === 'win32') return;

    const sandbox = mkdtempSync(join(tmpdir(), 'hotsheet-platform-playwright-'));
    t.after(() => rmSync(sandbox, { recursive: true, force: true }));
    const fakeBin = join(sandbox, 'owned tools');
    const web = join(sandbox, 'clients/web');
    mkdirSync(fakeBin);
    mkdirSync(web, { recursive: true });
    writeFileSync(join(web, 'owned-web-fixture'), '');
    writeFileSync(
      join(fakeBin, 'npx'),
      `#!/bin/bash
[ -f owned-web-fixture ] || exit 98
{ printf 'npx'; printf ' <%s>' "$@"; printf '\\n'; } >> "$HOTSHEET_INSTALL_LOG"
attempt=0
if [ -f "$HOTSHEET_INSTALL_COUNT" ]; then read -r attempt < "$HOTSHEET_INSTALL_COUNT"; fi
printf '%s\\n' "$((attempt + 1))" > "$HOTSHEET_INSTALL_COUNT"
read -r -a codes <<< "$HOTSHEET_NPX_STATUSES"
exit "\${codes[$attempt]:-99}"
`,
      { mode: 0o755 },
    );
    writeFileSync(
      join(fakeBin, 'sleep'),
      `#!/bin/bash
{ printf 'sleep'; printf ' <%s>' "$@"; printf '\\n'; } >> "$HOTSHEET_INSTALL_LOG"
exit "$HOTSHEET_SLEEP_STATUS"
`,
      { mode: 0o755 },
    );
    const install = 'npx <playwright> <install> <--with-deps> <chromium> <webkit>';
    const cases = [
      { name: 'immediate success', codes: '0', events: [install], warnings: 0, status: 0 },
      { name: 'transient failure', codes: '20 0', events: [install, 'sleep <15>', install], warnings: 1, status: 0 },
      {
        name: 'Platforms retries timeout-like statuses',
        codes: '124 137 0',
        events: [install, 'sleep <15>', install, 'sleep <30>', install],
        warnings: 2,
        status: 0,
      },
      {
        name: 'exhausted attempts keep the final delay',
        codes: '2 3 7',
        events: [install, 'sleep <15>', install, 'sleep <30>', install, 'sleep <45>'],
        warnings: 3,
        status: 1,
      },
      {
        name: 'sleep failure keeps Bash exit behavior',
        codes: '2 0',
        events: [install, 'sleep <15>'],
        warnings: 1,
        sleepStatus: 29,
        status: 29,
      },
    ];
    for (const { name, codes, events, warnings, sleepStatus = 0, status } of cases) {
      const attempt = mkdtempSync(join(sandbox, 'case-'));
      const log = join(attempt, 'calls');
      const outcome = spawnSync('/bin/bash', ['--noprofile', '--norc', '-eo', 'pipefail', '-c', script], {
        cwd: web,
        encoding: 'utf8',
        env: {
          PATH: fakeBin,
          HOTSHEET_INSTALL_LOG: log,
          HOTSHEET_INSTALL_COUNT: join(attempt, 'attempts'),
          HOTSHEET_NPX_STATUSES: codes,
          HOTSHEET_SLEEP_STATUS: String(sleepStatus),
        },
      });
      assert.equal(outcome.status, status, `${name}: ${outcome.stderr}`);
      assert.deepEqual(readFileSync(log, 'utf8').trimEnd().split('\n'), events, name);
      const messages = Array.from(
        { length: warnings },
        (_, index) => `::warning::Playwright install attempt ${index + 1} failed`,
      );
      if (warnings === 3) messages.push('::error::Playwright install failed after three bounded attempts');
      assert.equal(outcome.stdout, messages.length ? `${messages.join('\n')}\n` : '', name);
    }
  },
);

// HS2-V01C3H: diagnose transient native network changes without changing browser test outcomes.
test('HS2-V01C3H keeps macOS network evidence separate and uploads even recovered retries', ROOT_TEST_OPTIONS, () => {
  assert.match(
    workflow,
    /if \[ "\$\{\{ matrix\.os \}\}" = "macos" \]; then\s+witness=\(bash \.\.\/\.\.\/scripts\/macos-browser-network-witness\.sh/,
  );
  assert.match(
    workflow,
    /Upload sanitized macOS network notification timings\s+if: \$\{\{ always\(\) && matrix\.os == 'macos' \}\}/,
  );
  assert.match(workflow, /name: platform-macos-network-events-\$\{\{ matrix\.target \}\}-\$\{\{ matrix\.shard \}\}/);
  assert.match(workflow, /path: \$\{\{ runner\.temp \}\}\/macos-network-events\.jsonl/);
});

test(
  'HS2-V01C3H native network observer emits bounded categories and preserves a child failure',
  { ...ROOT_TEST_OPTIONS, skip: process.platform !== 'darwin' },
  () => {
    const directory = mkdtempSync(join(tmpdir(), 'hs2-v01c3h-'));
    const output = join(directory, 'events.jsonl');
    const observer = join(directory, 'observer');
    const wrapper = fileURLToPath(new URL('./macos-browser-network-witness.sh', import.meta.url));
    const source = fileURLToPath(new URL('./macos-network-notifications.swift', import.meta.url));
    try {
      const compiled = spawnSync('xcrun', ['swiftc', source, '-o', observer], { encoding: 'utf8' });
      assert.equal(compiled.status, 0, compiled.stderr);
      const synthetic = spawnSync(observer, ['--self-test'], { encoding: 'utf8', maxBuffer: 2 * 1024 * 1024 });
      assert.equal(synthetic.status, 0, synthetic.stderr);
      const events = synthetic.stdout.trim().split('\n').map(JSON.parse);
      assert.equal(events.length, 4097);
      assert.deepEqual(events[0].counts, { global_ipv4: 1, interface_link: 1, service_dns: 1, other: 1 });
      assert.equal(events.at(-1).event, 'notification-limit-reached');
      assert.doesNotMatch(synthetic.stdout, /synthetic-interface|synthetic-service|unexpected-synthetic-key/);
      assert.ok(events.every((event) => Number.isFinite(Date.parse(event.utc)) && event.observer_elapsed_ms >= 0));
      const run = spawnSync('bash', [wrapper, output, 'bash', '-c', 'exit 17'], { encoding: 'utf8' });
      assert.equal(run.status, 17, run.stderr);
      const actual = readFileSync(output, 'utf8').trim().split('\n').map(JSON.parse);
      assert.equal(actual[0].event, 'ready');
      assert.ok(actual.some((event) => event.event === 'browser-command-start'));
      assert.equal(actual.find((event) => event.event === 'browser-command-end').exit_code, 17);
      assert.equal(actual.at(-1).event, 'observer-stopped');
      assert.equal(existsSync(`${output}.observer`), false);

      const fakeBin = join(directory, 'bin');
      mkdirSync(fakeBin);
      writeFileSync(join(fakeBin, 'xcrun'), '#!/bin/bash\nexit 1\n', { mode: 0o700 });
      const noObserver = spawnSync('bash', [wrapper, output, 'bash', '-c', 'exit 29'], {
        env: { ...process.env, PATH: `${fakeBin}:${process.env.PATH}` },
        encoding: 'utf8',
      });
      assert.equal(noObserver.status, 29, noObserver.stderr);
      const unavailable = readFileSync(output, 'utf8').trim().split('\n').map(JSON.parse);
      assert.equal(unavailable[0].event, 'observer-compile-failed');
      assert.equal(unavailable.find((event) => event.event === 'browser-command-end').exit_code, 29);
      assert.equal(unavailable.at(-1).event, 'observer-stopped');
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  },
);
