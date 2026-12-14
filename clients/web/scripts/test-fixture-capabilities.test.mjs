import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import { launchOnce } from './first-launch.mjs';
import { assertFixtureCli, assertFixtureServer } from './test-fixture-capabilities.mjs';

const noWarm = () => {};

describe('Playwright Cargo fixture target (HS2-9GT7AQ)', () => {
  it.each(['default', 'absolute', 'relative'])(
    'builds the %s target from the checkout root',
    (mode) => {
      const root = realpathSync(fileURLToPath(new URL('../../../', import.meta.url)));
      const scratch = mkdtempSync(join(tmpdir(), 'hs2-fixture-cargo-'));
      try {
        const probe = join(scratch, 'cargo-probe.cjs');
        const resultFile = join(scratch, 'cargo-result.json');
        writeFileSync(
          probe,
          `const { writeFileSync } = require('node:fs');
const { resolve } = require('node:path');
writeFileSync(process.env.HS2_CARGO_RESULT, JSON.stringify({
  cwd: process.cwd(),
  target: resolve(process.env.CARGO_TARGET_DIR ?? resolve(process.env.HS2_CARGO_WORKSPACE, 'target')),
}));`,
        );
        const windows = process.platform === 'win32';
        writeFileSync(
          join(scratch, windows ? 'cargo.cmd' : 'cargo'),
          windows
            ? '@"%HS2_CARGO_NODE%" "%HS2_CARGO_PROBE%"\r\n'
            : '#!/bin/sh\nexec "$HS2_CARGO_NODE" "$HS2_CARGO_PROBE"\n',
          { mode: 0o755 },
        );
        const environment = {
          ...process.env,
          PATH: `${scratch}${delimiter}${process.env.PATH}`,
          HS2_CARGO_NODE: process.execPath,
          HS2_CARGO_PROBE: probe,
          HS2_CARGO_RESULT: resultFile,
          HS2_CARGO_WORKSPACE: root,
        };
        const target = mode === 'absolute' ? join(scratch, 'native output') : 'native output';
        if (mode === 'default') delete environment.CARGO_TARGET_DIR;
        else environment.CARGO_TARGET_DIR = target;
        const run = spawnSync('npm run --silent test:fixtures', {
          cwd: resolve(root, 'clients/web'),
          env: environment,
          shell: true,
          encoding: 'utf8',
          timeout: 15_000,
        });
        expect(run.status, run.error?.message ?? run.stderr).toBe(0);
        expect(JSON.parse(readFileSync(resultFile, 'utf8'))).toEqual({
          cwd: root,
          target: resolve(root, mode === 'default' ? 'target' : target),
        });
      } finally {
        rmSync(scratch, { recursive: true, force: true });
      }
    },
    20_000,
  );
});

describe('HS2-SFVWN5 unattended credential boundary', () => {
  it('HS2-63ZK8W builds the canonical isolated fixtures before the required WebKit cases', () => {
    const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
    const scripts = JSON.parse(read('../package.json')).scripts;
    const build = scripts['test:fixtures'];
    expect(build).toMatch(/^cd \.\.\/\.\. && cargo build /);
    for (const name of ['hotsheet-cli', 'hotsheet-server', 'hotsheet-terminals']) expect(build).toContain(`-p ${name}`);
    expect(build).toContain('--bins --features hotsheet-aitools/test-permission-vault');
    expect(scripts['test:e2e']).toBe('npm run test:fixtures && playwright test');
    const workflow = read('../../../.github/workflows/ci.yml');
    const job = workflow.match(/ {2}webkit-popup:[\s\S]*?(?=\n {2}check:)/)?.[0] ?? '';
    expect(job).toContain('rustup show');
    expect(job).toContain('actions/cache@v5');
    expect(job).toContain("hashFiles('**/Cargo.lock')");
    // HS2-CVTKX7: the named WebKit step delegates its package set to the HS2-MPS1DT action.
    const avifAction = '.github/actions/install-linux-avif-build-dependencies';
    const avifSteps = job.split(/\n {6}- /).filter((step) => step.includes(`uses: ./${avifAction}`));
    expect(avifSteps).toHaveLength(1);
    expect(avifSteps[0]).toMatch(
      /^name: Install native fixture build dependencies\n {8}timeout-minutes: 30\n {8}uses: [^\n]+\n {8}with:\n {10}pipefail: 'false'\n/,
    );
    expect(job.indexOf('Install native fixture build dependencies')).toBeLessThan(
      job.indexOf('run: npm run test:fixtures'),
    );
    const avif = read(`../../../${avifAction}/action.yml`);
    expect(avif).toContain('using: composite');
    expect(avif).toContain('bash .github/scripts/apt-install-retry.sh libdav1d-dev meson ninja-build cmake nasm');
    expect(job.match(/run: npm run test:fixtures/g)).toHaveLength(1);
    expect(job.indexOf('run: npm run test:fixtures')).toBeLessThan(job.indexOf('run: npm run test:ci:webkit'));
    // HS2-N0W6GX: the grown WebKit suite needs a 10-minute deadline.
    expect(job).toMatch(/timeout-minutes: 10\n\s+run: npm run test:ci:webkit/);
  });

  it('HS2-FPRQFQ retains bounded evidence only from failed required WebKit cases', () => {
    const workflow = readFileSync(new URL('../../../.github/workflows/ci.yml', import.meta.url), 'utf8');
    const job = workflow.match(/ {2}webkit-popup:[\s\S]*?(?=\n {2}check:)/)?.[0] ?? '';
    // The test step itself is unchanged: same command, deadline, browser selection and retries.
    expect(job).toMatch(
      /id: webkit-cases\n\s+working-directory: clients\/web\n(?:\s+# [^\n]*\n)?\s+timeout-minutes: 10\n\s+run: npm run test:ci:webkit\n/,
    );
    const steps = job.split(/\n {6}- /).slice(1);
    const collect = steps.find((step) => step.startsWith('name: Collect WebKit failure evidence')) ?? '';
    const upload = steps.find((step) => step.startsWith('name: Upload WebKit failure evidence')) ?? '';
    const failedCases = "if: failure() && steps.webkit-cases.outcome == 'failure'";
    for (const step of [collect, upload]) expect(step).toContain(failedCases);
    expect(collect).toContain('node scripts/playwright-failure-evidence.mjs --results target/playwright-test-results');
    expect(collect).not.toContain('continue-on-error');
    expect(upload).toContain('uses: actions/upload-artifact@v6');
    expect(upload).toContain('name: webkit-popup-failure-evidence-attempt-${{ github.run_attempt }}');
    expect(upload).toContain('path: ${{ runner.temp }}/webkit-failure-evidence');
    expect(upload).toContain('retention-days: 14');
    expect(upload).toContain('if-no-files-found: ignore');
    // Only the collector's allowlisted output is uploaded, never the raw Playwright output directory.
    expect(job).not.toMatch(/path: .*playwright-test-results/);
    const order = ['run: npm run test:ci:webkit', 'Collect WebKit failure evidence', 'Upload WebKit failure evidence'];
    expect(order.map((text) => job.indexOf(text))).toEqual(
      [...order.map((text) => job.indexOf(text))].sort((left, right) => left - right),
    );
  });

  it('checks the CLI native capability without assuming permission-vault activation', () => {
    expect(() =>
      assertFixtureCli('fixture', () => ({ status: 0, stdout: '{"isolated_native_credentials":true}' }), noWarm),
    ).not.toThrow();
    expect(() =>
      assertFixtureCli('fixture', () => ({ status: 0, stdout: '{"isolated_native_credentials":false}' }), noWarm),
    ).toThrow(/HS2-SFVWN5/);
  });
  it('accepts only the actual compiled isolated capability with bounded execution', () => {
    expect(() =>
      assertFixtureServer(
        'fixture',
        (binary, args, options) => {
          expect(binary).toBe('fixture');
          expect(args).toEqual(['--test-fixture-capabilities']);
          expect(options.timeout).toBe(5000);
          return { status: 0, stdout: '{"isolated_permission_vault":true,"isolated_native_credentials":true}' };
        },
        noWarm,
      ),
    ).not.toThrow();
    for (const result of [
      { status: 0, stdout: '{"isolated_permission_vault":false}' },
      { status: 0, stdout: '{}' },
      { status: 0, stdout: '{"isolated_permission_vault":true}' },
      { status: 1, stdout: '' },
      { status: null, error: new Error('deadline') },
    ])
      expect(() => assertFixtureServer('fixture', () => result, noWarm)).toThrow(/Temporary HOTSHEET_HOME/);
  });

  it('HS2-04D6DW launches the binary once untimed before the bounded probe', () => {
    const calls = [];
    const capable = '{"isolated_permission_vault":true,"isolated_native_credentials":true}';
    for (const assert of [assertFixtureServer, assertFixtureCli])
      assert(
        'fixture',
        (binary, args, options) => {
          calls.push(['probe', binary, options.timeout]);
          return { status: 0, stdout: capable };
        },
        (binary) => calls.push(['warm', binary]),
      );
    expect(calls).toEqual([
      ['warm', 'fixture'],
      ['probe', 'fixture', 5000],
      ['warm', 'fixture'],
      ['probe', 'fixture', 5000],
    ]);
  });

  it('HS2-04D6DW launches each path once, without a deadline, and tolerates a missing binary', () => {
    const calls = [];
    const execute = (binary, args, options) => {
      calls.push([binary, args, options]);
      return { status: null, error: new Error('ENOENT') };
    };
    const path = `first-launch-fixture-${process.pid}-${Date.now()}`;
    expect(launchOnce(path, ['--version'], execute)).toBe(path);
    expect(launchOnce(path, ['--version'], execute)).toBe(path);
    launchOnce(`${path}-other`, ['--exit', '0'], execute);
    expect(calls).toEqual([
      [path, ['--version'], { stdio: 'ignore' }],
      [`${path}-other`, ['--exit', '0'], { stdio: 'ignore' }],
    ]);
  });

  it('pins isolated builds and preflight before real browser fixture mutation', () => {
    const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
    const scripts = JSON.parse(read('../package.json')).scripts;
    for (const name of [
      'desktop:test',
      'stress:scale',
      'test:fixtures',
      'test:real-world-performance',
      'profile:pty:real',
      'profile:worker:real',
      'profile:pty:firefox',
    ])
      expect(scripts[name]).toContain('--features hotsheet-aitools/test-permission-vault');
    expect(read('../../../scripts/test-quiet.mjs')).toContain('"--features", "hotsheet-aitools/test-permission-vault"');
    expect(read('./vitest-build-binaries.mjs')).toContain("'hotsheet-aitools/test-permission-vault'");
    const harness = read('../tests/real-ticket-server.ts');
    expect(harness.indexOf('assertFixtureServer(binary)')).toBeLessThan(harness.indexOf('await mkdtemp'));
    expect(scripts['desktop:test:native']).toContain('HOTSHEET_RUN_NATIVE_CREDENTIAL_TESTS=1');
    expect(read('./desktop-host-smoke.mjs')).toContain('assertFixtureServer(server)');
    expect(read('./scale-stress.mjs')).toContain('assertFixtureServer(server)');
    expect(read('./change-stream-worker-profile.mjs')).toContain('assertFixtureServer(binaries.HOTSHEET_SERVER_BIN)');
    expect(read('./local-host.e2e.test.mjs')).toContain('assertFixtureServer(workingTreeBinaries.HOTSHEET_SERVER_BIN)');
    const stable = read('./stable-dev.e2e.test.mjs');
    expect(stable).toContain('assertFixtureServer(fixtureBinaries.HOTSHEET_SERVER_BIN)');
    expect(stable).toContain('...fixtureBinaries,');
    expect(stable).toContain('HOTSHEET_HOME: fixtureHome');
    expect(stable).toContain('hotsheet-stable-fixture-home-');
    expect(read('../../../crates/hotsheet-cli/tests/cli.rs')).toContain('c["isolated_native_credentials"].as_bool()');
  });

  it('HS2-QEY2QC keeps the default Codex home in the real browser fixture', () => {
    const harness = readFileSync(new URL('../tests/real-ticket-server.ts', import.meta.url), 'utf8');
    expect(harness).toMatch(/codexHome = resolve\(directory, 'codex'\)/);
    expect(harness).toMatch(/\.\.\.options\.env,\s*HOTSHEET_HOME:[^\n]+\n\s*CODEX_HOME: codexHome,\s*};/);
    expect(harness).toMatch(/try \{\s*await mkdir\(codexHome\);\s*await execute\(cli,/);
  });

  it('HS2-Q97FR7 documents the same isolated build the fixture refusal names', () => {
    const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
    const command =
      'cargo build -p hotsheet-cli -p hotsheet-server --bins --features hotsheet-aitools/test-permission-vault';
    const flat = (text) => text.replace(/'\s*\+\s*'/g, '').replace(/\s+/g, ' ');
    expect(flat(read('./test-fixture-capabilities.mjs'))).toContain(command);
    const docs = read('../../../docs/12-code-organization-and-testing.md'),
      start = docs.indexOf('### Real ticket-server browser regression'),
      section = docs.slice(start, docs.indexOf('\n### ', start + 1));
    expect(start).toBeGreaterThan(-1);
    expect(flat(section)).toContain(command);
    // Every server or CLI build this section tells a person to run carries the isolation feature.
    for (const build of flat(section).match(/cargo build [^`\n]*/g) ?? [])
      expect(build).toContain('--features hotsheet-aitools/test-permission-vault');
    expect(section).toContain('--test-fixture-capabilities');
    expect(section).toContain('desktop:test:native');
  });
});
