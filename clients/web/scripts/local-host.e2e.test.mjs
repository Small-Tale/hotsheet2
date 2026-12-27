import { execFile, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  appendFile,
  chmod,
  copyFile,
  cp,
  link,
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  realpath,
  rename,
  rm,
  stat,
  writeFile,
} from 'node:fs/promises';
import { createServer } from 'node:net';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { chromium } from '@playwright/test';
import { afterAll, beforeAll, it } from 'vitest';

import { ALTERNATE_REVISION_BUILD_TIMEOUT_MS, alternateRevisionFixture } from './alternate-revision-fixture.mjs';
import { cargoDebugBinary } from './cargo-debug-binary.mjs';
import { launchOnce } from './first-launch.mjs';
import { fixtureBrowserMarker, fixtureProjectId, startLocalHostFixture } from './local-host-fixture-owner.mjs';
import { assertFixtureCli, assertFixtureServer } from './test-fixture-capabilities.mjs';
import { windowsProcessTable } from './windows-process-table.mjs';

// HS2-587N4D: `npm run prod` serves the built client through the same local bridge without Vite.
const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..'),
  repoRoot = resolve(webRoot, '../..'),
  run = promisify(execFile),
  viteCli = resolve(webRoot, 'node_modules/vite/bin/vite.js');

async function availablePort() {
  const server = createServer();
  await new Promise((resolveListen, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolveListen));
  const address = server.address();
  await new Promise((resolveClose) => server.close(resolveClose));
  if (!address || typeof address === 'string') throw new Error('Could not allocate a test port.');
  return address.port;
}

/**
 * Which startup phase a host that has not announced readiness is in (HS2-SNH42P). The host prints
 * its binary selection before it snapshots the binaries, then its ready line once it listens.
 */
function hostStartupPhase(output) {
  if (!/Using (release|debug) Hot Sheet binaries/u.test(output))
    return 'loading the host module or selecting binaries (no selection line yet)';
  return 'snapshotting the launch artifacts or binding its listener (selection printed, no ready line)';
}

function captureHostOutput(child, append) {
  let stdout = '',
    output = '';
  child.stdout.on('data', (chunk) => {
    stdout += chunk;
    output += chunk;
    append(chunk);
  });
  child.stderr.on('data', (chunk) => {
    output += chunk;
    append(chunk);
  });
  return { stdout: () => stdout, output: () => output };
}

/**
 * Wait for the host's own readiness signal: the ready line it prints once its listener accepts
 * connections and its client URL is published (HS2-SNH42P). A cold CI disk can take longer than any
 * fixed deadline to copy the debug binaries, so only the host exiting or the test's own timeout
 * (`signal`) ends the wait, and either failure names the startup phase and elapsed time.
 */
async function waitForHost(child, { stdout, output }, signal) {
  const started = Date.now(),
    stream = child.stdout;
  // HS2-VZDF1S: the kernel picks the port. Another host may publish its own URL under the same home.
  const ready = /^Hot Sheet production client on (http:\/\/127\.0\.0\.1:[1-9]\d*)\/\r?\n/mu;
  const describe = () =>
    `${((Date.now() - started) / 1000).toFixed(1)} s after spawn, pid ${String(child.pid)}, ` +
    `while ${hostStartupPhase(output())}.\n${output()}`;
  const origin = await new Promise((resolveReady, reject) => {
    const cleanup = () => {
      stream.off('data', check);
      child.off('exit', exited);
      signal?.removeEventListener('abort', aborted);
    };
    // The capture listener appends each chunk before the readiness check runs.
    const check = () => {
        const match = ready.exec(stdout());
        if (!match) return;
        cleanup();
        resolveReady(match[1]);
      },
      exited = (code, exitSignal) => {
        cleanup();
        reject(new Error(`Local host exited (${String(code ?? exitSignal)}) ${describe()}`));
      },
      aborted = () => {
        cleanup();
        const error = new Error(`Local host was not ready ${describe()}`);
        // A timed-out test reports only its timeout; keep the cause in the test's output too.
        console.error(error.message);
        reject(error);
      };
    stream.on('data', check);
    child.once('exit', exited);
    signal?.addEventListener('abort', aborted, { once: true });
    if (child.exitCode !== null || child.signalCode !== null) exited(child.exitCode, child.signalCode);
    else if (signal?.aborted) aborted();
    else check();
  });
  const response = await fetch(origin);
  if (!response.ok) throw new Error(`Local host announced ${origin} but answered ${String(response.status)}.`);
  return origin;
}

/** Live fixture processes, including the broker whose socket lives under /tmp. */
async function processesUsing(home) {
  const projectId = await fixtureProjectId(home);
  // HS2-XP3Y4D: Windows has no `ps`. Read process command lines through the same
  // native process inventory used by the owned-server fixture, without inserting
  // the synthetic home path into a PowerShell expression. One warm helper answers every
  // poll; a PowerShell cold start per poll cost 0.7-1.0 s each (HS2-S5BQRD, HS2-GDARTB).
  const lines =
    process.platform === 'win32'
      ? [...(await windowsProcessTable().snapshot()).values()].map((row) => `${row.pid} ${row.command}`)
      : (await run('ps', ['-Ao', 'pid=,command='])).stdout.split('\n');
  return lines
    .filter(
      (line) =>
        line.includes(home) ||
        (line.includes(` ${projectId}`) &&
          (line.includes('--terminal-broker-process') || line.includes('hotsheet-terminal-broker'))),
    )
    .map((line) => line.trim());
}

async function fixtureBrokers(home) {
  const brokers = (await processesUsing(home)).filter((line) =>
    /--terminal-broker-process|hotsheet-terminal-broker/u.test(line),
  );
  return Promise.all(
    brokers.map(async (line) => {
      // These hosts stage only the server, so the broker uses its executable with this flag.
      // Windows quotes the executable when its path contains spaces.
      const match = /^(\d+)\s+(.+?)\s+--terminal-broker-process(?:\s|$)/u.exec(line);
      if (!match) throw new Error(`Unexpected fixture broker launch: ${line}`);
      return { pid: Number(match[1]), executable: await realpath(match[2].replace(/^"|"$/gu, '')) };
    }),
  );
}

async function expectFixtureBroker(home, server, expect) {
  // HS2-2TD7M7: Windows uses the in-process TerminalManager.
  if (process.platform === 'win32') {
    expect(await fixtureBrokers(home)).toEqual([]);
    return undefined;
  }
  const expectedExecutable = await realpath(server.executable);
  let brokers;
  await expect
    .poll(async () => {
      brokers = await fixtureBrokers(home);
      return brokers.map(({ executable }) => executable);
    })
    .toEqual([expectedExecutable]);
  return brokers[0];
}

function signalTestProcess(pid, signal) {
  if (pid <= 1) return;
  try {
    process.kill(pid, signal);
  } catch (error) {
    if (error?.code !== 'ESRCH') throw error;
  }
}

/**
 * Stop the machine server the host supervised under `home` (HS2-WQ65KT). The CLI must see the same
 * HOTSHEET_HOME to find that server's discovery record, and match the build the host launched.
 */
async function stopMachineServer(home) {
  // Forced: the pinned production host owns this server, and an ordinary stop refuses it (HS2-9AWEX5).
  const stop = await run(
    workingTreeBinaries.HOTSHEET_CLI_BIN,
    ['serve', '-C', resolve(home, 'server-bootstrap.hs2'), '--stop', '--force'],
    { env: { ...process.env, HOTSHEET_HOME: home } },
  ).catch((error) => error);
  const deadline = Date.now() + 10_000;
  while ((await processesUsing(home)).length > 0 && Date.now() < deadline)
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  const survivors = await processesUsing(home);
  if (survivors.length > 0) {
    for (const line of survivors) {
      const pid = Number(line.match(/^\d+/)?.[0]);
      signalTestProcess(pid, 'SIGTERM');
    }
    const forceDeadline = Date.now() + 5_000;
    while ((await processesUsing(home)).length > 0 && Date.now() < forceDeadline)
      await new Promise((resolveWait) => setTimeout(resolveWait, 100));
    for (const line of await processesUsing(home)) {
      const pid = Number(line.match(/^\d+/)?.[0]);
      signalTestProcess(pid, 'SIGKILL');
    }
    const killDeadline = Date.now() + 5_000;
    while ((await processesUsing(home)).length > 0 && Date.now() < killDeadline)
      await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  const remaining = await processesUsing(home);
  if (remaining.length > 0)
    throw new Error(`Test machine server cleanup failed: ${remaining.join('; ')}; stop: ${String(stop)}`);
}

// Build the production bundles in an isolated directory without the test runner's Vite mode.
const productionEnvironment = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !name.startsWith('VITEST') && name !== 'NODE_ENV' && name !== 'TEST'),
);
productionEnvironment.HOTSHEET_TEST_SERVER_OWNER_PID = 'host';

// Exercise the working tree's server, not a possibly stale release build the host would prefer.
// HS2-XP3Y4D: Cargo writes `.exe` images on Windows, and a copy must keep that suffix to run.
const exe = process.platform === 'win32' ? '.exe' : '';
const workingTreeBinaries = {
  HOTSHEET_SERVER_BIN: cargoDebugBinary(repoRoot, 'hotsheet-server'),
  HOTSHEET_CLI_BIN: cargoDebugBinary(repoRoot, 'hotsheet-cli'),
  HOTSHEET_MIGRATE_BIN: cargoDebugBinary(repoRoot, 'hotsheet-migrate'),
};

/** The bootstrap machine server's registration under `home` (pid, launcher, build), or undefined. */
async function machineServer(home) {
  try {
    const id = await fixtureProjectId(home);
    return JSON.parse(await readFile(resolve(home, 'instances', `${id}.json`), 'utf8'));
  } catch {
    return undefined;
  }
}

/**
 * Give `source` a new path at `destination` (HS2-2FHHX7). The fixtures need distinct, deletable
 * binary paths, not new bytes: the host's own launch snapshot is what keeps it independent of them.
 * Copying the three debug binaries (about 460 MB) per path, three paths at once across this file's
 * concurrent tests, saturated a loaded CI disk for 31 to 44 s before the host even started, so
 * hard-link instead. Deleting or renaming over a link removes only that name, never the target
 * build. `fresh` (or a failed link, for example across devices) writes a real copy: a new file,
 * as a rebuild produces.
 */
async function placeBinary(source, destination, { fresh = false } = {}) {
  if (!fresh) {
    try {
      await link(source, destination);
      return;
    } catch {
      // Fall back to a copy: another device, or a file system without hard links.
    }
  }
  await copyFile(source, destination);
  await chmod(destination, (await stat(source)).mode & 0o777);
}

async function copyBinaries(directory, { fresh = false, binaries = workingTreeBinaries } = {}) {
  await mkdir(directory, { recursive: true });
  return Object.fromEntries(
    await Promise.all(
      Object.entries(binaries).map(async ([variable, source]) => {
        const destination = resolve(directory, `${variable.toLowerCase()}${exe}`);
        // A server started from an earlier copy may still be executing `destination`; Linux
        // refuses to overwrite a running executable (ETXTBSY) but allows replacing it by rename.
        const staged = `${destination}.${process.pid}.${Date.now()}.tmp`;
        await placeBinary(source, staged, { fresh });
        await rename(staged, destination);
        // A fresh copy is a new executable to macOS; its first launch must not be timed (HS2-04D6DW).
        launchOnce(destination);
        return [variable, destination];
      }),
    ),
  );
}

async function openThrough(origin, root, ticketStore) {
  const response = await fetch(`${origin}/__hotsheet/projects/open`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ root, ticketStore }),
  });
  return { status: response.status, body: await response.json() };
}

let fixture, buildRoot, ownershipBuildRoot, alternateBuild;
beforeAll(async () => {
  assertFixtureServer(workingTreeBinaries.HOTSHEET_SERVER_BIN);
  const revision = JSON.parse(
    (await run(workingTreeBinaries.HOTSHEET_SERVER_BIN, ['--revision-status'])).stdout,
  ).build_revision;
  alternateBuild = await alternateRevisionFixture(repoRoot, revision);
}, ALTERNATE_REVISION_BUILD_TIMEOUT_MS);
beforeAll(async () => {
  assertFixtureServer(workingTreeBinaries.HOTSHEET_SERVER_BIN);
  assertFixtureCli(workingTreeBinaries.HOTSHEET_CLI_BIN);
  // Warm the process-table helper while the client builds; cleanup polls must not pay its cold start (HS2-S5BQRD).
  const warming = process.platform === 'win32' ? windowsProcessTable().warm() : undefined;
  // Awaited below; until then a failed warm-up is not an unhandled rejection.
  warming?.catch(() => {});
  const target = resolve(webRoot, 'target');
  await mkdir(target, { recursive: true });
  fixture = await startLocalHostFixture(target);
  buildRoot = resolve(fixture.build, 'client');
  const clientBuild = run(
    process.execPath,
    [viteCli, 'build', '--outDir', resolve(buildRoot, 'dist'), '--emptyOutDir'],
    {
      cwd: webRoot,
      env: productionEnvironment,
    },
  );
  await Promise.all([fixture.watch(clientBuild.child), clientBuild]);
  const hostBuild = run(
    process.execPath,
    [viteCli, 'build', '--ssr', 'src/local-host.ts', '--outDir', resolve(buildRoot, 'dist-host'), '--emptyOutDir'],
    {
      cwd: webRoot,
      env: productionEnvironment,
    },
  );
  await Promise.all([fixture.watch(hostBuild.child), hostBuild]);
  // The first test deletes its build outputs to prove the snapshot; the ownership test needs its own.
  ownershipBuildRoot = resolve(fixture.build, 'ownership');
  await cp(buildRoot, ownershipBuildRoot, { recursive: true });
  await warming;
}, 180_000);
afterAll(async () => {
  if (process.platform === 'win32') windowsProcessTable().close();
  await fixture?.finish();
});

/**
 * Windows budget multiplier, measured (HS2-GDARTB). One run of this file's two tests starts 737 `git`
 * processes from the machine server (352 `rev-parse`; one repository discovery repeats 96 times). A
 * `git --version` spawn costs 14 ms on macOS and 90-135 ms on the Windows 11 ARM64 VM, whether or not
 * the parent has a console, so the same flow runs 4-5x longer on the Windows runners: about 100-130 s
 * against 120 s. HS2-CBZV9W caches repeated discovery: on macOS the run now starts about 635 (from 774),
 * and each machine server about 300 (from 388); the rest are status, commit and per-process probes.
 * Windows keeps 2x until its runners are measured inside 120 s
 * (docs/git-discovery-cache-2026-11-25.md).
 */
const windowsBudget = process.platform === 'win32' ? 2 : 1;

// HS2-KK3YYS: the two tests run one after the other, not concurrently (HS2-XSP0GJ). Every host
// start synchronously snapshots about 600 MB of debug binaries, and the ownership test also writes
// a fresh copy of them. On the CI disk, overlapping those writes stretched one host start to 45 s and
// left the next one still snapshotting at the 120 s limit, while slowing every other file's IO in
// the job (HS2-PA1X6E). Each budget now covers only its own test's copies. They still share one build.
it(
  'serves the production client and the local bridge without Vite',
  async ({ expect, signal }) => {
    const home = resolve(fixture.data, 'home');
    const legacyRuntime = resolve(fixture.data, 'legacy-runtime');
    await mkdir(home);
    let log = '',
      child,
      other,
      otherBuildRoot,
      legacySnapshot,
      browser;
    const append = (chunk) => (log += chunk);
    // HS2-NJBE9K: this test normally takes about 51 s in CI but once ran into its 120 s limit with no
    // sign of where. Each phase is recorded, and a timeout prints the phase it stopped in.
    const started = Date.now(),
      phases = [];
    const phase = (name) => phases.push(`${name}@${String(Date.now() - started)}ms`);
    signal.addEventListener(
      'abort',
      () =>
        console.error(
          `HS2-NJBE9K local-host test stopped in phase ${phases.at(-1) ?? 'setup'} after ${String(Date.now() - started)} ms; phases: ${phases.join(', ')}; host log tail: ${log.slice(-1500)}`,
        ),
      { once: true },
    );
    // Everything that can fail runs inside the try, so the host and its machine server are always
    // stopped: a browser that failed to launch used to leave both running (HS2-WQ65KT).
    try {
      phase('copy plugins');
      // HS2-6VQ5RV: a private checkout whose setup templates the test edits after the host starts.
      const checkout = resolve(home, 'checkout');
      await cp(resolve(repoRoot, 'plugins'), resolve(checkout, 'plugins'), { recursive: true });
      phase('link binaries');
      const candidateBin = resolve(home, 'candidate-bin');
      await mkdir(candidateBin);
      const candidates = Object.fromEntries(
        await Promise.all(
          Object.entries(workingTreeBinaries).map(async ([variable, source]) => {
            const destination = resolve(candidateBin, `${variable.toLowerCase()}${exe}`);
            await placeBinary(source, destination);
            // Launch each copy once before the host probes it, so its startup window is not spent (HS2-04D6DW, HS2-B74N07).
            launchOnce(destination);
            return [variable, destination];
          }),
        ),
      );
      // HS2-2FHHX7: the fixture writes no binary bytes before the host starts. On one device the
      // candidate shares the build's file; across devices placeBinary falls back to a copy.
      const [built, candidate] = await Promise.all([
        stat(workingTreeBinaries.HOTSHEET_SERVER_BIN),
        stat(candidates.HOTSHEET_SERVER_BIN),
      ]);
      if (process.platform !== 'win32' && built.dev === candidate.dev) expect(candidate.ino).toBe(built.ino);
      phase('revision probe');
      const revision = JSON.parse(
        (await run(workingTreeBinaries.HOTSHEET_SERVER_BIN, ['--revision-status'])).stdout,
      ).build_revision;
      phase('start host');
      await mkdir(legacyRuntime);
      child = spawn(process.execPath, [resolve(buildRoot, 'dist-host/local-host.js'), '--port', '0'], {
        cwd: webRoot,
        env: {
          ...productionEnvironment,
          ...candidates,
          HOT_SHEET_BUILD_REVISION: revision,
          HOTSHEET_HOME: home,
          HOTSHEET_REPO_ROOT: checkout,
          TMPDIR: legacyRuntime,
          TMP: legacyRuntime,
          TEMP: legacyRuntime,
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      const output = captureHostOutput(child, append);
      await fixture.watch(child);
      browser = await chromium.launch({ args: [fixtureBrowserMarker(fixture.data, 'browser-home')] });
      const origin = await waitForHost(child, output, signal);
      // HS2-D2JQ9A: the host says which server build it launches (release when one is built), and it
      // says so before its ready line, which waitForHost has already seen (HS2-SNH42P).
      expect(log).toMatch(/Using (release|debug) Hot Sheet binaries/);
      phase('copy client build');
      // A second pinned host later in this test needs the same build after the working outputs are gone.
      otherBuildRoot = resolve(fixture.build, 'other');
      await cp(buildRoot, otherBuildRoot, { recursive: true });
      // Working builds can replace or delete their outputs while this host stays on its launch snapshot.
      await rm(resolve(buildRoot, 'dist'), { recursive: true });
      for (const candidate of Object.values(candidates)) await rm(candidate);
      phase('load production client');
      const page = await browser.newPage(),
        requests = [],
        pageErrors = [];
      page.on('request', (request) => requests.push(new URL(request.url()).pathname));
      page.on('pageerror', (error) => pageErrors.push(error.message));
      await page.goto(`${origin}/`);
      await page.getByRole('button', { name: 'Open Project' }).first().waitFor();
      await page.waitForLoadState('networkidle');
      expect(pageErrors).toEqual([]);
      expect(
        requests.filter((path) => path.startsWith('/@') || path.includes('/node_modules/') || path.startsWith('/src/')),
      ).toEqual([]);
      expect(requests.filter((path) => path.startsWith('/assets/')).length).toBeLessThanOrEqual(6);
      // The pinned production host serves the built document for the catalog and app routes (HS2-EF4BGZ).
      for (const pathname of ['/ux-demo', '/settings/anything']) {
        const document = await fetch(`${origin}${pathname}`);
        expect(document.status).toBe(200);
        expect(await document.text()).toContain('<main id="app" class="kui-app-root" data-viewport="locked">');
      }
      // The bridge is live: it supervises a real machine server under the isolated home.
      const checkouts = await fetch(`${origin}/__hotsheet/checkouts`);
      expect(checkouts.status).toBe(200);
      expect(Array.isArray(await checkouts.json())).toBe(true);

      phase('open project');
      // HS2-ARJ9J1: a project's store is hosted while a tab has it open, unhosted when the last
      // tab closes it, and hosted again by the next request through that project.
      const project = resolve(home, 'app'),
        ticketStore = resolve(home, 'app.hs2');
      await mkdir(project);
      await run(workingTreeBinaries.HOTSHEET_CLI_BIN, ['-C', ticketStore, 'init', '--prefix', 'LH'], {
        env: { ...process.env, HOTSHEET_HOME: home },
      });
      // Simulate the first upgrade restart: an existing Codex session retains the previous
      // host's hook command after that host has already removed its disposable snapshot.
      // The compatibility path must be a direct child of this host's temporary root.
      legacySnapshot = await mkdtemp(resolve(legacyRuntime, 'hotsheet-local-host-'));
      const previousHookCli = resolve(legacySnapshot, 'bin/hotsheet-cli');
      await mkdir(resolve(project, '.codex'));
      await writeFile(
        resolve(project, '.codex/hooks.json'),
        JSON.stringify({
          hooks: { PermissionRequest: [{ hooks: [{ command: `${previousHookCli} permission-hook --agent codex` }] }] },
        }),
      );
      await rm(legacySnapshot, { recursive: true });
      const opened = await fetch(`${origin}/__hotsheet/projects/open`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ root: project, ticketStore }),
      });
      expect(opened.status).toBe(201);
      const openedBody = await opened.json();
      expect(openedBody.setupWarning).toBeUndefined();
      const { id, apiPath } = openedBody,
        api = `${origin}${apiPath}`;
      // /projects/open schedules a second setup refresh in the server. Check the hook only
      // after that writer has finished, so this proves the final command survives both paths.
      await expect
        .poll(
          async () => {
            const response = await fetch(`${api}/lifecycle/quiescence`);
            expect(response.status).toBe(200);
            const { report } = await response.json();
            return report.blockers.some((blocker) => blocker.kind === 'setup_refreshes');
          },
          { timeout: 10_000 },
        )
        .toBe(false);
      // The host has already removed its working CLI build. A Codex process that keeps this
      // hook command through the next host restart still needs an executable outside the snapshot.
      // HS2-QKH55A: the durable CLI keeps Cargo's `.exe` suffix on Windows, as local-host.ts writes it.
      const stableHookCli = resolve(home, `bin/hotsheet-cli${exe}`),
        codexHooks = JSON.parse(await readFile(resolve(project, '.codex/hooks.json'), 'utf8'));
      const hookCommand = codexHooks.hooks.PermissionRequest[0].hooks[0].command,
        expectedHookCommand = `${stableHookCli} permission-hook --agent codex`;
      if (hookCommand !== expectedHookCommand) {
        const snapshotCli = hookCommand.split(' ')[0],
          marker = await readFile(resolve(dirname(snapshotCli), '.stable-hook-cli'), 'utf8').catch(() => '<missing>'),
          server = await machineServer(home),
          serverEnvironment =
            process.platform === 'linux' && server?.pid
              ? await readFile(`/proc/${server.pid}/environ`, 'utf8').catch(() => '')
              : '',
          setupVariables = serverEnvironment
            .split('\0')
            .filter((entry) =>
              /^(HOTSHEET_HOME|HOTSHEET_HOOK_CLI_BIN|HOTSHEET_LOCAL_HOST_SNAPSHOT|HOTSHEET_SERVER_BIN|HOTSHEET_CLI_BIN)=/.test(
                entry,
              ),
            );
        throw new Error(
          `Hook CLI mismatch: expected=${expectedHookCommand}; actual=${hookCommand}; previous=${previousHookCli}; isPrevious=${snapshotCli === previousHookCli}; marker=${marker}; serverSetupEnv=${JSON.stringify(setupVariables)}; hostLog=${log.slice(-500)}`,
        );
      }
      expect((await run(stableHookCli, ['--help'])).stdout).toContain('permission-hook');
      // The legacy alias (codex-hook-compat.ts) serves pre-fix POSIX snapshot paths only: no pre-fix
      // host ran on Windows, and an extensionless `bin\hotsheet-cli` cannot be launched there (HS2-QKH55A).
      if (process.platform !== 'win32')
        expect((await run(previousHookCli, ['--help'])).stdout).toContain('permission-hook');
      phase('host and unhost project');
      const hostsProject = async () =>
        (await (await fetch(`${api}/stores`)).json()).some((store) => store.prefix === 'LH');
      // The tab names itself on its tickets channel poll, as the page does (docs/40 §40.15, HS2-S17XGB).
      expect((await fetch(`${api}/rt/tickets/poll?protocol=1&topic=store%3A*&wait_ms=0&client=e2e-tab`)).status).toBe(
        200,
      );
      expect(await hostsProject()).toBe(true);
      expect((await fetch(`${api}/close?client=e2e-tab`, { method: 'POST' })).status).toBe(204);
      let unhosted = false;
      for (let attempt = 0; attempt < 50 && !unhosted; attempt += 1) {
        unhosted = !(await hostsProject());
        if (!unhosted) await new Promise((resolveWait) => setTimeout(resolveWait, 100));
      }
      expect(unhosted).toBe(true);
      expect((await fetch(`${api}/checkouts/${encodeURIComponent(id)}/tickets`)).status).toBe(200);
      expect(await hostsProject()).toBe(true);

      phase('reopen after template edit');
      // HS2-6VQ5RV: setup templates change in the checkout after the host started (a source edit
      // without a relaunch). Refreshes and other devices must not see a setup banner.
      const pluginDirectory = (await readdir(resolve(checkout, 'plugins'), { withFileTypes: true })).find((entry) =>
        entry.isDirectory(),
      );
      const pluginFile = (await readdir(resolve(checkout, 'plugins', pluginDirectory.name))).find(Boolean);
      await appendFile(resolve(checkout, 'plugins', pluginDirectory.name, pluginFile), '\nedited after host start\n');
      const reopened = await fetch(`${origin}/__hotsheet/projects/open`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ root: project, ticketStore }),
      });
      expect(reopened.status).toBe(201);
      expect((await reopened.json()).setupWarning).toBeUndefined();
      const setupBanner = '[data-component="project-setup-warning-banner"]';

      phase('second client wide and phone');
      // A second browser client can render the project through the still-running production host.
      // Capture the connected state at the viewport of the reported failure and on a phone.
      await page.setViewportSize({ width: 1969, height: 1240 });
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).first().click();
      // The trusted desktop first asks where the project is hosted (HS2-BT4KN6).
      await page.getByRole('button', { name: 'Local Project' }).click();
      await page.getByRole('textbox', { name: 'Project Folder' }).fill(project);
      await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
      await page.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
      expect(await page.locator(setupBanner).count()).toBe(0);
      await page.reload();
      await page.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
      expect(await page.locator(setupBanner).count()).toBe(0);
      await mkdir(resolve(webRoot, 'target/visual-captures'), { recursive: true });
      await page.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-efewsc-connected-wide.png'),
        fullPage: true,
      });
      const phone = await browser.newPage({ viewport: { width: 390, height: 844 } });
      await phone.goto(origin);
      await phone.getByRole('button', { name: 'Open Project' }).first().click();
      // The trusted desktop first asks where the project is hosted (HS2-BT4KN6).
      await phone.getByRole('button', { name: 'Local Project' }).click();
      await phone.getByRole('textbox', { name: 'Project Folder' }).fill(project);
      await phone.getByRole('button', { name: 'Open Project', exact: true }).last().click();
      await phone.getByRole('combobox', { name: 'Ticket view' }).waitFor({ state: 'visible' });
      expect(await phone.locator(setupBanner).count()).toBe(0);
      await phone.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-efewsc-connected-narrow.png'),
        fullPage: true,
      });
      await phone.close();

      phase('project and ticket links');
      // A fresh browser has no remembered tabs; the server registry must supply the URL's project.
      const created = await run(
        workingTreeBinaries.HOTSHEET_CLI_BIN,
        ['-C', ticketStore, 'new', 'Linked ticket', '--category', 'task'],
        {
          env: { ...process.env, HOTSHEET_HOME: home },
        },
      );
      const slug = created.stdout.match(/LH-[A-Z0-9]+/)?.[0];
      expect(slug).toBeTruthy();
      const fresh = await browser.newContext();
      const linked = await fresh.newPage();
      await linked.goto(`${origin}/?project=${encodeURIComponent(project)}`);
      await linked.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
      expect(await linked.locator(setupBanner).count()).toBe(0);
      await linked.screenshot({ path: resolve(webRoot, 'target/visual-captures/hs2-r4209f-project-link.png') });
      const narrowLink = await browser.newPage({ viewport: { width: 390, height: 844 } });
      await narrowLink.goto(`${origin}/?project=${encodeURIComponent(project)}`);
      await narrowLink.getByRole('combobox', { name: 'Ticket view' }).waitFor({ state: 'visible' });
      await narrowLink.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-r4209f-project-link-narrow.png'),
      });
      await narrowLink.close();
      await linked.goto(`${origin}/?project=${encodeURIComponent(project)}&ticket=${slug}`);
      await linked.locator('[data-component="ticket-reader"][data-reader-active="true"]').waitFor({ state: 'visible' });
      await linked.screenshot({ path: resolve(webRoot, 'target/visual-captures/hs2-r4209f-ticket-link.png') });
      await fresh.close();

      phase('second pinned host');
      // HS2-46BKH7: a second pinned host on the same machine selected a build the shared machine
      // server does not run (another host replaced it). While that server is busy, the host must still
      // open the project through it and explain the deferred restart, instead of failing every open.
      await mkdir(resolve(project, '.hotsheet2'), { recursive: true });
      await writeFile(
        resolve(project, '.hotsheet2/settings.local.json'),
        JSON.stringify({
          commands: [
            {
              id: 'hold',
              title: 'Hold the server busy',
              program: process.execPath,
              args: ['-e', 'setTimeout(() => {}, 120_000)'],
            },
          ],
        }),
      );
      const hold = await fetch(`${api}/checkouts/${encodeURIComponent(id)}/commands/hold/run`, { method: 'POST' });
      expect(hold.status, await hold.clone().text()).toBe(202);
      other = spawn(process.execPath, [resolve(otherBuildRoot, 'dist-host/local-host.js'), '--port', '0'], {
        cwd: webRoot,
        env: {
          ...productionEnvironment,
          ...workingTreeBinaries,
          HOT_SHEET_BUILD_REVISION: `source-sha256:${'0'.repeat(64)}`,
          HOTSHEET_HOME: home,
          HOTSHEET_REPO_ROOT: checkout,
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      await fixture.watch(other);
      const otherOrigin = await waitForHost(other, captureHostOutput(other, append), signal);
      expect(otherOrigin).not.toBe(origin);
      const mismatched = await fetch(`${otherOrigin}/__hotsheet/projects/open`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ root: project, ticketStore }),
      });
      expect(mismatched.status).toBe(201);
      const mismatchedBody = await mismatched.json();
      expect(mismatchedBody.serverBuildNotice).toMatch(/busy with active work/);
      expect(mismatchedBody.serverBuildNotice).not.toMatch(/server:rebuild/);
      expect(mismatchedBody.compatibility.kind).toBe('compatible');
      // A refresh and another device both open through the running server and see the notice.
      phase('server build notice pages');
      const noticeBanner = '[data-component="server-build-notice-banner"]';
      const mismatchedWide = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      await mismatchedWide.goto(`${otherOrigin}/?project=${encodeURIComponent(project)}`);
      await mismatchedWide.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
      await mismatchedWide.locator(noticeBanner).waitFor({ state: 'visible' });
      await mismatchedWide.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-46bkh7-server-build-notice-wide.png'),
      });
      await mismatchedWide.reload();
      await mismatchedWide.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
      await mismatchedWide.locator(noticeBanner).waitFor({ state: 'visible' });
      await mismatchedWide.close();
      const mismatchedPhone = await browser.newPage({ viewport: { width: 390, height: 844 } });
      await mismatchedPhone.goto(`${otherOrigin}/?project=${encodeURIComponent(project)}`);
      await mismatchedPhone.getByRole('combobox', { name: 'Ticket view' }).waitFor({ state: 'visible' });
      await mismatchedPhone.locator(noticeBanner).waitFor({ state: 'visible' });
      expect(await mismatchedPhone.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
      await mismatchedPhone.screenshot({
        path: resolve(webRoot, 'target/visual-captures/hs2-46bkh7-server-build-notice-narrow.png'),
        fullPage: true,
      });
      await mismatchedPhone.close();
    } finally {
      phase('cleanup');
      await browser?.close();
      for (const host of [child, other]) {
        if (!host) continue;
        host.kill('SIGTERM');
        await new Promise((resolveExit) =>
          host.exitCode === null && host.signalCode === null ? host.once('exit', resolveExit) : resolveExit(),
        );
      }
      await stopMachineServer(home);
      const survivors = await processesUsing(home);
      await rm(home, { recursive: true, force: true });
      if (legacySnapshot) await rm(legacySnapshot, { recursive: true, force: true });
      if (otherBuildRoot) await rm(otherBuildRoot, { recursive: true, force: true });
      // Nothing the test started may outlive it: not the host, not its supervised machine server.
      expect(survivors).toEqual([]);
    }
  },
  120_000 * windowsBudget,
);

// HS2-9AWEX5: the pinned production host and a dev host (`npm run dev`) share one machine server per
// HOTSHEET_HOME. A dev host must never take that server over, and `server:rebuild`'s stop must not
// pull it out from under the production host. After every step a fresh browser on the pinned host
// opens the project without an error or a server-build notice.
// Runs after the production-client test, not beside it (HS2-KK3YYS).
it(
  'keeps the pinned host on its own machine server across different-revision dev hosts and rebuild stops',
  async ({ expect, signal }) => {
    const home = resolve(fixture.data, 'owner'),
      runtimeTemp = resolve(fixture.data, 'stable-dev'),
      devPort = await availablePort(),
      devOrigin = `http://127.0.0.1:${devPort}`,
      env = { ...process.env, HOTSHEET_HOME: home, HOTSHEET_TEST_SERVER_OWNER_PID: 'host' };
    let log = '',
      pinnedOrigin,
      pinned,
      dev,
      browser;
    const capture = (child) => {
      child.stdout.on('data', (chunk) => (log += chunk));
      child.stderr.on('data', (chunk) => (log += chunk));
    };
    try {
      await mkdir(home);
      const project = resolve(home, 'app'),
        ticketStore = resolve(home, 'app.hs2');
      await mkdir(project);
      await run(workingTreeBinaries.HOTSHEET_CLI_BIN, ['-C', ticketStore, 'init', '--prefix', 'OW'], { env });
      const pinnedBinaries = await copyBinaries(resolve(home, 'pinned-bin')),
        devBinaries = await copyBinaries(resolve(home, 'dev-bin'), { binaries: alternateBuild.binaries }),
        revision = JSON.parse(
          (await run(workingTreeBinaries.HOTSHEET_SERVER_BIN, ['--revision-status'])).stdout,
        ).build_revision;
      expect(alternateBuild.revision).not.toBe(revision);
      browser = await chromium.launch({
        args: [fixtureBrowserMarker(fixture.data, 'browser-owner')],
      });
      const freshOpenOnPinnedHost = async (step, capturePrefix) => {
        const context = await browser.newContext(),
          page = await context.newPage(),
          errors = [];
        page.on('pageerror', (error) => errors.push(error.message));
        await page.goto(`${pinnedOrigin}/?project=${encodeURIComponent(project)}`);
        await page.getByRole('heading', { name: 'Queue', level: 1 }).waitFor({ state: 'visible' });
        expect(await page.locator('[data-component="server-build-notice-banner"]').count(), step).toBe(0);
        expect(errors, step).toEqual([]);
        if (capturePrefix) {
          await mkdir(resolve(webRoot, 'target/visual-captures'), { recursive: true });
          await page.screenshot({ path: resolve(webRoot, `target/visual-captures/${capturePrefix}-wide.png`) });
          const phone = await context.newPage();
          await phone.setViewportSize({ width: 390, height: 844 });
          await phone.goto(`${pinnedOrigin}/?project=${encodeURIComponent(project)}`);
          await phone.getByRole('combobox', { name: 'Ticket view' }).waitFor({ state: 'visible' });
          await phone.getByText('No tickets yet').waitFor({ state: 'visible' });
          expect(await phone.locator('[data-component="server-build-notice-banner"]').count(), step).toBe(0);
          expect(await phone.evaluate(() => document.documentElement.scrollWidth), step).toBeLessThanOrEqual(390);
          await phone.screenshot({ path: resolve(webRoot, `target/visual-captures/${capturePrefix}-narrow.png`) });
        }
        await context.close();
      };

      // (b) A dev host starts first and launches the machine server from its own build.
      const devEnvironment = {
        ...process.env,
        ...devBinaries,
        HOTSHEET_HOME: home,
        HOTSHEET_TEST_SERVER_OWNER_PID: 'host',
        HOTSHEET_WEB_STABLE_TEMP_ROOT: runtimeTemp,
        HOTSHEET_STABLE_DEV_OWNED_STDIN: '1',
        HOT_SHEET_BUILD_REVISION: alternateBuild.revision,
      };
      delete devEnvironment.HOTSHEET_LOCAL_HOST_SNAPSHOT;
      dev = spawn(
        process.execPath,
        [resolve(webRoot, 'scripts/stable-dev.mjs'), '--port', String(devPort), '--strictPort'],
        { env: devEnvironment, stdio: ['pipe', 'pipe', 'pipe'] },
      );
      capture(dev);
      await fixture.watch(dev);
      const deadline = Date.now() + 90_000;
      while (Date.now() < deadline) {
        try {
          if ((await fetch(`${devOrigin}/`)).ok) break;
        } catch {
          /* Vite is still starting */
        }
        if (dev.exitCode !== null) throw new Error(`Dev host exited early.\n${log}`);
        await new Promise((resolveWait) => setTimeout(resolveWait, 200));
      }
      const devFirst = await openThrough(devOrigin, project, ticketStore);
      expect(devFirst.status, JSON.stringify(devFirst.body)).toBe(201);
      const devLaunched = await machineServer(home);
      expect(devLaunched?.launcher).toBe('stable-dev');
      expect(devLaunched?.build_revision).toBe(alternateBuild.revision);
      const devBroker = await expectFixtureBroker(home, devLaunched, expect);
      // HS2-ZY7YZH: the open scheduled a setup refresh in the server. The pinned host restarts only
      // an idle server and otherwise defers silently for the same build (HS2-46BKH7), keeping the
      // dev launcher until a later open. Under CI load that refresh outlived the pinned host's
      // startup, so wait until the dev-launched server reports no blocker before the host starts.
      await expect
        .poll(
          async () => {
            const response = await fetch(`${devOrigin}${devFirst.body.apiPath}/lifecycle/quiescence`);
            expect(response.status).toBe(200);
            return (await response.json()).report.blockers;
          },
          { timeout: 60_000 },
        )
        .toEqual([]);

      // The pinned host then takes ownership: the idle dev-launched server restarts onto its snapshot.
      pinned = spawn(process.execPath, [resolve(ownershipBuildRoot, 'dist-host/local-host.js'), '--port', '0'], {
        cwd: webRoot,
        env: { ...productionEnvironment, ...pinnedBinaries, HOT_SHEET_BUILD_REVISION: revision, HOTSHEET_HOME: home },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      await fixture.watch(pinned);
      pinnedOrigin = await waitForHost(
        pinned,
        captureHostOutput(pinned, (chunk) => (log += chunk)),
        signal,
      );
      expect(pinnedOrigin).not.toBe(devOrigin);
      const adopted = await openThrough(pinnedOrigin, project, ticketStore);
      expect(adopted.status, JSON.stringify(adopted.body)).toBe(201);
      expect(adopted.body.serverBuildNotice).toBeUndefined();
      const owned = await machineServer(home);
      expect(owned?.launcher).toBe('local-host-snapshot');
      expect(owned?.build_revision).toBe(revision);
      expect(owned?.pid).not.toBe(devLaunched.pid);
      // HS2-MBKXWY: the pinned host runs from its snapshot of the pinned-bin input.
      const pinnedBroker = await expectFixtureBroker(home, owned, expect);
      if (process.platform !== 'win32') {
        expect(pinnedBroker.executable).not.toBe(devBroker.executable);
        expect(pinnedBroker.pid).not.toBe(devBroker.pid);
      }
      await freshOpenOnPinnedHost('after the pinned host adopted the dev-launched server');

      // The dev host reopens through the pinned server and never restarts or replaces it.
      const devAgain = await openThrough(devOrigin, project, ticketStore);
      expect(devAgain.status, JSON.stringify(devAgain.body)).toBe(201);
      expect(devAgain.body.serverBuildNotice).toContain('belongs to the pinned production host');
      expect((await machineServer(home))?.pid).toBe(owned.pid);
      await freshOpenOnPinnedHost('after the dev host reopened');

      // HS2-A7FX4X: an actual newer schema takes the pinned-owner refusal path, rather
      // than the compatible different-build notice above. The real CLI can report this
      // numeric schema without claiming that it can write the future format.
      const newerProject = resolve(home, 'newer-app'),
        newerStore = resolve(home, 'newer-app.hs2');
      await mkdir(newerProject);
      await run(devBinaries.HOTSHEET_CLI_BIN, ['-C', newerStore, 'init', '--prefix', 'NS'], { env });
      const serverCompatibility = await fetch(`${devOrigin}${devAgain.body.apiPath}/compatibility`);
      expect(serverCompatibility.status).toBe(200);
      const newerSchema = (await serverCompatibility.json()).store_schema.max + 1,
        metadataPath = resolve(newerStore, 'hotsheet-store.json'),
        metadata = JSON.parse(await readFile(metadataPath, 'utf8'));
      await writeFile(metadataPath, `${JSON.stringify({ ...metadata, schemaVersion: newerSchema }, null, 2)}\n`);
      const snapshotStore = async (directory = newerStore) => {
        const entries = await readdir(directory, { withFileTypes: true });
        return Promise.all(
          entries
            .sort((a, b) => a.name.localeCompare(b.name))
            .map(async (entry) => {
              const path = resolve(directory, entry.name);
              return [
                entry.name,
                entry.isDirectory()
                  ? await snapshotStore(path)
                  : createHash('sha256')
                      .update(await readFile(path))
                      .digest('hex'),
              ];
            }),
        );
      };
      const beforeRefusal = await snapshotStore(),
        selected = JSON.parse(
          (await run(devBinaries.HOTSHEET_CLI_BIN, ['-C', newerStore, 'compatibility', '--json'], { env })).stdout,
        );
      expect(selected.selected_store_schema).toBe(newerSchema);
      expect(await snapshotStore()).toEqual(beforeRefusal);
      for (const attempt of [1, 2]) {
        const incompatible = await openThrough(devOrigin, newerProject, newerStore);
        expect(incompatible.status, `newer-schema attempt ${attempt}`).toBe(400);
        expect(incompatible.body.error).toContain('belongs to the pinned production host');
        expect(incompatible.body.error).toContain('will not restart or replace it');
        expect(incompatible.body.error).toContain('npm run prod:rebuild');
        expect(incompatible.body.error).toContain(revision);
        expect(await snapshotStore()).toEqual(beforeRefusal);
        expect((await machineServer(home))?.pid).toBe(owned.pid);
        expect((await machineServer(home))?.build_revision).toBe(revision);
        expect(await expectFixtureBroker(home, owned, expect)).toEqual(pinnedBroker);
      }
      const compatibleAfterRefusal = await openThrough(devOrigin, project, ticketStore);
      expect(compatibleAfterRefusal.status, JSON.stringify(compatibleAfterRefusal.body)).toBe(201);
      await freshOpenOnPinnedHost('after repeated newer-schema refusals');

      // (a) `npm run server:rebuild` ends with this stop. It is refused, so no host can relaunch the
      // server from another build; the dev host keeps attaching to the pinned server.
      const refused = await run(
        workingTreeBinaries.HOTSHEET_CLI_BIN,
        ['serve', '-C', resolve(home, 'server-bootstrap.hs2'), '--stop'],
        { env },
      ).then(
        () => undefined,
        (error) => error,
      );
      expect(refused, 'the ordinary stop must fail').toBeDefined();
      expect(String(refused.stderr)).toMatch(/refusing to stop[\s\S]*launcher=local-host-snapshot/);
      expect(String(refused.stderr)).toContain('--force');
      expect((await machineServer(home))?.pid).toBe(owned.pid);
      const afterRefusedStop = await openThrough(devOrigin, project, ticketStore);
      expect(afterRefusedStop.status).toBe(201);
      expect(afterRefusedStop.body.serverBuildNotice).toContain('belongs to the pinned production host');
      expect((await machineServer(home))?.pid).toBe(owned.pid);
      await freshOpenOnPinnedHost('after the refused server:rebuild stop');

      // (c) Rebuilding the dev host's binaries (here: replacing them in place) does not touch the
      // running pinned server; both hosts keep opening through it.
      await copyBinaries(resolve(home, 'dev-bin'), { fresh: true, binaries: alternateBuild.binaries });
      const afterRebuild = await openThrough(devOrigin, project, ticketStore);
      expect(afterRebuild.status).toBe(201);
      expect(afterRebuild.body.serverBuildNotice).toContain('belongs to the pinned production host');
      const pinnedAgain = await openThrough(pinnedOrigin, project, ticketStore);
      expect(pinnedAgain.status).toBe(201);
      expect(pinnedAgain.body.serverBuildNotice).toBeUndefined();
      expect((await machineServer(home))?.pid).toBe(owned.pid);
      expect((await machineServer(home))?.build_revision).toBe(revision);
      expect(await expectFixtureBroker(home, owned, expect)).toEqual(pinnedBroker);
      await freshOpenOnPinnedHost('after a dev rebuild', 'hs2-9awex5-pinned-after-dev-rebuild');

      // (d) HS2-FDTZX3: the protection lasts only while the pinned host runs. It holds a lease
      // naming itself; once it exits, an ordinary stop stops the server it left behind.
      const leasePath = resolve(home, 'instances', 'pinned-host.json');
      expect(JSON.parse(await readFile(leasePath, 'utf8')).pid).toBe(pinned.pid);
      const pinnedExited = new Promise((resolveExit) => pinned.once('exit', resolveExit));
      pinned.kill('SIGTERM');
      await pinnedExited;
      // HS2-KMHHJD: POSIX delivers SIGTERM and the host removes its lease on that clean exit.
      // Windows terminates the process outright, so the lease stays behind naming a dead pid,
      // which no reader treats as live; the stop below proves the protection ended either way.
      if (process.platform === 'win32') {
        const left = JSON.parse(await readFile(leasePath, 'utf8'));
        expect(left.pid).toBe(pinned.pid);
        expect(() => process.kill(left.pid, 0)).toThrow();
      } else await expect(readFile(leasePath, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' });
      expect((await machineServer(home))?.pid).toBe(owned.pid);
      const afterOwnerExit = await run(
        workingTreeBinaries.HOTSHEET_CLI_BIN,
        ['serve', '-C', resolve(home, 'server-bootstrap.hs2'), '--stop'],
        { env },
      );
      expect(String(afterOwnerExit.stdout)).toContain(`pid=${owned.pid}`);
      expect(String(afterOwnerExit.stdout)).toContain('pinned production host is no longer running');
      await expect.poll(() => machineServer(home), { timeout: 30_000 }).toBeUndefined();
    } finally {
      await browser?.close();
      for (const host of [dev, pinned]) {
        if (!host || host.exitCode !== null || host.signalCode !== null) continue;
        const exited = new Promise((resolveExit) => host.once('exit', resolveExit));
        host.kill('SIGTERM');
        const force = setTimeout(() => host.kill('SIGKILL'), 10_000);
        await exited;
        clearTimeout(force);
      }
      await stopMachineServer(home);
      // A detached terminal broker runs under this home: the dev-launched server started one from the
      // dev binary, and the pinned server replaced it with its own build while it was idle (HS2-H0WFJG).
      // Brokers deliberately outlive server stops and restarts (they idle-exit later), so stop this
      // test's broker explicitly rather than leaving it to its idle timeout.
      for (const line of await processesUsing(home))
        if (line.includes('--terminal-broker-process')) process.kill(Number(line.split(/\s+/)[0]), 'SIGTERM');
      const deadline = Date.now() + 10_000;
      while ((await processesUsing(home)).length > 0 && Date.now() < deadline)
        await new Promise((resolveWait) => setTimeout(resolveWait, 100));
      const survivors = await processesUsing(home);
      await rm(home, { recursive: true, force: true });
      await rm(runtimeTemp, { recursive: true, force: true });
      expect(survivors).toEqual([]);
    }
  },
  240_000 * windowsBudget,
);
