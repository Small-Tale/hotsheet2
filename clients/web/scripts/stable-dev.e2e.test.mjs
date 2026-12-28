import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, readdir, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { createServer as createHttpServer } from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { chromium } from '@playwright/test';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { cargoDebugBinary } from './cargo-debug-binary.mjs';
import { pruneStaleSnapshots } from './stable-dev.mjs';
import { removeStoppedStableDevHome, stableDevFixtureServer } from './stable-dev-fixture-shutdown.mjs';
import { assertFixtureCli, assertFixtureServer } from './test-fixture-capabilities.mjs';

const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = resolve(webRoot, '../..');
// Name the built executables exactly, `.exe` included on Windows: the bridge checks an override
// path before it spawns it (HS2-C4AK2J).
const fixtureBinaries = {
  HOTSHEET_SERVER_BIN: cargoDebugBinary(repoRoot, 'hotsheet-server'),
  HOTSHEET_CLI_BIN: cargoDebugBinary(repoRoot, 'hotsheet-cli'),
};
const fixtureEnvironment = { ...fixtureBinaries, HOTSHEET_STABLE_DEV_TRACE_STARTUP: '1' };
let fixtureHome;
let dependencyStore;
/** The suite's one cold start (HS2-H3X4JB), and its own deadline inside the hook budget. */
const WARM_START_HOOK_MS = 120_000;
const WARM_START_DEADLINE_MS = WARM_START_HOOK_MS - 10_000;
beforeAll(async () => {
  assertFixtureServer(fixtureBinaries.HOTSHEET_SERVER_BIN);
  assertFixtureCli(fixtureBinaries.HOTSHEET_CLI_BIN);
  fixtureHome = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-fixture-home-'));
  // HS2-H3X4JB: every real-app start in this file seeds its snapshot's private cache from one
  // suite-owned pre-bundle store instead of the per-user one, and one cold start fills it first.
  dependencyStore = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-deps-'));
  fixtureEnvironment.HOTSHEET_WEB_STABLE_DEPS_CACHE = dependencyStore;
  await warmDependencyStore();
}, WARM_START_HOOK_MS);
afterAll(async () => {
  if (dependencyStore) await rm(dependencyStore, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  if (!fixtureHome) return;
  try {
    await new Promise((resolveStop, reject) => {
      const child = spawn(
        fixtureBinaries.HOTSHEET_CLI_BIN,
        ['--test-fixture-credentials', 'serve', '-C', resolve(fixtureHome, 'server-bootstrap.hs2'), '--stop'],
        { env: { ...process.env, HOTSHEET_HOME: fixtureHome }, stdio: 'ignore' },
      );
      child.once('error', reject);
      child.once('exit', (code) =>
        code === 0 ? resolveStop() : reject(new Error('Could not stop the isolated stable-dev fixture server')),
      );
    });
  } finally {
    await rm(fixtureHome, { recursive: true, force: true });
  }
});

async function availablePort() {
  const server = createServer();
  await new Promise((resolveListen, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolveListen));
  const address = server.address();
  await new Promise((resolveClose) => server.close(resolveClose));
  if (!address || typeof address === 'string') throw new Error('Could not allocate a test port.');
  return address.port;
}

function captureChildOutput(child) {
  let output = '';
  child.stdout.on('data', (chunk) => {
    output += chunk;
  });
  child.stderr.on('data', (chunk) => {
    output += chunk;
  });
  return () => output;
}

/**
 * HS2-X72YSJ: the bounded end of the isolated machine server's log. The case's cleanup deletes
 * the home that holds it, so a failed project open quotes it first: the bridge's error already
 * names the startup phase, exit status and elapsed time, and the log adds the server's own cause.
 */
async function serverLogTail(home, maxBytes = 4096) {
  try {
    const text = await readFile(resolve(home, 'logs/server.log'), 'utf8');
    return text.length > maxBytes ? `…${text.slice(-maxBytes)}` : text || '(empty)';
  } catch (error) {
    return `(unreadable: ${error.code ?? error.message})`;
  }
}

async function stopChild(child, { forceAfterMs = 10_000 } = {}) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolveExit) => child.once('exit', resolveExit));
  if (child.stdin?.writable) child.stdin.end();
  else child.kill('SIGTERM');
  // One hung server must not stall the suite or survive it (HS2-4SSWV5).
  const force = setTimeout(() => child.kill('SIGKILL'), forceAfterMs);
  try {
    await exited;
  } finally {
    clearTimeout(force);
  }
}

function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error?.code === 'EPERM';
  }
}

async function waitForSource(url, { child, output = () => '', timeoutMs = 30_000 } = {}) {
  const started = performance.now();
  const outcomes = new Map();
  const recordProbe = (outcome) => outcomes.set(outcome, (outcomes.get(outcome) ?? 0) + 1);
  const describeProbes = () => {
    const elapsed = Math.round(performance.now() - started);
    const counts = [...outcomes].map(([outcome, count]) => `${outcome} (${count})`).join(', ');
    return `Readiness probes over ${elapsed}ms: ${counts || 'none'}`;
  };
  let lastError;
  while (performance.now() - started < timeoutMs) {
    try {
      const response = await fetch(url);
      if (response.ok) return response.text();
      recordProbe(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
      recordProbe(error?.cause?.code ?? 'transport error');
    }
    if (child && (child.exitCode !== null || child.signalCode !== null)) {
      throw new Error(
        `Stable dev exited before serving ${url} (code ${String(child.exitCode)}, signal ${String(child.signalCode)}).\n${describeProbes()}\n${output()}`,
        { cause: lastError },
      );
    }
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  throw new Error(
    `Timed out after ${timeoutMs}ms waiting for ${url}.\n${describeProbes()}\nStable dev output:\n${output()}`,
    {
      cause: lastError,
    },
  );
}

it('HS2-XB6R9V distinguishes a live but unready listener from connection refusal', async () => {
  const server = createHttpServer((_request, response) => {
    response.writeHead(503).end();
  });
  await new Promise((resolveListen, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolveListen));
  const address = server.address();
  const url = `http://127.0.0.1:${address.port}/`;
  try {
    await expect(waitForSource(url, { timeoutMs: 1_000 })).rejects.toThrow(/Readiness probes over \d+ms: HTTP 503/);
  } finally {
    await new Promise((resolveClose) => server.close(resolveClose));
  }

  await expect(waitForSource(url, { timeoutMs: 1_000 })).rejects.toThrow(/Readiness probes over \d+ms: ECONNREFUSED/);
});

/** Same-origin static imports in a Vite-served module: `from "/…"` and bare `import "/…"`. */
function staticModuleImports(source) {
  const urls = new Set();
  for (const match of source.matchAll(
    /(?:^|[;\s])(?:import|export)\s[^'"`;]*?from\s*(['"])(\/[^'"]+)\1|(?:^|[;\s])import\s*(['"])(\/[^'"]+)\3/gm,
  ))
    urls.add(match[2] ?? match[4]);
  return [...urls];
}

/**
 * HS2-SJDJ7E: wait until a module and every same-origin module it statically imports answer 2xx,
 * so the browser's first `import()` lands on Vite's warm transform and optimized-dependency
 * caches instead of a cold graph under load. Polls response state (like `waitForSource`); a
 * graph that never becomes ready fails with the exact URL and status.
 */
async function waitForModuleGraph(origin, entry, { child, output = () => '', timeoutMs = 30_000 } = {}) {
  const deadline = Date.now() + timeoutMs;
  const ready = new Set();
  const pending = [entry];
  let last = '';
  while (pending.length) {
    const path = pending[0];
    if (Date.now() >= deadline)
      throw new Error(
        `Module graph not ready after ${timeoutMs}ms at ${path}: ${last}\nStable dev output:\n${output()}`,
      );
    if (child && (child.exitCode !== null || child.signalCode !== null))
      throw new Error(`Stable dev exited while warming ${path}.\n${output()}`);
    try {
      const response = await fetch(new URL(path, origin));
      const text = await response.text();
      if (response.ok) {
        pending.shift();
        ready.add(path);
        for (const imported of staticModuleImports(text))
          if (!ready.has(imported) && !pending.includes(imported) && ready.size + pending.length < 2_000)
            pending.push(imported);
        continue;
      }
      last = `HTTP ${response.status} ${text.slice(0, 200)}`;
    } catch (error) {
      last = String(error);
    }
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  return ready.size;
}

it('HS2-SJDJ7E reads only static same-origin imports from Vite-served modules', () => {
  const served = [
    'import { Terminal } from "/node_modules/.vite/deps/@xterm_xterm.js?v=1a2b";',
    'import "/src/terminal.css";',
    "export { mount } from '/src/terminal-mount.ts';",
    'import RefreshRuntime from "https://cdn.example.invalid/x.js";',
    'const later = import("/src/lazy-panel.ts");',
    'import {\n  a,\n  b,\n} from "/src/multi-line.ts";',
  ].join('\n');
  expect(staticModuleImports(served).sort()).toEqual([
    '/node_modules/.vite/deps/@xterm_xterm.js?v=1a2b',
    '/src/multi-line.ts',
    '/src/terminal-mount.ts',
    '/src/terminal.css',
  ]);
});

it('serves the startup snapshot until the stable dev process restarts', async () => {
  const fixture = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-e2e-'));
  const runtimeTemp = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-runtime-'));
  const port = await availablePort();
  await mkdir(resolve(fixture, 'src'));
  await writeFile(resolve(fixture, 'package.json'), '{"type":"module"}');
  await writeFile(resolve(fixture, 'index.html'), '<script type="module" src="/src/main.js"></script>');
  await writeFile(resolve(fixture, 'src/main.js'), 'window.snapshot = "before";');
  await symlink(resolve(webRoot, 'node_modules'), resolve(fixture, 'node_modules'), 'dir');

  const child = spawn(
    process.execPath,
    [resolve(webRoot, 'scripts/stable-dev.mjs'), '--port', String(port), '--strictPort'],
    {
      env: {
        ...process.env,
        ...fixtureEnvironment,
        HOTSHEET_HOME: fixtureHome,
        HOTSHEET_WEB_STABLE_SOURCE_ROOT: fixture,
        HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
        HOTSHEET_STABLE_DEV_OWNED_STDIN: '1',
      },
      stdio: ['pipe', 'pipe', 'pipe'],
    },
  );
  const output = captureChildOutput(child);
  try {
    const url = `http://127.0.0.1:${port}/src/main.js`;
    expect(await waitForSource(url, { child, output })).toContain('before');
    await writeFile(resolve(fixture, 'src/main.js'), 'window.snapshot = "after";');
    expect(await waitForSource(`${url}?after-edit`, { child, output })).toContain('before');
  } finally {
    await stopChild(child);
    const remainingSnapshots = await readdir(runtimeTemp);
    await rm(fixture, { recursive: true, force: true });
    await rm(runtimeTemp, { recursive: true, force: true });
    expect(remainingSnapshots).toEqual([]);
  }
}, 45_000);

// HS2-N9X6D5: the import job's banner is the page's own evidence that the job reached the UI. A fast
// synthetic import may still be running or may already have finished; either is a valid rendered state.
const importJobStates = ['running', 'succeeded', 'failed', 'interrupted'];
async function renderedImportJob(page) {
  const banner = page.locator('[data-component="hs1-job-banner"]');
  await banner.waitFor({ state: 'visible', timeout: 30_000 });
  const status = await banner.getAttribute('data-status');
  expect(importJobStates).toContain(status);
  return { status, attempt: await banner.getAttribute('data-attempt'), text: await banner.innerText() };
}

// HS2-KFKE8W: the real stable host serves a snapshot copied under a cache directory. A migration
// job's lock binary used to resolve relative to that snapshot, so every HS1 import died with
// `spawn …/target/debug/hotsheet-migrate ENOENT` before the migrator ever ran.
// Keep the long real-process fixture readable while changing only its scheduling (HS2-XSP0GJ).
it.concurrent(
  'starts an HS1 import job from the cache snapshot with the checkout migrator',
  async ({ onTestFailed }) => {
    // HS2-7BWXCF: a timeout used to say only "Test timed out", so a slow stable-dev start could
    // not be told from a slow project open, browser, import or rejoin. Each stage is stamped on the
    // test clock and a failure prints them; a pass logs them as the platform's baseline.
    const startedAt = performance.now();
    const elapsed = () => Math.round(performance.now() - startedAt);
    const stages = [];
    const stage = (name) => stages.push(`${name} +${elapsed()}ms`);
    let output = () => '';
    let chromiumAtMs;
    const report = () =>
      `${describeHs1ImportStages(stages, elapsed())}\n` +
      describeRealAppStart(output(), { listeningAtMs: listeningAt(stages), chromiumAtMs });
    onTestFailed(() => {
      console.log(`HS2-7BWXCF HS1 import stages: ${report()}\nStable dev output tail:\n${output().slice(-4000)}`);
    });
    const runtimeTemp = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-runtime-'));
    const home = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-home-'));
    const project = resolve(home, 'legacy-project');
    await mkdir(resolve(project, '.hotsheet/db'), { recursive: true });
    await writeFile(resolve(project, '.hotsheet/db/PG_VERSION'), '17\n');
    const port = await availablePort();
    const environment = {
      ...process.env,
      ...fixtureEnvironment,
      HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
      HOTSHEET_HOME: home,
      HOTSHEET_TEST_SERVER_OWNER_PID: 'host',
    };
    // The bridge must find the checkout's migrator on its own, as a developer's `npm run dev` does,
    // and a pinned build revision belongs to the production host, not this launcher.
    delete environment.HOTSHEET_MIGRATE_BIN;
    delete environment.HOT_SHEET_BUILD_REVISION;
    const child = spawn(
      process.execPath,
      [resolve(webRoot, 'scripts/stable-dev.mjs'), '--port', String(port), '--strictPort'],
      { env: { ...environment, HOTSHEET_STABLE_DEV_OWNED_STDIN: '1' }, stdio: ['pipe', 'pipe', 'pipe'] },
    );
    stage('stable dev spawned');
    output = captureChildOutput(child);
    let browser;
    let server;
    // Chromium launches while stable dev copies its snapshot and starts Vite, as the shared
    // real-app start does (HS2-7BWXCF); it is awaited only once the page is needed.
    const browserLaunch = chromium.launch().then((launched) => {
      chromiumAtMs = elapsed();
      browser = launched;
      return launched;
    });
    browserLaunch.catch(() => undefined);
    try {
      await waitForSource(`http://127.0.0.1:${port}/`, { child, output, timeoutMs: 90_000 });
      stage('listening');
      // A migration job belongs to an open project session, so open the legacy project first (the
      // bridge supervises a machine server under the isolated home).
      const opened = await fetch(`http://127.0.0.1:${port}/__hotsheet/projects/open`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ root: project }),
      });
      const session = await opened.json();
      const openFailure =
        opened.status === 201
          ? JSON.stringify(session)
          : [
              JSON.stringify(session),
              `server log tail:\n${await serverLogTail(home)}`,
              `stable-dev output tail:\n${output().slice(-4096)}`,
            ].join('\n');
      expect(opened.status, openFailure).toBe(201);
      stage('project opened');
      server = await stableDevFixtureServer(home);
      expect(server, 'the owned bootstrap server registered after opening the project').toBeDefined();
      expect(session.needsHs1Migration).toBe(true);
      // The dialog the reviewer captured (HS2-P2W5D7) no longer shows a spawn error after
      // "Import project": the job starts and the page reports the import's own progress or outcome.
      // Capture the dialog at the reviewer's width, then the running state on a phone; the API start
      // below then rejoins the running job.
      await browserLaunch;
      stage('Chromium ready');
      await mkdir(resolve(webRoot, 'target/visual-captures'), { recursive: true });
      const wide = await browser.newPage({ viewport: { width: 1106, height: 1199 } });
      await wide.goto(`http://127.0.0.1:${port}/?project=${encodeURIComponent(project)}`);
      const importButton = wide.getByRole('button', { name: 'Import project' });
      await importButton.waitFor({ state: 'visible', timeout: 30_000 });
      stage('import dialog shown');
      await wide.screenshot({ path: resolve(webRoot, 'target/visual-captures/hs2-kfke8w-import-dialog-wide.png') });
      const [importResponse] = await Promise.all([
        wide.waitForResponse(
          (response) => response.request().method() === 'POST' && response.url().includes('/migration-jobs'),
        ),
        importButton.click(),
      ]);
      expect(importResponse.status()).toBe(202);
      stage('import accepted');
      // HS2-N9X6D5: 202 only means the bridge accepted the job; wait for the page to render the job's state.
      const wideJob = await renderedImportJob(wide);
      stage(`wide job ${wideJob.status}`);
      expect(wideJob.text).not.toMatch(/ENOENT|Library\/Caches/);
      expect(await wide.locator('body').innerText()).not.toMatch(/ENOENT|Library\/Caches/);
      await wide.screenshot({ path: resolve(webRoot, 'target/visual-captures/hs2-kfke8w-import-started-wide.png') });
      await wide.close();
      const narrow = await browser.newPage({ viewport: { width: 390, height: 844 } });
      await narrow.goto(`http://127.0.0.1:${port}/?project=${encodeURIComponent(project)}`);
      await narrow.getByRole('combobox', { name: 'Ticket view' }).waitFor({ state: 'visible', timeout: 30_000 });
      stage('narrow app shown');
      // The reopened page rejoins the same job; a generic app control alone does not prove that.
      const narrowJob = await renderedImportJob(narrow);
      stage(`narrow job ${narrowJob.status}`);
      expect(narrowJob.attempt).toBe(wideJob.attempt);
      expect(narrowJob.text).not.toMatch(/ENOENT|Library\/Caches/);
      expect(await narrow.locator('body').innerText()).not.toMatch(/ENOENT|Library\/Caches/);
      await narrow.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-kfke8w-import-started-narrow.png'),
      });
      await narrow.close();

      const started = await fetch(`http://127.0.0.1:${port}/__hotsheet/projects/migration-jobs`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ projectId: session.id, root: project, location: `${project}.hs2`, kind: 'import' }),
      });
      const body = await started.json();
      // Before the fix this was a 409 whose error named a migrator beside the snapshot's parent.
      expect(JSON.stringify(body)).not.toMatch(/ENOENT|Library\/Caches/);
      expect(started.status, JSON.stringify(body)).toBe(202);
      expect(body.kind).toBe('import');
      stage('API start rejoined');
      // The measured baseline for this case on each platform (HS2-7BWXCF).
      console.log(`HS2-7BWXCF HS1 import stages: ${report()}`);
    } finally {
      try {
        try {
          // A launch still pending when an earlier stage failed settles within its own timeout.
          await (browser ?? (await browserLaunch.catch(() => undefined)))?.close();
        } finally {
          await stopChild(child);
        }
        await removeStoppedStableDevHome({
          home,
          cli: fixtureBinaries.HOTSHEET_CLI_BIN,
          env: { ...process.env, ...fixtureEnvironment },
          server: server ?? (await stableDevFixtureServer(home)),
        });
      } finally {
        await rm(runtimeTemp, { recursive: true, force: true });
      }
    }
  },
  120_000,
);

// Keep the process fixture readable while changing only its scheduling (HS2-XSP0GJ).
it.concurrent(
  'exits with its Vite child when the process that started it dies (HS2-4SSWV5)',
  async () => {
    const fixture = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-e2e-'));
    const runtimeTemp = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-runtime-'));
    const port = await availablePort();
    await mkdir(resolve(fixture, 'src'));
    await writeFile(resolve(fixture, 'package.json'), '{"type":"module"}');
    await writeFile(resolve(fixture, 'index.html'), '<script type="module" src="/src/main.js"></script>');
    await writeFile(resolve(fixture, 'src/main.js'), 'window.snapshot = "orphan";');
    await symlink(resolve(webRoot, 'node_modules'), resolve(fixture, 'node_modules'), 'dir');
    // A stand-in test runner: it starts stable-dev, reports its pid, and is then killed without
    // any chance to clean up, exactly like an interrupted runner.
    const runner = spawn(
      process.execPath,
      [
        '-e',
        `const { spawn } = require('node:child_process');
       const child = spawn(process.execPath, process.argv.slice(1), { stdio: ['ignore', 2, 2] });
       console.log(child.pid);
       child.once('exit', (code, signal) => console.error('Stable dev child exited', code, signal));
       setInterval(() => {}, 1000);`,
        resolve(webRoot, 'scripts/stable-dev.mjs'),
        '--port',
        String(port),
        '--strictPort',
      ],
      {
        env: {
          ...process.env,
          ...fixtureEnvironment,
          HOTSHEET_HOME: fixtureHome,
          HOTSHEET_WEB_STABLE_SOURCE_ROOT: fixture,
          HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      },
    );
    const output = captureChildOutput(runner);
    let stablePid;
    try {
      stablePid = await new Promise((resolvePid, reject) => {
        runner.stdout.once('data', (chunk) => resolvePid(Number(String(chunk).trim())));
        runner.once('exit', () => reject(new Error('runner exited before starting stable-dev')));
      });
      expect(await waitForSource(`http://127.0.0.1:${port}/src/main.js`, { child: runner, output })).toContain(
        'orphan',
      );
      runner.kill('SIGKILL');
      const deadline = Date.now() + 20_000;
      while (processAlive(stablePid) && Date.now() < deadline) await new Promise((wait) => setTimeout(wait, 100));
      expect(processAlive(stablePid)).toBe(false);
      // Vite went with it: the port no longer serves.
      await expect(fetch(`http://127.0.0.1:${port}/src/main.js`)).rejects.toThrow();
      // On Windows, libuv starts a non-detached child in its parent's kill-on-close Job, so the
      // runner's death terminates stable-dev and Vite at once, before any cleanup can run. The
      // snapshot then names a dead owner, and the next launch's prune reclaims it (HS2-BQ5QK6).
      if (process.platform === 'win32') expect(await pruneStaleSnapshots(runtimeTemp)).toHaveLength(1);
      expect(await readdir(runtimeTemp)).toEqual([]);
    } finally {
      if (runner.exitCode === null && runner.signalCode === null) runner.kill('SIGKILL');
      if (stablePid && processAlive(stablePid)) process.kill(stablePid, 'SIGKILL');
      await rm(fixture, { recursive: true, force: true });
      await rm(runtimeTemp, { recursive: true, force: true });
    }
  },
  60_000,
);

/**
 * HS2-3NM43R: resolve once the stable dev server reports it is listening on `port`, or reject the
 * moment it exits. Vite pre-bundles every browser dependency before it listens, which took 20-30 s
 * on a loaded CI runner when two servers started at once; the readiness line is the real signal, and
 * the caller's hook timeout bounds the wait instead of a guessed deadline.
 */
// eslint-disable-next-line no-control-regex -- matching the ANSI escape introducer is the point (HS2-3NM43R)
const ansiPattern = /\u001b\[[0-9;]*m/g;

function stripAnsi(text) {
  return text.replace(ansiPattern, '');
}

function waitForListening(child, output, port) {
  const listening = new RegExp(`Local:\\s+http://127\\.0\\.0\\.1:${port}/`);
  return new Promise((resolveReady, reject) => {
    const cleanup = () => {
      child.stdout.off('data', check);
      child.stderr.off('data', check);
      child.off('exit', exited);
    };
    function check() {
      // Vite bolds the port in this line, and picocolors enables color whenever `CI` is set, so CI
      // output carries escape codes inside the URL (HS2-3NM43R). Match the uncolored text.
      if (!listening.test(stripAnsi(output()))) return;
      cleanup();
      resolveReady();
    }
    function exited(code, signal) {
      cleanup();
      reject(
        new Error(`Stable dev exited before listening (code ${String(code)}, signal ${String(signal)}).\n${output()}`),
      );
    }
    child.stdout.on('data', check);
    child.stderr.on('data', check);
    child.once('exit', exited);
    if (child.exitCode !== null || child.signalCode !== null) exited(child.exitCode, child.signalCode);
    else check();
  });
}

/** Resolve with the first match of `pattern` in the child's output, or reject the moment it exits. */
function waitForOutput(child, output, pattern) {
  return new Promise((resolveMatch, reject) => {
    const cleanup = () => {
      child.stdout.off('data', check);
      child.stderr.off('data', check);
      child.off('exit', exited);
    };
    function check() {
      const match = stripAnsi(output()).match(pattern);
      if (!match) return;
      cleanup();
      resolveMatch(match);
    }
    function exited(code, signal) {
      cleanup();
      reject(
        new Error(`Stable dev exited before printing ${pattern} (code ${String(code)}, signal ${String(signal)}).`),
      );
    }
    child.stdout.on('data', check);
    child.stderr.on('data', check);
    child.once('exit', exited);
    if (child.exitCode !== null || child.signalCode !== null) exited(child.exitCode, child.signalCode);
    else check();
  });
}

/**
 * HS2-H3X4JB: the suite's one cold real-app start. It pre-bundles every browser dependency, as each
 * start used to, and publishes the verified result to the suite's store; the later real-app starts
 * seed their private caches from it. Its stage line is the cold baseline beside their warm ones. A
 * start that cannot verify its pre-bundle (Vite's own config hash differs from the plugin's
 * replica, as after a Vite upgrade that changes the hash input) fails here instead of silently
 * leaving every start cold.
 */
async function warmDependencyStore() {
  const runtimeTemp = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-runtime-'));
  const port = await availablePort();
  const spawnedAt = performance.now();
  const elapsed = () => Math.round(performance.now() - spawnedAt);
  let listeningAtMs;
  const child = spawn(
    process.execPath,
    [resolve(webRoot, 'scripts/stable-dev.mjs'), '--port', String(port), '--strictPort'],
    {
      env: {
        ...process.env,
        ...fixtureEnvironment,
        HOTSHEET_HOME: fixtureHome,
        HOTSHEET_WEB_STABLE_SOURCE_ROOT: webRoot,
        HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
        HOTSHEET_STABLE_DEV_OWNED_STDIN: '1',
      },
      stdio: ['pipe', 'pipe', 'pipe'],
    },
  );
  const output = captureChildOutput(child);
  const report = () => describeRealAppStart(output(), { elapsedMs: elapsed(), listeningAtMs });
  let deadline;
  const expired = new Promise((_resolve, reject) => {
    deadline = setTimeout(
      () =>
        reject(
          new Error(
            `The cold start did not publish its pre-bundle within ${WARM_START_DEADLINE_MS}ms (HS2-H3X4JB).\n` +
              `${report()}\nStable dev output tail:\n${output().slice(-4000)}`,
          ),
        ),
      WARM_START_DEADLINE_MS,
    );
  });
  try {
    const [, outcome] = await Promise.race([
      Promise.all([
        waitForListening(child, output, port).then(() => {
          listeningAtMs = elapsed();
        }),
        waitForOutput(child, output, PRE_BUNDLE_OUTCOME),
      ]),
      expired,
    ]);
    console.log(`HS2-H3X4JB cold real-app start: ${report()}`);
    // A concurrent run may have published the same entry first; either way the store holds it.
    expect(['published', 'exists'], report()).toContain(outcome[2]);
  } finally {
    clearTimeout(deadline);
    await stopChild(child);
    await rm(runtimeTemp, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  }
}

/** The plugin's outcome lines (HS2-H3X4JB): a seeded start, or a cold start's publish result. */
const PRE_BUNDLE_REUSED = /dependency pre-bundle reused from [0-9a-f]+ in (\d+) ms/;
const PRE_BUNDLE_OUTCOME = /dependency pre-bundle ([0-9a-f]+): (\w+) in (\d+) ms/;

/**
 * HS2-ZQ0572: where a real-app start spent its time, from stable dev's startup trace (each stage
 * stamped on its own clock), Vite's "ready in" line, and the test's own clock for the listening line
 * and Chromium. A start that overran its hook budget used to fail with a bare hook timeout that
 * dropped all of this, so nobody could tell a slow snapshot copy from a slow pre-bundle or browser.
 */
function describeRealAppStart(text, { elapsedMs, listeningAtMs, chromiumAtMs } = {}) {
  const plain = stripAnsi(text);
  const stages = [...plain.matchAll(/Stable dev startup (.+?) at \+(\d+)ms/g)].map(
    ([, stage, at]) => `${stage} +${at}ms`,
  );
  const viteReady = plain.match(/ready in (\d+) ms/);
  const reused = plain.match(PRE_BUNDLE_REUSED);
  const outcome = plain.match(PRE_BUNDLE_OUTCOME);
  // HS2-H3X4JB: whether Vite pre-bundled cold or seeded from the shared store.
  const preBundle = reused
    ? `pre-bundle reused in ${reused[1]}ms`
    : outcome
      ? `pre-bundle cold, ${outcome[2]} in ${outcome[3]}ms`
      : 'pre-bundle cold';
  const parts = [
    `stable dev: ${stages.join(', ') || 'no startup trace'}`,
    preBundle,
    viteReady ? `Vite ready in ${viteReady[1]}ms` : 'Vite not ready',
    listeningAtMs === undefined ? 'not listening' : `listening at +${listeningAtMs}ms`,
    chromiumAtMs === undefined ? 'Chromium not launched' : `Chromium launched at +${chromiumAtMs}ms`,
  ];
  if (elapsedMs !== undefined) parts.push(`elapsed ${elapsedMs}ms`);
  return parts.join('; ');
}

it('HS2-ZQ0572 names each real-app start stage it reached, on the test clock', () => {
  const trace = [
    'Stable dev startup pruning snapshots at +0ms',
    'Stable dev startup copying snapshot at +4ms',
    'Stable dev startup snapshot ready at +9120ms',
    'Stable dev startup Vite process started at +9133ms',
    '  \u001b[32mVITE\u001b[39m v7.3.7  ready in \u001b[1m41250\u001b[22m ms',
  ].join('\n');
  expect(describeRealAppStart(trace, { elapsedMs: 52_000, listeningAtMs: 51_900, chromiumAtMs: 6_100 })).toBe(
    'stable dev: pruning snapshots +0ms, copying snapshot +4ms, snapshot ready +9120ms, Vite process started +9133ms; ' +
      'pre-bundle cold; Vite ready in 41250ms; listening at +51900ms; Chromium launched at +6100ms; elapsed 52000ms',
  );
  // A start stuck in the copy says so instead of timing out silently.
  expect(describeRealAppStart('Stable dev startup copying snapshot at +3ms\n', { elapsedMs: 110_000 })).toBe(
    'stable dev: copying snapshot +3ms; pre-bundle cold; Vite not ready; not listening; Chromium not launched; elapsed 110000ms',
  );
  expect(describeRealAppStart('')).toBe(
    'stable dev: no startup trace; pre-bundle cold; Vite not ready; not listening; Chromium not launched',
  );
  // HS2-H3X4JB: a seeded start and a cold start's publish say which they were.
  expect(
    describeRealAppStart(
      'Stable dev dependency pre-bundle reused from 0123456789abcdef in 412 ms (HS2-H3X4JB).\n  ready in 2100 ms\n',
    ),
  ).toBe(
    'stable dev: no startup trace; pre-bundle reused in 412ms; Vite ready in 2100ms; not listening; Chromium not launched',
  );
  expect(
    describeRealAppStart(
      '  ready in 80000 ms\nStable dev dependency pre-bundle 0123456789abcdef: published in 950 ms (HS2-H3X4JB).\n',
    ),
  ).toBe(
    'stable dev: no startup trace; pre-bundle cold, published in 950ms; Vite ready in 80000ms; not listening; Chromium not launched',
  );
});

/**
 * HS2-7BWXCF: the HS1 import case's stages on its own clock, the last one named as where it
 * stopped. `stages` holds `"<name> +<ms>ms"` entries in the order they were reached.
 */
function describeHs1ImportStages(stages, elapsedMs) {
  const reached = stages.length ? stages.join(', ') : 'no stage reached';
  const last = stages.at(-1)?.replace(/ \+\d+ms$/, '') ?? 'start';
  return `${reached}; last stage ${last}; elapsed ${elapsedMs}ms`;
}

/** When the HS1 import case saw stable dev listen, from its stage entries (HS2-7BWXCF). */
function listeningAt(stages) {
  const entry = stages.find((name) => name.startsWith('listening +'));
  return entry ? Number(entry.match(/\+(\d+)ms$/)[1]) : undefined;
}

it('HS2-7BWXCF names the HS1 import stage it reached, on the test clock', () => {
  const stages = ['stable dev spawned +3ms', 'listening +61250ms', 'project opened +64010ms'];
  expect(describeHs1ImportStages(stages, 120_000)).toBe(
    'stable dev spawned +3ms, listening +61250ms, project opened +64010ms; last stage project opened; elapsed 120000ms',
  );
  expect(listeningAt(stages)).toBe(61_250);
  expect(describeHs1ImportStages([], 90_000)).toBe('no stage reached; last stage start; elapsed 90000ms');
  expect(listeningAt(['stable dev spawned +3ms'])).toBeUndefined();
});

/** The real-app start's hook budget (HS2-3NM43R), and the start's own deadline inside it. */
const REAL_APP_START_HOOK_MS = 120_000;
// Expire first, so the failure keeps the stage reached instead of a bare hook timeout (HS2-ZQ0572).
const REAL_APP_START_DEADLINE_MS = REAL_APP_START_HOOK_MS - 10_000;

// HS2-3NM43R: these checks need the real app's stable dev server but none of each other's server
// state (each opens its own page), so they share one. Each cold start pre-bundles every dependency
// before listening, and two starting at once beside the parallel suite routinely took 26-31 s in CI.
describe('the real app served by stable dev', () => {
  let child;
  let output = () => '';
  let origin;
  let runtimeTemp;
  let browser;
  let browserLaunch;

  beforeAll(async () => {
    runtimeTemp = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-runtime-'));
    const port = await availablePort();
    origin = `http://127.0.0.1:${port}`;
    const spawnedAt = performance.now();
    const elapsed = () => Math.round(performance.now() - spawnedAt);
    let listeningAtMs;
    let chromiumAtMs;
    child = spawn(
      process.execPath,
      [resolve(webRoot, 'scripts/stable-dev.mjs'), '--port', String(port), '--strictPort'],
      {
        env: {
          ...process.env,
          ...fixtureEnvironment,
          HOTSHEET_HOME: fixtureHome,
          HOTSHEET_WEB_STABLE_SOURCE_ROOT: webRoot,
          HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
          HOTSHEET_STABLE_DEV_OWNED_STDIN: '1',
        },
        stdio: ['pipe', 'pipe', 'pipe'],
      },
    );
    output = captureChildOutput(child);
    // Chromium launches while stable dev copies its snapshot and Vite pre-bundles; both are timed.
    browserLaunch = chromium.launch({ timeout: REAL_APP_START_DEADLINE_MS }).then((launched) => {
      chromiumAtMs = elapsed();
      browser = launched;
      return launched;
    });
    const listening = waitForListening(child, output, port).then(() => {
      listeningAtMs = elapsed();
    });
    const report = () => describeRealAppStart(output(), { elapsedMs: elapsed(), listeningAtMs, chromiumAtMs });
    let deadline;
    const expired = new Promise((_resolve, reject) => {
      deadline = setTimeout(
        () =>
          reject(
            new Error(
              `The real app was not ready within ${REAL_APP_START_DEADLINE_MS}ms (HS2-ZQ0572).\n${report()}\n` +
                `Stable dev output tail:\n${output().slice(-4000)}`,
            ),
          ),
        REAL_APP_START_DEADLINE_MS,
      );
    });
    try {
      await Promise.race([Promise.all([browserLaunch, listening]), expired]);
    } finally {
      clearTimeout(deadline);
    }
    // The measured baseline for this start on each platform (HS2-ZQ0572).
    console.log(`HS2-ZQ0572 real-app start: ${report()}`);
  }, REAL_APP_START_HOOK_MS);

  afterAll(async () => {
    // A launch still pending at the deadline settles within its own timeout.
    await (browser ?? (await browserLaunch?.catch(() => undefined)))?.close();
    if (child) await stopChild(child);
    if (!runtimeTemp) return;
    const remainingSnapshots = await readdir(runtimeTemp);
    await rm(runtimeTemp, { recursive: true, force: true });
    expect(remainingSnapshots).toEqual([]);
  }, 30_000);

  it('does not reload when a later route first imports another dependency', async () => {
    await waitForSource(`${origin}/`, { child, output });
    const page = await browser.newPage();
    try {
      await page.addInitScript(() => {
        const key = 'hotsheet-stable-document-loads';
        sessionStorage.setItem(key, String(Number(sessionStorage.getItem(key) ?? 0) + 1));
      });
      const requests = [],
        pageErrors = [];
      page.on('request', (request) => requests.push(new URL(request.url()).pathname));
      page.on('pageerror', (error) => pageErrors.push(error.message));
      await page.goto(`${origin}/`);
      await page.waitForLoadState('networkidle');
      expect(await page.evaluate(() => sessionStorage.getItem('hotsheet-stable-document-loads'))).toBe('1');
      // Dependencies are pre-bundled at startup (HS2-N9RD7X): no raw package JavaScript is fetched
      // module-by-module (only package stylesheets, which Vite serves directly).
      const rawPackageScripts = requests.filter(
        (path) =>
          path.includes('/node_modules/') &&
          !path.includes('/.vite') &&
          !path.includes('/deps/') &&
          !/\.css$/.test(path),
      );
      console.log(
        `stable-dev first load: ${requests.length} requests, ${rawPackageScripts.length} raw package scripts`,
      );
      expect(rawPackageScripts).toEqual([]);
      await page.goto(`${origin}/ux-demo`);
      await page.waitForLoadState('networkidle');
      expect(await page.evaluate(() => sessionStorage.getItem('hotsheet-stable-document-loads'))).toBe('2');
      // Pre-bundled packages still run as one module graph: the catalog renders and registers its
      // Web Awesome elements with no page errors.
      expect(await page.evaluate(() => Boolean(customElements.get('wa-button')))).toBe(true);
      expect(pageErrors).toEqual([]);
      expect(output()).not.toContain('new dependencies optimized');
      expect(output()).not.toContain('optimized dependencies changed. reloading');
    } finally {
      await page.close();
    }
  }, 60_000);

  // Keep the browser fixture readable while changing only its scheduling (HS2-XSP0GJ).
  it.concurrent(
    'serves the app without a Vite reconnect client, HMR websocket, or reconnect logging',
    async () => {
      const rootHtml = await waitForSource(`${origin}/`, { child, output });
      const mainSource = await waitForSource(`${origin}/src/main.tsx`, { child, output });
      const demoHtml = await waitForSource(`${origin}/ux-demo`, { child, output });
      const stableClientShim = await waitForSource(`${origin}/@vite/client`, { child, output });
      expect(rootHtml).not.toContain('/@vite/client');
      expect(mainSource).not.toContain('/@vite/client');
      expect(demoHtml).not.toContain('/@vite/client');
      expect(stableClientShim).toContain('/src/stable-vite-client.ts');

      const page = await browser.newPage();
      try {
        const requested = [];
        const sockets = [];
        const consoleMessages = [];
        page.on('request', (request) => requested.push(request.url()));
        page.on('websocket', (socket) => sockets.push(socket.url()));
        page.on('console', (message) => consoleMessages.push(message.text()));
        await page.goto(`${origin}/`);
        await page.locator('#app').waitFor();
        // HS2-N9X6D5: absence of a late reconnect needs a bounded observation window.
        const reconnectObservationMs = 500;
        await page.waitForTimeout(reconnectObservationMs);
        expect(await page.locator('#app').count()).toBe(1);
        expect(requested.filter((url) => url.includes('/@vite/client'))).toEqual([`${origin}/@vite/client`]);
        expect(sockets.filter((url) => url.includes('vite-hmr'))).toEqual([]);
        expect(
          consoleMessages.filter(
            (message) => message.includes('[vite] connecting') || message.includes('[vite] connected'),
          ),
        ).toEqual([]);
        const captureDir = await mkdtemp(resolve(tmpdir(), 'hotsheet-stable-capture-'));
        const capturePath = resolve(captureDir, 'hs2-8jv12r-stable-client-after.png');
        const screenshotBytes = await page.screenshot({ path: capturePath, fullPage: true });
        expect(await readFile(capturePath)).toEqual(screenshotBytes);
        // HS2-RMHAJR: the capture only proves a full-page screenshot works; do not leave it.
        await rm(captureDir, { recursive: true, force: true });
      } finally {
        await page.close();
      }
    },
    60_000,
  );

  // Keep the browser fixture readable while changing only its scheduling (HS2-XSP0GJ).
  it.concurrent(
    'does not reload when the terminal runtime first lazy-loads its xterm dependencies',
    async () => {
      // HS2-8JV12R ("client randomly restarts") investigation: a common cause of a dev-server full reload is
      // Vite discovering a new dependency at runtime and re-optimizing when a route first lazy-loads it. The
      // terminal viewport dynamically imports terminal-viewport-runtime, which pulls in @xterm/*. This pins
      // that stable-dev does NOT reload when that lazy import first happens, ruling the class out as the cause.
      await waitForSource(`${origin}/`, { child, output });
      const page = await browser.newPage();
      try {
        await page.addInitScript(() => {
          const key = 'hotsheet-stable-document-loads';
          sessionStorage.setItem(key, String(Number(sessionStorage.getItem(key) ?? 0) + 1));
        });
        await page.goto(`${origin}/`);
        expect(await page.evaluate(() => sessionStorage.getItem('hotsheet-stable-document-loads'))).toBe('1');
        // HS2-SJDJ7E: under full gate load the browser's first import of a cold graph once failed with
        // "Failed to fetch dynamically imported module". Wait on the graph's readiness, not a timer.
        const warmed = await waitForModuleGraph(origin, '/src/terminal-viewport-runtime.ts', { child, output });
        expect(warmed).toBeGreaterThan(1);
        const failures = [];
        page.on('requestfailed', (request) =>
          failures.push(`failed ${request.url()}: ${request.failure()?.errorText}`),
        );
        page.on('response', (response) => {
          if (response.status() >= 400) failures.push(`HTTP ${response.status()} ${response.url()}`);
        });
        // Trigger the same dynamic import the terminal viewport uses, pulling in the xterm dependencies.
        // Passed as a string so Vitest's SSR transform can't rewrite the browser-side import() call.
        const runtimeExports = await page
          .evaluate("import('/src/terminal-viewport-runtime.ts').then(module => Object.keys(module).sort())")
          .catch((error) => {
            // Name the request that failed, which the browser's TypeError does not.
            throw new Error(
              `${error.message}\nRequests: ${failures.join('; ') || 'none failed'}\nStable dev output:\n${output().slice(-4000)}`,
            );
          });
        expect(runtimeExports).toContain('mountTerminalViewportRuntime');
        // HS2-N9X6D5: a lazy import can schedule a late reload, so observe its absence.
        const lateReloadObservationMs = 1_000;
        await page.waitForTimeout(lateReloadObservationMs);
        // A re-optimize would have full-reloaded the document, resetting/incrementing this counter.
        expect(await page.evaluate(() => sessionStorage.getItem('hotsheet-stable-document-loads'))).toBe('1');
        expect(output()).not.toContain('new dependencies optimized');
        expect(output()).not.toContain('optimized dependencies changed. reloading');
      } finally {
        await page.close();
      }
    },
    60_000,
  );
});
