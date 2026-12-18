// HS2-YHNT45, HS2-CTMGXP: bind a local-gate stage's lifetime to the gate process.
//
// The gate runs each stage with a blocking `spawnSync`, so it cannot react while a stage runs, and
// `zsh -ic` moves the stage into process groups of its own. When only the gate died (SIGTERM or
// SIGKILL to its pid, a crash), the stage shell, its runner and their workers kept running unowned.
//
// The gate now runs this small owner instead of the stage shell. The owner inherits the gate's
// ordinary descriptors 0-2 and hands them to the stage unchanged, so interactive startup, the
// stage's own foreground group and terminal Ctrl-C behave as before. Descriptor 3 is a lifetime pipe
// whose other end only the gate holds: the kernel closes it however the gate ends, and the owner then
// stops the stage cohort. A handler inside the gate alone could never observe a SIGKILL.
//
// Ownership is ancestry only. The cohort is this owner's descendants plus members of process groups
// a descendant leads (a reparented orphan stays in its group). It never looks processes up by name
// or port, never signals the owner's own group (shared with the gate and its caller), and a
// recorded pid is signalled only while it still has its recorded process group.
import { spawn, spawnSync } from 'node:child_process';
import { closeSync, openSync, writeSync } from 'node:fs';
import { Socket } from 'node:net';
import { constants } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const STAGE_OWNER_PATH = fileURLToPath(import.meta.url);
/** The gate-held lifetime descriptor the owner watches; the stage itself never inherits it. */
export const STAGE_LIFETIME_FD = 3;
export const STAGE_STOP_GRACE_MS = 3000;
const SETTLE_MS = 2000;
const STEP_MS = 50;
const FREEZE_ROUNDS = 20;
const IGNORED_SIGNALS = ['SIGINT', 'SIGQUIT'];
const STOP_SIGNALS = ['SIGTERM', 'SIGHUP'];

/** `[--grace-ms N] -- <program> [args...]` */
export function parseStageOwnerArguments(argv) {
  const separator = argv.indexOf('--');
  if (separator < 0 || separator === argv.length - 1) throw new Error('Usage: stage-lifetime [options] -- <command>');
  const options = { graceMs: STAGE_STOP_GRACE_MS };
  const flags = argv.slice(0, separator);
  for (let index = 0; index < flags.length; index += 1) {
    const flag = flags[index];
    if (flag === '--grace-ms') {
      const value = Number(flags[(index += 1)]);
      if (!Number.isInteger(value) || value < 0) throw new Error('--grace-ms needs a non-negative integer');
      options.graceMs = value;
    } else throw new Error(`Unknown stage-lifetime option: ${flag}`);
  }
  const [program, ...args] = argv.slice(separator + 1);
  return { ...options, program, args };
}

/** Parse `ps -A -o pid= -o ppid= -o pgid=` output. */
export function parseProcessTable(text) {
  const rows = [];
  for (const line of text.split('\n')) {
    const fields = line.trim().split(/\s+/).map(Number);
    if (fields.length === 3 && fields.every((value) => Number.isSafeInteger(value) && value >= 0)) {
      const [pid, ppid, pgid] = fields;
      rows.push({ pid, ppid, pgid });
    }
  }
  return rows;
}

/**
 * The live cohort `ownerPid` owns in `table`, parents before children. `previous` carries what earlier
 * snapshots recorded (pid -> process group, owned groups) so a stage process whose parent already
 * exited stays owned while it keeps its recorded group. `exclude` drops helper pids such as `ps`.
 */
export function ownedCohort(table, ownerPid, previous = { known: new Map(), groups: new Set() }, exclude = []) {
  const byPid = new Map(table.map((row) => [row.pid, row]));
  const ownerGroup = byPid.get(ownerPid)?.pgid;
  const skipped = new Set([ownerPid, 0, 1, ...exclude]);
  const children = new Map();
  for (const row of table) {
    if (!children.has(row.ppid)) children.set(row.ppid, []);
    children.get(row.ppid).push(row);
  }
  const known = new Map(previous.known);
  const groups = new Set(previous.groups);
  const live = [];
  const seen = new Set();
  const add = (row) => {
    if (seen.has(row.pid) || skipped.has(row.pid)) return false;
    seen.add(row.pid);
    live.push(row.pid);
    known.set(row.pid, row.pgid);
    return true;
  };
  const queue = [ownerPid];
  const walk = () => {
    while (queue.length) {
      for (const row of children.get(queue.shift()) ?? []) if (add(row)) queue.push(row.pid);
    }
  };
  walk();
  // Recorded pids keep ownership only while their process group still matches the recording.
  for (const [pid, pgid] of previous.known) {
    const row = byPid.get(pid);
    if (row && row.pgid === pgid && add(row)) queue.push(row.pid);
  }
  walk();
  // A group led by a cohort member is owned, never the owner's own group.
  for (const pid of seen) {
    const pgid = byPid.get(pid).pgid;
    if (pgid === pid && pgid !== ownerGroup) groups.add(pgid);
  }
  let grew = true;
  while (grew) {
    grew = false;
    for (const row of table) {
      if (groups.has(row.pgid) && row.pgid !== ownerGroup && add(row)) {
        queue.push(row.pid);
        grew = true;
      }
    }
    walk();
  }
  return { live, known, groups };
}

function readProcessTable(run = spawnSync) {
  const result = run('ps', ['-A', '-o', 'pid=', '-o', 'ppid=', '-o', 'pgid='], { encoding: 'utf8' });
  if (result.status !== 0) return null;
  return { table: parseProcessTable(result.stdout), helper: result.pid };
}

function sendSignal(pid, signal, kill = process.kill.bind(process)) {
  try {
    kill(pid, signal);
  } catch {
    /* Already gone. */
  }
}

/**
 * Stop the owner's stage cohort: freeze it top-down until a snapshot finds nothing new, TERM and
 * resume it, give it `graceMs`, then KILL what is left (each recorded pid and each owned group).
 */
export async function stopCohort({
  ownerPid = process.pid,
  graceMs = STAGE_STOP_GRACE_MS,
  readTable = readProcessTable,
  kill = process.kill.bind(process),
  sleep = (ms) => new Promise((done) => setTimeout(done, ms)),
  now = Date.now,
}) {
  let state = { known: new Map(), groups: new Set() };
  const snapshot = () => {
    const read = readTable();
    if (!read) return [];
    state = ownedCohort(read.table, ownerPid, state, read.helper === undefined ? [] : [read.helper]);
    return state.live;
  };
  const frozen = new Set();
  for (let round = 0; round < FREEZE_ROUNDS; round += 1) {
    const fresh = snapshot().filter((pid) => !frozen.has(pid));
    if (!fresh.length) break;
    for (const pid of fresh) {
      sendSignal(pid, 'SIGSTOP', kill);
      frozen.add(pid);
    }
  }
  const terminated = new Set();
  const terminate = (pids) => {
    const fresh = pids.filter((pid) => !terminated.has(pid));
    for (const pid of fresh) sendSignal(pid, 'SIGTERM', kill);
    for (const pid of fresh) sendSignal(pid, 'SIGCONT', kill);
    for (const pid of fresh) terminated.add(pid);
  };
  terminate(state.live);
  const graceEnds = now() + graceMs;
  while (now() < graceEnds) {
    await sleep(STEP_MS);
    const live = snapshot();
    if (!live.length) return { killed: [] };
    terminate(live);
  }
  const killed = snapshot();
  for (const pid of killed) sendSignal(pid, 'SIGKILL', kill);
  for (const group of state.groups) sendSignal(-group, 'SIGKILL', kill);
  const settleEnds = now() + SETTLE_MS;
  while (now() < settleEnds && snapshot().length) await sleep(STEP_MS);
  return { killed };
}

/** Exit code a shell would report for a stage ended by `signal`. */
function signalStatus(signal) {
  return 128 + (constants.signals[signal] ?? 0);
}

/**
 * Run the stage under the owner, mirroring its result: the same exit code, or the same terminating
 * signal raised on the owner so the gate's `spawnSync` reports `signal` exactly as before.
 */
export async function runStageOwner({
  program,
  args,
  graceMs,
  processHost = process,
  lifeline = new Socket({ fd: STAGE_LIFETIME_FD, readable: true, writable: true }),
  spawnChild = spawn,
  stop = stopCohort,
  reportLaunchError = (line) => writeSync(STAGE_LIFETIME_FD, line),
}) {
  // The stage gets /dev/null as descriptor 3: a lingering stage daemon holding the lifeline would keep
  // the gate's spawnSync waiting after the stage itself finished.
  const placeholder = openSync('/dev/null', 'r');
  let child;
  try {
    child = spawnChild(program, args, { stdio: ['inherit', 'inherit', 'inherit', placeholder] });
  } finally {
    closeSync(placeholder);
  }
  const ignore = () => {};
  for (const signal of IGNORED_SIGNALS) processHost.on(signal, ignore);
  let stopping;
  const beginStop = (reason) => {
    stopping ??= stop({ ownerPid: processHost.pid, graceMs }).then(() => reason);
    return stopping;
  };
  return new Promise((resolveResult) => {
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      for (const signal of IGNORED_SIGNALS) processHost.off(signal, ignore);
      for (const [signal, handler] of handlers) processHost.off(signal, handler);
      lifeline.off('end', onEof);
      lifeline.off('close', onEof);
      lifeline.off('error', onEof);
      lifeline.destroy();
      resolveResult(result);
    };
    const handlers = STOP_SIGNALS.map((signal) => [
      signal,
      () => beginStop(signal).then(() => finish({ stoppedBy: signal, signal })),
    ]);
    for (const [signal, handler] of handlers) processHost.on(signal, handler);
    const onEof = () => beginStop('lifeline-eof').then(() => finish({ stoppedBy: 'lifeline-eof', code: 1 }));
    lifeline.on('end', onEof);
    lifeline.on('close', onEof);
    lifeline.on('error', onEof);
    lifeline.resume();
    child.once('error', (error) => {
      if (stopping) return;
      // Report the launch failure to the gate the way spawnSync would have (`result.error`).
      reportLaunchError(`${JSON.stringify({ launchError: { code: error.code ?? null, message: error.message } })}\n`);
      finish({ code: 127, launchError: error });
    });
    child.once('exit', (code, signal) => {
      // A stop in progress owns the outcome; the stage's own exit is part of it.
      if (stopping) return;
      finish(signal ? { signal } : { code: code ?? 1 });
    });
  });
}

/**
 * Gate side: run `program args` as a stage owned through the lifetime pipe. Returns a
 * spawnSync-shaped `{ status, signal, error? }`. Windows keeps the direct launch (HS2-CTMGXP follow-up).
 */
export function runOwnedStage(program, args, options = {}, { platform = process.platform, run = spawnSync } = {}) {
  if (platform === 'win32') return run(program, args, { ...options, stdio: 'inherit' });
  const result = run(process.execPath, [STAGE_OWNER_PATH, '--', program, ...args], {
    ...options,
    stdio: ['inherit', 'inherit', 'inherit', 'pipe'],
  });
  const message = launchErrorFrom(result.output?.[STAGE_LIFETIME_FD]);
  if (message) {
    const error = Object.assign(new Error(message.message ?? `spawn ${program} failed`), { code: message.code });
    return { ...result, status: null, signal: null, error };
  }
  return result;
}

function launchErrorFrom(output) {
  if (!output?.length) return null;
  try {
    return JSON.parse(String(output).trim().split('\n').at(-1)).launchError ?? null;
  } catch {
    return null;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === STAGE_OWNER_PATH) {
  const outcome = await runStageOwner(parseStageOwnerArguments(process.argv.slice(2)));
  if (outcome.signal) {
    // Mirror the stage's (or the owner's) terminating signal; fall back to the shell-style status.
    process.removeAllListeners(outcome.signal);
    process.kill(process.pid, outcome.signal);
    // Node ignores some signals (SIGPIPE); a live timer keeps the owner up long enough to fall back.
    setTimeout(() => process.exit(signalStatus(outcome.signal)), 1000);
  } else process.exit(outcome.code);
}
