import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

import { BRIDGE_OWNER_FILE, releaseBridgeHome, sweepAbandonedBridgeHomes } from './playwright-bridge-home.mjs';
import { withoutGitRepositoryEnv } from './repository-env.mjs';
import { inspectFixtureProcess, stableDevFixtureServer } from './stable-dev-fixture-shutdown.mjs';
import { isolateMachineHome } from './test-ai-tool-isolation.mjs';

const webRoot = fileURLToPath(new URL('../', import.meta.url));
const playwright = join(webRoot, 'node_modules', 'playwright', 'cli.js');

function startRunner(root, args) {
  const env = isolateMachineHome(root, withoutGitRepositoryEnv(process.env));
  delete env.HOTSHEET_WEB_TEST_PORT;
  delete env.HOTSHEET_PLAYWRIGHT_PROGRESS_DIR;
  const child = spawn(process.execPath, [playwright, 'test', ...args], {
    cwd: webRoot,
    env: { ...env, TMPDIR: root, TMP: root, TEMP: root, HOTSHEET_BRIDGE_HOME_TEST_ROOT: root },
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 100_000,
    killSignal: 'SIGKILL',
  });
  let output = '';
  for (const stream of [child.stdout, child.stderr]) {
    stream.setEncoding('utf8');
    stream.on('data', (text) => {
      output = (output + text).slice(-16_000);
    });
  }
  const done = new Promise((resolve) => {
    child.once('error', (error) => resolve({ error }));
    child.once('close', (code, signal) => resolve({ code, signal, output }));
  });
  return { child, done, env, output: () => output };
}

async function runnerHome(root, pid) {
  for (const name of await readdir(root)) {
    if (!name.startsWith('hotsheet-playwright-home-')) continue;
    const home = join(root, name);
    const marker = join(home, BRIDGE_OWNER_FILE);
    if (!existsSync(marker)) continue;
    const owner = JSON.parse(await readFile(marker, 'utf8'));
    if (owner.pid === pid) return home;
  }
  throw new Error('Could not find the nested runner’s bridge-home owner marker');
}

async function waitForOpen(root, runner) {
  const until = performance.now() + 70_000;
  do {
    if (existsSync(join(root, 'project-open'))) return;
    if (runner.child.exitCode !== null || runner.child.signalCode !== null) break;
    await delay(50);
  } while (performance.now() < until);
  throw new Error(`Nested runner did not open the project:\n${runner.output()}`);
}

async function serverStillRunning(server) {
  const current = await inspectFixtureProcess(server.pid);
  return current?.started === server.started && current.command === server.command;
}

async function expectServerExit(server) {
  const until = performance.now() + 20_000;
  while (await serverStillRunning(server)) {
    assert.ok(performance.now() < until, `Bootstrap server PID ${server.pid} still running`);
    await delay(50);
  }
}

async function verifyLifecycle(context, killed) {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'hotsheet-bridge-lifecycle-')));
  await mkdir(join(root, 'project'));
  const runner = startRunner(root, [
    '--config=playwright.bridge-home.config.ts',
    '--browser=chromium',
    '--workers=1',
    '--retries=0',
    '--reporter=line',
    '--output',
    join(root, 'results'),
  ]);
  let passed = false;
  context.after(async () => {
    if (runner.child.exitCode === null && runner.child.signalCode === null) runner.child.kill('SIGKILL');
    await runner.done;
    if (!passed) {
      // Preserve diagnostics. Sweep only owners inside this run's private root.
      sweepAbandonedBridgeHomes({
        root,
        release: ({ home, directories }) => releaseBridgeHome({ home, directories, env: runner.env }),
      });
      context.diagnostic(`Private fixture retained at ${root}`);
      return;
    }
    await rm(root, { recursive: true, force: true });
  });

  await waitForOpen(root, runner);
  const home = await runnerHome(root, runner.child.pid);
  const server = await stableDevFixtureServer(home);
  assert.ok(server, 'Expected a live native bootstrap server after project open');

  if (killed) {
    assert.ok(runner.child.kill('SIGKILL'), 'Expected to signal the owned Playwright runner');
    assert.equal((await runner.done).signal, 'SIGKILL');
    assert.ok(existsSync(join(home, BRIDGE_OWNER_FILE)), 'Killed runner must leave its recorded home');
    const before = await serverStillRunning(server);
    const successor = await startRunner(root, ['--list', 'tests/project-dialog.spec.ts']).done;
    assert.equal(successor.code, 0, successor.output);
    assert.ok(!existsSync(home), 'Stock successor must remove the abandoned bridge home');
    context.diagnostic(
      `Bootstrap PID ${server.pid} ${before ? 'still live' : 'already stopped'} before successor sweep`,
    );
  } else {
    await writeFile(join(root, 'finish'), '');
    const result = await runner.done;
    assert.equal(result.code, 0, result.output);
    assert.ok(!existsSync(home), 'A normal runner must remove its own bridge home');
  }
  await expectServerExit(server);
  passed = true;
}

test('HS2-DRMA9G a normal Playwright exit releases its real bootstrap', { timeout: 150_000 }, (context) =>
  verifyLifecycle(context, false),
);
test('HS2-DRMA9G the next Playwright run sweeps the killed runner’s home', { timeout: 250_000 }, (context) =>
  verifyLifecycle(context, true),
);
