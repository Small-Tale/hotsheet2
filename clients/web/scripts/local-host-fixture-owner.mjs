import { execFile, fork } from 'node:child_process';
import { createHash } from 'node:crypto';
import { closeSync, openSync } from 'node:fs';
import { lstat, mkdtemp, readdir, realpath, rename, rm, rmdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join, relative, resolve, sep } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

import { descendantsIn, provenChild, windowsProcessTable } from './windows-process-table.mjs';

const run = promisify(execFile);
const OWNER_PREFIX = 'hotsheet-local-host-fixture-';
const DATA_HOMES = ['home', 'owner'];
const GENERATED = [
  'home/candidate-bin',
  'home/bin',
  'home/local-host-snapshots',
  'owner/pinned-bin',
  'owner/dev-bin',
  'owner/bin',
  'owner/local-host-snapshots',
  'stable-dev',
  'legacy-runtime',
];
const BUILDS = ['client', 'ownership', 'other'];
const WINDOWS = process.platform === 'win32';

async function pathInfo(path) {
  try {
    return await lstat(path);
  } catch (error) {
    if (error?.code === 'ENOENT') return undefined;
    throw error;
  }
}

async function allocatedBytes(path, seen = new Set()) {
  const info = await pathInfo(path);
  if (!info || info.isSymbolicLink()) return 0;
  if (info.isFile()) {
    const key = `${info.dev}:${info.ino}`;
    if (seen.has(key)) return 0;
    seen.add(key);
    // A hard link into the working Cargo output does not reclaim any of its data blocks.
    return info.nlink === 1 ? (info.blocks ?? Math.ceil(info.size / 512)) * 512 : 0;
  }
  if (!info.isDirectory()) return 0;
  let bytes = 0;
  for (const name of await readdir(path)) bytes += await allocatedBytes(join(path, name), seen);
  return bytes;
}

async function processTable() {
  if (WINDOWS) return windowsProcessTable().snapshot();
  const { stdout } = await run('ps', ['-axww', '-o', 'pid=,ppid=,lstart=,stat=,command='], {
    env: { ...process.env, LC_ALL: 'C' },
    timeout: 5000,
    maxBuffer: 8 * 1024 * 1024,
  });
  const result = new Map();
  for (const line of stdout.split('\n')) {
    if (!line.trim()) continue;
    const match = /^\s*(\d+)\s+(\d+)\s+(\S+\s+\S+\s+\d+\s+\S+\s+\d+)\s+(\S+)\s+(.*)$/u.exec(line);
    if (!match) throw new Error('Could not decode the fixture process inventory');
    const [, pid, ppid, started, state, command] = match;
    if (!state.startsWith('Z')) result.set(Number(pid), { pid: Number(pid), ppid: Number(ppid), started, command });
  }
  return result;
}

function sameProcess(one, another) {
  return (
    one && another && one.pid === another.pid && one.started === another.started && one.command === another.command
  );
}

function ownedPath(command, path) {
  const key = `${path}${sep}`;
  return WINDOWS ? command.toLowerCase().includes(key.toLowerCase()) : command.includes(key);
}

function matchesFixture(row, roots, projectIds) {
  const { command } = row;
  if (ownedPath(command, roots.build) && /[/\\]dist-host[/\\]local-host\.js"?(?:\s|$)/u.test(command)) return true;
  if (ownedPath(command, roots.data)) {
    if (/(?:^|[/\\])hotsheet-(?:server|cli|migrate)(?:\.exe)?"?(?:\s|$)/u.test(command)) return true;
    const argv = ` ${command.replaceAll('"', '')} `;
    if (
      argv.includes(' --remote-debugging-pipe ') &&
      ['browser-home', 'browser-owner'].some((browser) =>
        argv.includes(` ${fixtureBrowserMarker(roots.data, browser)} `),
      )
    )
      return true;
  }
  return (
    /(?:--terminal-broker-process|hotsheet-terminal-broker)/u.test(command) &&
    projectIds.some((id) => command.includes(` ${id} `))
  );
}

export function fixtureBrowserMarker(data, browser) {
  // Attribution only. Chromium does not use this flag for its profile or cache.
  return `--hotsheet-fixture-owner=${join(data, browser, 'cache')}`;
}

export async function fixtureProjectId(home) {
  const bootstrap = join(home, 'server-bootstrap.hs2');
  const canonical = await realpath(bootstrap).catch((error) => {
    if (error?.code === 'ENOENT') return bootstrap;
    throw error;
  });
  return createHash('sha256').update(canonical).digest('hex').slice(0, 16);
}

function matchingProcesses(table, roots, pinned, projectIds) {
  const owners = [...table.values()].filter(
    (row) =>
      row.pid > 1 &&
      row.pid !== process.pid &&
      (sameProcess(row, pinned.get(row.pid)) || matchesFixture(row, roots, projectIds)),
  );
  for (const row of owners) {
    pinned.set(row.pid, row);
    for (const pid of descendantsIn(table, row.pid)) {
      if (pid > 1 && pid !== process.pid && !pinned.has(pid)) pinned.set(pid, table.get(pid));
    }
  }
  return [...pinned.values()].filter((row) => sameProcess(row, table.get(row.pid)));
}

async function stopFixtureProcesses(roots, pinned) {
  const projectIds = await Promise.all(DATA_HOMES.map((name) => fixtureProjectId(join(roots.data, name))));
  const observed = new Set();
  const signaled = { SIGTERM: [], SIGKILL: [] };
  for (const signal of ['SIGTERM', 'SIGKILL']) {
    const table = await processTable();
    const active = matchingProcesses(table, roots, pinned, projectIds);
    for (const row of active) {
      observed.add(row.pid);
      try {
        process.kill(row.pid, signal);
        signaled[signal].push(row.pid);
      } catch (error) {
        if (error?.code !== 'ESRCH') throw error;
      }
    }
    const deadline = Date.now() + 4000;
    for (;;) {
      const remaining = matchingProcesses(await processTable(), roots, pinned, projectIds);
      if (!remaining.length) return { exited: [...observed], signaled };
      if (Date.now() >= deadline) break;
      await delay(100);
    }
  }
  throw new Error('Owned fixture processes had not exited by the cleanup deadline');
}

async function removeGenerated(roots) {
  const leaves = [...GENERATED.map((name) => join(roots.data, name)), ...BUILDS.map((name) => join(roots.build, name))];
  for (const path of leaves) {
    const root = path.startsWith(roots.data + sep) ? roots.data : roots.build;
    let parent = root;
    for (const segment of relative(root, path).split(sep)) {
      parent = join(parent, segment);
      const info = await pathInfo(parent);
      if (!info) break;
      if (!info.isDirectory() || (await realpath(parent)) !== parent) {
        throw new Error('A generated fixture path was replaced or redirected');
      }
    }
  }
  const bytes = async () => {
    const seen = new Set();
    let sum = 0;
    for (const path of leaves) sum += await allocatedBytes(path, seen);
    return sum;
  };
  const allocatedBefore = await bytes();
  for (const path of leaves) await rm(path, { force: true, recursive: true, maxRetries: 3, retryDelay: 100 });
  return { allocatedBefore, allocatedAfter: await bytes() };
}

function waitForChild(child, condition, message) {
  return new Promise((resolveWait, reject) => {
    const timer = setTimeout(() => finish(new Error(message)), 30_000);
    const onMessage = (data) => {
      if (condition(data)) finish(undefined, data);
    };
    const onExit = () => finish(new Error(message));
    const finish = (error, data) => {
      clearTimeout(timer);
      child.off('message', onMessage);
      child.off('exit', onExit);
      child.off('error', finish);
      if (error) reject(error);
      else resolveWait(data);
    };
    child.on('message', onMessage);
    child.once('exit', onExit);
    child.once('error', finish);
  });
}

// HS2-NDAWVQ: the detached owner survives a signal to the Vitest worker's entire process group.
// Its IPC connection closes on graceful and forced worker exits. The worker waits for the owner
// before launching fixtures, so even an interrupted build has a cleanup owner.
export async function startLocalHostFixture(buildParent) {
  const data = await mkdtemp(join(await realpath(tmpdir()), OWNER_PREFIX));
  const build = await mkdtemp(join(await realpath(buildParent), OWNER_PREFIX));
  const roots = { data: await realpath(data), build: await realpath(build) };
  const report = openSync(join(roots.data, 'cleanup.log'), 'a');
  let child;
  try {
    child = fork(import.meta.filename, ['--fixture-guardian'], {
      detached: true,
      execArgv: [],
      stdio: ['ignore', report, report, 'ipc'],
      windowsHide: true,
    });
  } finally {
    closeSync(report);
  }
  const ready = waitForChild(child, (reply) => reply?.ready === true, 'Fixture cleanup owner did not start');
  child.send({ roots, workerPid: process.pid });
  await ready;
  child.unref();
  child.channel?.unref();
  let serial = 0;
  return {
    ...roots,
    async watch(processHandle) {
      if (!processHandle.pid) return;
      serial += 1;
      const key = serial;
      const watched = waitForChild(child, (reply) => reply?.key === key, 'Fixture owner could not pin the child');
      child.send({ key, pid: processHandle.pid });
      const reply = await watched;
      if (!reply.ok) throw new Error('The cleanup owner could not attribute a fixture child');
    },
    async finish() {
      const cleaned = waitForChild(
        child,
        (reply) => typeof reply?.success === 'boolean',
        'Fixture cleanup owner did not finish',
      );
      child.ref();
      const exited = new Promise((resolveExit) => child.once('exit', resolveExit));
      child.send({ finished: true });
      const reply = await cleaned;
      await exited;
      if (!reply.success) throw new Error('Fixture cleanup failed; see its private cleanup report');
      if ((await readdir(roots.data)).every((name) => name === 'cleanup.log')) {
        await rm(join(roots.data, 'cleanup.log'), { force: true });
        await rmdir(roots.data);
      }
    },
  };
}

export async function publishInterruptedSummary(root, summary, write = writeFile) {
  const path = join(root, 'interrupted-summary.json');
  const pending = path + '.pending';
  // HS2-CKS05J: the reader treats the final filename as the readiness signal.
  await write(pending, JSON.stringify(summary) + '\n', { flag: 'wx' });
  await rename(pending, path);
}

async function runGuardian({ roots, workerPid }) {
  const identity = async (root) => {
    const info = await lstat(root);
    if (!info.isDirectory() || !basename(root).startsWith(OWNER_PREFIX) || (await realpath(root)) !== root) {
      throw new Error('Fixture cleanup root is not the generated private directory');
    }
    return `${info.dev}:${info.ino}`;
  };
  const directories = [roots.data, roots.build];
  const initialRoots = await Promise.all(directories.map(identity));
  const initial = await processTable();
  const worker = initial.get(workerPid);
  const known = new Map();
  let task = Promise.resolve();
  let stopping = false;
  const cleanup = async (normal) => {
    if (stopping) return;
    stopping = true;
    const start = Date.now();
    let success = false;
    try {
      await task;
      if (!normal) {
        const deadline = Date.now() + 10_000;
        for (;;) {
          if (!sameProcess(worker, (await processTable()).get(workerPid))) break;
          if (Date.now() >= deadline) throw new Error('Fixture worker still owns its directories');
          await delay(100);
        }
      }
      const currentRoots = await Promise.all(directories.map(identity));
      if (currentRoots.some((entry, index) => entry !== initialRoots[index])) {
        throw new Error('An owned fixture root was replaced');
      }
      const processes = await stopFixtureProcesses(roots, known);
      const sizes = await removeGenerated(roots);
      const summary = { normal, ...processes, elapsedMs: Date.now() - start, ...sizes };
      console.log(JSON.stringify(summary));
      if (normal) {
        await rmdir(roots.build);
        // Existing fixture hooks remove the synthetic stores. Keeping the log open does not
        // prevent the owner from closing its process, including on Windows.
      } else {
        await publishInterruptedSummary(roots.data, summary);
      }
      success = true;
    } catch (error) {
      console.error(error.message);
      await writeFile(join(roots.data, 'cleanup-failed.txt'), error.message + '\n').catch(() => {});
      process.exitCode = 1;
    } finally {
      if (WINDOWS) windowsProcessTable().close();
      if (process.connected) process.send({ success }, () => process.disconnect());
    }
  };
  process.on('disconnect', () => void cleanup(false));
  process.on('message', (message) => {
    if (message.finished) {
      void cleanup(true);
    } else if (Number.isSafeInteger(message.pid) && message.pid > 1) {
      task = task.then(async () => {
        const table = await processTable();
        const row = table.get(message.pid);
        // A ppid alone does not prove the worker started it on Windows (HS2-2XEDBD).
        const child = row?.ppid === workerPid && provenChild(row, worker?.started);
        if (child) known.set(row.pid, row);
        if (process.connected) process.send({ key: message.key, ok: !row || child }, () => {});
      });
      // Cleanup reports any failed process inventory. Keep it from becoming an unhandled rejection.
      task.catch(() => {});
    }
  });
  if (process.connected) process.send({ ready: true }, () => {});
  else await cleanup(false);
}

if (process.argv[2] === '--fixture-guardian' && resolve(process.argv[1]) === import.meta.filename) {
  process.once('message', (config) => {
    runGuardian(config).catch((error) => {
      console.error(error.message);
      if (WINDOWS) windowsProcessTable().close();
      process.exitCode = 1;
      if (process.connected) process.disconnect();
    });
  });
}
