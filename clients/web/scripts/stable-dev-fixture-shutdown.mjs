import { execFile } from 'node:child_process';
import { readFile, realpath, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';

import { fixtureProjectId } from './local-host-fixture-owner.mjs';
import { windowsProcessTable } from './windows-process-table.mjs';

const run = promisify(execFile);

/** Field 22 follows the parenthesized comm, which may contain spaces and closing parentheses. */
export function parseLinuxProcessStart(stat) {
  const close = stat.lastIndexOf(')');
  const started =
    /^\d+ \(/u.test(stat) && close > 0
      ? stat
          .slice(close + 2)
          .trim()
          .split(/\s+/u)[19]
      : undefined;
  if (!started || !/^[1-9]\d*$/u.test(started)) throw new Error('Could not read the Linux process start ticks');
  return started;
}

async function linuxProcessStart(pid) {
  try {
    return parseLinuxProcessStart(await readFile(`/proc/${pid}/stat`, 'utf8'));
  } catch (error) {
    if (error?.code === 'ENOENT' || error?.code === 'ESRCH') return undefined;
    throw error;
  }
}

export async function inspectFixtureProcess(pid) {
  if (process.platform === 'win32') return (await windowsProcessTable().snapshot()).get(pid);
  const linux = process.platform === 'linux';
  const before = linux ? await linuxProcessStart(pid) : undefined;
  if (linux && before === undefined) return undefined;
  const query = await run('ps', ['-ww', '-p', String(pid), '-o', 'lstart=,stat=,command='], {
    env: { ...process.env, LC_ALL: 'C' },
    timeout: 5000,
  }).then(
    ({ stdout }) => ({ output: stdout.trim() }),
    (error) => ({ missing: error?.code === 1 && !error.stdout?.trim(), code: error?.code }),
  );
  if (query.missing) return undefined;
  if (query.output === undefined)
    throw new Error(`Could not inspect fixture server PID ${pid} (${String(query.code ?? 'unknown')})`);
  const row = /^(\S+\s+\S+\s+\d+\s+\S+\s+\d+)\s+(\S+)\s+(.+)$/u.exec(query.output);
  if (!row) throw new Error(`Could not identify fixture server PID ${pid}`);
  const [, started, state, command] = row;
  if (!linux) return state.startsWith('Z') ? undefined : { pid, started, command };
  // Sample the kernel's birth identity on both sides of ps. Its displayed lstart is only
  // second-resolution, and one command sample must never represent two different processes.
  const after = await linuxProcessStart(pid);
  if (after === undefined) return undefined;
  if (before !== after) throw new Error(`Fixture server PID ${pid} changed identity during inspection`);
  return state.startsWith('Z') ? undefined : { pid, started: after, command };
}

async function bootstrapRegistration(home) {
  const file = join(home, 'instances', `${await fixtureProjectId(home)}.json`);
  const data = await readFile(file, 'utf8').catch((error) => {
    if (error?.code === 'ENOENT') return undefined;
    throw error;
  });
  if (data === undefined) return undefined;
  let registration;
  try {
    registration = JSON.parse(data);
  } catch {
    throw new Error('Invalid stable-dev fixture server registration');
  }
  const pid = registration?.pid;
  if (!Number.isInteger(pid) || pid <= 1 || pid > 0x7fffffff || pid === process.pid)
    throw new Error('Invalid stable-dev fixture server registration');
  return pid;
}

/** Capture the bootstrap role and native start identity while the fixture host is alive. */
export async function stableDevFixtureServer(home, inspect = inspectFixtureProcess) {
  const bootstrap = join(home, 'server-bootstrap.hs2');
  let canonical;
  try {
    canonical = await realpath(bootstrap);
  } catch (error) {
    if (error?.code === 'ENOENT') return undefined;
    throw error;
  }
  const pid = await bootstrapRegistration(home);
  if (pid === undefined)
    throw new Error('Could not attribute the started stable-dev fixture server; retaining its home');
  const server = await inspect(pid);
  if (!server) return undefined;
  if (!matchesStableDevFixture(server, [bootstrap, canonical])) {
    throw new Error(`Could not attribute stable-dev fixture server PID ${pid}; retaining its home`);
  }
  return server;
}

/** Match the bootstrap argument without exposing the process command in diagnostics. */
export function matchesStableDevFixture(server, stores, platform = process.platform) {
  const normalize = (value) => (platform === 'win32' ? value.toLowerCase() : value);
  const command = normalize(server.command.replaceAll('"', '')) + ' ';
  return (
    Boolean(server.started && server.started !== '0') &&
    /(?:^|[/\\])hotsheet-server(?:\.exe)?\s/u.test(command) &&
    stores.some((store) => command.includes(normalize(` -C ${store} `)))
  );
}

async function requestFixtureStop(home, cli, env) {
  try {
    await run(cli, ['serve', '-C', join(home, 'server-bootstrap.hs2'), '--stop'], {
      env: { ...env, HOTSHEET_HOME: home },
      timeout: 10_000,
    });
  } catch {
    throw new Error('The stable-dev fixture stop command failed; retaining its home');
  }
}

/**
 * HS2-7JSRW5: once an exiting macOS process has released its argument area, `ps -o command=`
 * prints only its parenthesized short name (`(node)`) until it is reaped. With the same start
 * identity that is the same process still exiting, not a new command.
 */
export function exitingShortName(command, original) {
  const short = /^\((.+)\)$/u.exec(command)?.[1];
  // The short name is the executable's (possibly truncated) basename.
  return short !== undefined && (original.startsWith(short) || original.includes(`/${short}`));
}

/** HS2-1HRQGR: wait for the exact bootstrap writer, not the stop command's exit. */
export async function removeStoppedStableDevHome({
  home,
  cli,
  server,
  env = process.env,
  inspect = inspectFixtureProcess,
  stop = () => requestFixtureStop(home, cli, env),
  registration = () => bootstrapRegistration(home),
  timeoutMs = 10_000,
  platform = process.platform,
}) {
  const processState = async () => {
    if (!server) return 'exited';
    const running = await inspect(server.pid);
    if (!running || running.started !== server.started) return 'exited';
    if (running.command === server.command) return 'captured-command';
    // Procps brackets the exact server basename when arguments are unavailable (HS2-QZZGGH).
    // Only the captured full command can authorize stop. A short name can keep the home alive.
    if (
      (platform === 'linux' && running.command === '[hotsheet-server]') ||
      (platform === 'darwin' && exitingShortName(running.command, server.command))
    )
      return 'short-name';
    throw new Error(`Fixture server PID ${server.pid} changed identity; retaining its home`);
  };
  const initial = await processState();
  if (initial !== 'exited') {
    const registered = await registration();
    if (registered !== undefined && registered !== server.pid)
      throw new Error('Stable-dev fixture server was replaced; retaining its home');
    if (initial === 'captured-command' && registered === server.pid && (await processState()) === 'captured-command')
      await stop();
    const deadline = performance.now() + timeoutMs;
    while ((await processState()) !== 'exited') {
      if (performance.now() >= deadline)
        throw new Error(`Stable-dev fixture server PID ${server.pid} did not exit; retaining its home`);
      await delay(50);
    }
  }
  const remaining = await registration();
  if (remaining !== undefined && (await inspect(remaining)))
    throw new Error(`Stable-dev fixture still has a live registration for PID ${remaining}; retaining its home`);
  await rm(home, { recursive: true, force: true });
}
