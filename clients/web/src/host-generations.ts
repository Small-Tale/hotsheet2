/**
 * Native binary generations for production local hosts (HS2-ZCP4QG, HS2-AAG6JM).
 *
 * A generation is one immutable directory of the Rust binaries a host launches, keyed by their
 * source bytes, executable modes, platform and signing policy. Hosts of the same build share it, so
 * a restart launches files macOS has already assessed instead of a fresh ~600 MB copy (HS2-Y66HJQ
 * measured 1.2-1.7 s per fresh executable on an idle machine).
 *
 * A generation outlives the host that published it: the detached server keeps running from it, its
 * terminal broker re-executes the server's own path, a migration can outlive its launcher, and a
 * terminal-relay LaunchAgent can relaunch from a persisted path after every current process exits.
 * Eviction therefore needs proof that none of these can still execute it:
 *
 * - every host reference (`refs/*.json`, pid plus process birth) is stale;
 * - no live process's executable lies under the generation (the process table);
 * - no relay LaunchAgent names it;
 * - it is not among the newest generations and was not used within the grace window, which also
 *   covers a host that died between `spawn` and the child's exec.
 *
 * Anything unreadable or ambiguous counts as in use. One short lock serializes lookup with
 * referencing, publication and eviction; copying and signing happen outside it.
 */
import { createHash, randomUUID } from 'node:crypto';
import {
  chmodSync,
  closeSync,
  constants,
  copyFileSync,
  existsSync,
  linkSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  readSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { resolve, sep } from 'node:path';

import { spawnSync } from './child-process';
import { isRecord, parseJson } from './json-value';

/** Under `<machine home>/local-host-snapshots`. */
export const GENERATIONS_DIR = 'generations';
const GENERATION_PREFIX = 'g-';
const STAGING_PREFIX = '.staging-';
const EVICTING_PREFIX = '.evicting-';
const COMPLETE_FILE = '.complete';
const LAST_USED_FILE = '.last-used';
const ALIAS_FILE = '.alias';
const REFS_DIR = 'refs';
const LOCK_FILE = '.lock';

/** Generations kept regardless of use, newest last use first. */
export const KEEP_NEWEST_GENERATIONS = 2;
/** A generation used, or whose owner was found gone, within this window is kept. */
export const GENERATION_GRACE_MS = 10 * 60 * 1000;
/** An evicted generation's hook-CLI alias is removed after this long. */
export const ALIAS_RETENTION_MS = 14 * 24 * 60 * 60 * 1000;
/** Critical sections take milliseconds; a lock this old was left by a stopped process. */
const LOCK_STALE_MS = 30_000;
const LOCK_WAIT_MS = 60_000;
const LOCK_RETRY_MS = 25;

/** One live process: its pid, a birth stamp that differs for a reused pid, and its executable. */
export interface ProcessEntry {
  pid: number;
  birth: string;
  executable: string;
}

/** The live process table, or undefined when it cannot be read; callers then preserve everything. */
export type ProcessTable = () => readonly ProcessEntry[] | undefined;

/** Parse `ps -axo pid=,lstart=,comm=` output (macOS). `lstart` is a fixed five-field date. */
export function parseDarwinProcessTable(stdout: string): ProcessEntry[] {
  const entries: ProcessEntry[] = [];
  for (const line of stdout.split('\n')) {
    const match = /^\s*(\d+)\s+(\S+\s+\S+\s+\d+\s+\d{2}:\d{2}:\d{2}\s+\d{4})\s+(.+?)\s*$/u.exec(line);
    const [, pid, birth, executable] = match ?? [];
    if (pid === undefined || birth === undefined || executable === undefined) continue;
    entries.push({ pid: Number(pid), birth: birth.replace(/\s+/gu, ' '), executable });
  }
  return entries;
}

/** The start time field of `/proc/<pid>/stat` (clock ticks since boot), after the command name. */
export function linuxProcessBirth(stat: string): string | undefined {
  const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
  // Field 22 overall is the 20th after the state field.
  return fields[19];
}

function linuxProcessTable(): ProcessEntry[] | undefined {
  let names: string[];
  try {
    names = readdirSync('/proc');
  } catch {
    return undefined;
  }
  const entries: ProcessEntry[] = [];
  for (const name of names) {
    if (!/^\d+$/u.test(name)) continue;
    try {
      const birth = linuxProcessBirth(readFileSync(`/proc/${name}/stat`, 'utf8'));
      const executable = readlinkSync(`/proc/${name}/exe`).replace(/ \(deleted\)$/u, '');
      if (birth) entries.push({ pid: Number(name), birth, executable });
    } catch {
      // Another user's process (its executable is unreadable) or one that just exited.
    }
  }
  return entries;
}

/**
 * The platform's process table. Windows has none here: its process listing needs PowerShell, which
 * costs about a second per start (HS2-S5BQRD), so every generation counts as in use there and a
 * removal is only attempted for folders Windows itself would refuse while an image runs.
 */
export function systemProcessTable(platform: NodeJS.Platform = process.platform): ProcessTable {
  if (platform === 'darwin')
    return () => {
      const result = spawnSync('ps', ['-axo', 'pid=,lstart=,comm='], {
        encoding: 'utf8',
        env: { ...process.env, LC_ALL: 'C' },
        stdio: ['ignore', 'pipe', 'ignore'],
        maxBuffer: 64 * 1024 * 1024,
      });
      if (result.error || result.status !== 0) return undefined;
      const entries = parseDarwinProcessTable(String(result.stdout));
      return entries.length > 0 ? entries : undefined;
    };
  if (platform === 'linux') return linuxProcessTable;
  return () => undefined;
}

function processIsAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}

function sleepSync(ms: number): void {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/** The SHA-256 of a file, read in chunks so a 300 MB binary is never held in memory at once. */
export function fileDigest(path: string): string {
  const hash = createHash('sha256'),
    buffer = Buffer.allocUnsafe(4 * 1024 * 1024),
    fd = openSync(path, 'r');
  try {
    for (let read = readSync(fd, buffer); read > 0; read = readSync(fd, buffer)) hash.update(buffer.subarray(0, read));
  } finally {
    closeSync(fd);
  }
  return hash.digest('hex');
}

export interface GenerationSource {
  /** The file name inside the generation's `bin/`, including any executable suffix. */
  name: string;
  /** The absolute path of the selected build output. */
  source: string;
}

interface DigestedSource extends GenerationSource {
  digest: string;
  mode: number;
}

/** The generation key: the exact bytes, modes and names launched, the platform and the signing policy. */
export function generationKey(
  sources: readonly { name: string; digest: string; mode: number }[],
  platform: NodeJS.Platform,
  signingPolicy: string,
): string {
  const roles = [...sources]
    .sort((left, right) => left.name.localeCompare(right.name))
    .map(({ name, digest, mode }) => ({ name, digest, mode }));
  return createHash('sha256')
    .update(JSON.stringify({ version: 1, platform, signingPolicy, roles }))
    .digest('hex')
    .slice(0, 32);
}

interface LockHolder {
  pid: number;
  token: string;
  at: number;
}

function readLockHolder(path: string): LockHolder | undefined {
  try {
    const value = parseJson(readFileSync(path, 'utf8'));
    if (
      isRecord(value) &&
      typeof value.pid === 'number' &&
      typeof value.token === 'string' &&
      typeof value.at === 'number'
    )
      return { pid: value.pid, token: value.token, at: value.at };
  } catch {
    // Gone or unreadable.
  }
  return undefined;
}

export interface LockOptions {
  isAlive?: (pid: number) => boolean;
  now?: () => number;
  waitMs?: number;
}

/**
 * Run `action` holding the generations lock. The lock file is complete before it exists (written
 * aside, then hard-linked into place, which fails if it is held). A lock whose holder is gone or that
 * is older than any critical section is broken by renaming it aside; a lock that turns out to have
 * been replaced in between is put back.
 */
export function withGenerationLock<T>(
  generationsRoot: string,
  action: () => T,
  { isAlive = processIsAlive, now = Date.now, waitMs = LOCK_WAIT_MS }: LockOptions = {},
): T {
  mkdirSync(generationsRoot, { recursive: true });
  const token = randomUUID(),
    lock = resolve(generationsRoot, LOCK_FILE),
    candidate = resolve(generationsRoot, `.lock-${token}`),
    started = now();
  writeFileSync(candidate, JSON.stringify({ pid: process.pid, token, at: now() }));
  try {
    for (;;) {
      try {
        linkSync(candidate, lock);
        break;
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error;
      }
      const holder = readLockHolder(lock);
      let stale = false;
      if (holder) stale = !isAlive(holder.pid) || now() - holder.at > LOCK_STALE_MS;
      else {
        try {
          stale = now() - statSync(lock).mtimeMs > LOCK_STALE_MS;
        } catch {
          continue;
        }
      }
      if (stale) {
        const aside = resolve(generationsRoot, `.lock-stale-${token}`);
        try {
          renameSync(lock, aside);
          const moved = readLockHolder(aside);
          // Another process broke the stale lock and took a fresh one in between: give it back.
          if (holder && moved && moved.token !== holder.token) {
            try {
              linkSync(aside, lock);
            } catch {
              // A third process holds the lock now; the moved holder will find its lock replaced.
            }
          }
          rmSync(aside, { force: true });
        } catch {
          // Someone else broke it first.
        }
        continue;
      }
      if (now() - started > waitMs)
        throw new Error(
          `Timed out after ${String(Math.round(waitMs / 1000))} s waiting for the Hot Sheet binary generation lock held by process ${String(holder?.pid ?? 'unknown')} (${lock}).`,
        );
      sleepSync(LOCK_RETRY_MS);
    }
    try {
      return action();
    } finally {
      if (readLockHolder(lock)?.token === token) rmSync(lock, { force: true });
    }
  } finally {
    rmSync(candidate, { force: true });
  }
}

function isComplete(generation: string, sources: readonly GenerationSource[]): boolean {
  return (
    existsSync(resolve(generation, COMPLETE_FILE)) &&
    sources.every(({ name }) => existsSync(resolve(generation, 'bin', name)))
  );
}

function touch(path: string, at: number): void {
  const time = new Date(at);
  try {
    utimesSync(path, time, time);
  } catch {
    writeFileSync(path, '');
    utimesSync(path, time, time);
  }
}

function writeReference(generation: string, owner: { pid: number; birth?: string }, at: number): string {
  const refs = resolve(generation, REFS_DIR);
  mkdirSync(refs, { recursive: true });
  const path = resolve(refs, `${String(owner.pid)}-${randomUUID()}.json`);
  writeFileSync(path, JSON.stringify({ pid: owner.pid, birth: owner.birth ?? null, acquired_at: at }));
  touch(resolve(generation, LAST_USED_FILE), at);
  return path;
}

export interface GenerationLease {
  /** The generation directory. */
  root: string;
  /** The launch path of `name` inside the generation. */
  path: (name: string) => string;
  /** Each source's SHA-256, by name. */
  digests: Readonly<Record<string, string>>;
  /** Whether this acquisition published the generation (false: an existing one was reused). */
  published: boolean;
  /** Drop this host's reference; idempotent. The generation stays until a prune proves it unused. */
  release: () => void;
}

export interface AcquireOptions extends LockOptions {
  /** Sign a staged copy (macOS development identity); runs before publication. */
  sign?: (source: string, staged: string, name: string) => void;
  /** The captured signing policy; part of the key, so a changed identity publishes anew. */
  signingPolicy?: string;
  /** The durable hook CLI that setup recovers from beside the generation's binaries. */
  stableHookCli?: string;
  owner?: { pid: number; birth?: string };
  platform?: NodeJS.Platform;
}

/**
 * Reference the generation for `sources`, publishing it first when this build has none yet. The
 * reference exists before any path is handed out, so a concurrent prune never evicts it.
 */
export function acquireGeneration(
  snapshotsRoot: string,
  sources: readonly GenerationSource[],
  {
    sign = () => undefined,
    signingPolicy = 'none',
    stableHookCli,
    owner = { pid: process.pid },
    platform = process.platform,
    ...lock
  }: AcquireOptions = {},
): GenerationLease {
  const now = lock.now ?? Date.now;
  const generationsRoot = resolve(snapshotsRoot, GENERATIONS_DIR);
  const digested: DigestedSource[] = sources.map((entry) => ({
    ...entry,
    digest: fileDigest(entry.source),
    mode: statSync(entry.source).mode & 0o777,
  }));
  const key = generationKey(digested, platform, signingPolicy),
    generation = resolve(generationsRoot, `${GENERATION_PREFIX}${key}`);
  const lease = (reference: string, published: boolean): GenerationLease => {
    let released = false;
    return {
      root: generation,
      path: (name) => resolve(generation, 'bin', name),
      digests: Object.fromEntries(digested.map(({ name, digest }) => [name, digest])),
      published,
      release: () => {
        if (released) return;
        released = true;
        rmSync(reference, { force: true });
        try {
          touch(resolve(generation, LAST_USED_FILE), now());
        } catch {
          // The generation is still referenced by its recorded use time.
        }
      },
    };
  };
  const reused = withGenerationLock(
    generationsRoot,
    () => (isComplete(generation, sources) ? writeReference(generation, owner, now()) : undefined),
    lock,
  );
  if (reused) return lease(reused, false);

  const staging = resolve(generationsRoot, `${STAGING_PREFIX}${String(process.pid)}-${randomUUID()}`);
  let reference: string | undefined,
    published = false;
  try {
    mkdirSync(resolve(staging, 'bin'), { recursive: true });
    for (const { name, source, digest, mode } of digested) {
      const staged = resolve(staging, 'bin', name);
      // A clone on APFS (and other copy-on-write file systems) writes no data; elsewhere this copies.
      copyFileSync(source, staged, constants.COPYFILE_FICLONE);
      chmodSync(staged, mode);
      if (fileDigest(staged) !== digest)
        throw new Error(`${source} changed while Hot Sheet was snapshotting it; start the host again.`);
      sign(source, staged, name);
    }
    if (stableHookCli) writeFileSync(resolve(staging, 'bin/.stable-hook-cli'), stableHookCli);
    writeFileSync(
      resolve(staging, COMPLETE_FILE),
      JSON.stringify({
        key,
        platform,
        signingPolicy,
        roles: digested.map(({ name, digest, mode }) => ({ name, digest, mode })),
      }),
    );
    // Its time stamp ranks generations by publication.
    touch(resolve(staging, COMPLETE_FILE), now());
    reference = withGenerationLock(
      generationsRoot,
      () => {
        if (!isComplete(generation, sources)) {
          // An evicted generation's alias (or a damaged one) gives way; nothing executes from either
          // through this name once the lock is held, and its trash is pruned like any other.
          if (existsSync(generation))
            renameSync(generation, resolve(generationsRoot, `${EVICTING_PREFIX}${randomUUID()}`));
          renameSync(staging, generation);
          published = true;
        }
        return writeReference(generation, owner, now());
      },
      lock,
    );
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
  return lease(reference, published);
}

function underDirectory(path: string, directories: readonly string[]): boolean {
  return directories.some((directory) => path === directory || path.startsWith(directory + sep));
}

/** A directory's spellings: as given and fully resolved (macOS `/tmp` is `/private/tmp`). */
function spellings(directory: string): string[] {
  try {
    const real = realpathSync(directory);
    return real === directory ? [directory] : [directory, real];
  } catch {
    return [directory];
  }
}

/**
 * Whether any live process executes from `directory`; an unknown table counts as yes. macOS `ps`
 * prints only the short command name when it cannot read a process's arguments (seen right after
 * exec under load), so a non-absolute entry naming one of the generation's binaries also counts as
 * yes (HS2-ZCP4QG): a missed live executable must never make its generation removable.
 */
export function executesFrom(directory: string, table: readonly ProcessEntry[] | undefined): boolean {
  if (!table) return true;
  const names = spellings(directory);
  let binaries: string[] | undefined;
  return table.some(({ executable }) => {
    if (underDirectory(executable, names)) return true;
    if (executable.startsWith('/')) return false;
    binaries ??= generationBinaryNames(directory);
    return binaries.some((name) => name === executable || name.startsWith(executable));
  });
}

/** The executable names in a generation's `bin/` (short `ps` names may be truncated prefixes). */
function generationBinaryNames(directory: string): string[] {
  try {
    return readdirSync(resolve(directory, 'bin'));
  } catch {
    return [];
  }
}

/** The relay LaunchAgents directory, as `hotsheet-terminals` resolves it. */
export function launchAgentsDirectory(environment: Readonly<Record<string, string | undefined>> = process.env) {
  const explicit = environment.HOTSHEET_LAUNCH_AGENTS_DIR?.trim();
  if (explicit) return explicit;
  const home = environment.HOME?.trim();
  return home ? resolve(home, 'Library/LaunchAgents') : undefined;
}

const RELAY_AGENT_PREFIX = 'com.smalltale.hotsheet2.terminal-relay';

/**
 * Persisted relay programs: the text of every Hot Sheet terminal-relay LaunchAgent, or undefined
 * when one cannot be read (then every generation counts as named). No directory means no agents.
 */
export function relayAgentTexts(agentsDirectory: string | undefined): string[] | undefined {
  if (!agentsDirectory) return [];
  let names: string[];
  try {
    names = readdirSync(agentsDirectory);
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'ENOENT' ? [] : undefined;
  }
  const texts: string[] = [];
  for (const name of names) {
    if (!name.startsWith(RELAY_AGENT_PREFIX) || !name.endsWith('.plist')) continue;
    try {
      texts.push(readFileSync(resolve(agentsDirectory, name), 'utf8'));
    } catch {
      return undefined;
    }
  }
  return texts;
}

function xmlEscape(value: string): string {
  return value.replace(/&/gu, '&amp;').replace(/</gu, '&lt;').replace(/>/gu, '&gt;');
}

function namedByAgent(directory: string, agents: readonly string[] | undefined): boolean {
  if (!agents) return true;
  const names = spellings(directory).flatMap((name) => [name + sep, xmlEscape(name + sep)]);
  return agents.some((text) => names.some((name) => text.includes(name)));
}

type ReferenceState = 'live' | 'stale';

function referenceState(
  path: string,
  table: readonly ProcessEntry[] | undefined,
  isAlive: (pid: number) => boolean,
): ReferenceState {
  let value: unknown;
  try {
    value = parseJson(readFileSync(path, 'utf8'));
  } catch {
    return 'live';
  }
  if (!isRecord(value) || typeof value.pid !== 'number' || !Number.isInteger(value.pid)) return 'live';
  const birth = typeof value.birth === 'string' ? value.birth : undefined;
  if (!table) return isAlive(value.pid) ? 'live' : 'stale';
  const entry = table.find(({ pid }) => pid === value.pid);
  if (!entry) return 'stale';
  return birth === undefined || entry.birth === birth ? 'live' : 'stale';
}

function lastUsed(generation: string): number | undefined {
  for (const file of [LAST_USED_FILE, COMPLETE_FILE]) {
    try {
      return statSync(resolve(generation, file)).mtimeMs;
    } catch {
      // Try the next record.
    }
  }
  return undefined;
}

/**
 * Live or ambiguous references keep the generation. Stale ones are dropped and also keep it for
 * this pass, since dropping them restarts its grace window.
 */
function referenced(
  generation: string,
  table: readonly ProcessEntry[] | undefined,
  isAlive: (pid: number) => boolean,
  now: number,
): boolean {
  const refs = resolve(generation, REFS_DIR);
  let names: string[];
  try {
    names = readdirSync(refs);
  } catch (error) {
    return (error as NodeJS.ErrnoException).code !== 'ENOENT';
  }
  let live = false,
    dropped = false;
  for (const name of names) {
    const path = resolve(refs, name);
    if (referenceState(path, table, isAlive) === 'live') live = true;
    else {
      rmSync(path, { force: true });
      dropped = true;
    }
  }
  // An owner that died may have been between spawn and its child's exec: start the grace window now.
  if (dropped) touch(resolve(generation, LAST_USED_FILE), now);
  return live || dropped;
}

function published(generation: string): number | undefined {
  try {
    return statSync(resolve(generation, COMPLETE_FILE)).mtimeMs;
  } catch {
    return undefined;
  }
}

export interface PruneOptions extends LockOptions {
  processTable?: ProcessTable;
  /** Relay LaunchAgent texts; undefined means unreadable. */
  agents?: () => readonly string[] | undefined;
  keepNewest?: number;
  graceMs?: number;
  aliasRetentionMs?: number;
  /** The durable hook CLI an evicted generation's CLI name becomes an alias to. */
  stableHookCli?: string;
  cliName?: string;
}

/**
 * Evict generations proven unused and clear leftover staging, eviction and alias folders. Returns
 * the evicted generation roots.
 */
export function pruneGenerations(
  snapshotsRoot: string,
  {
    processTable = systemProcessTable(),
    agents = () => relayAgentTexts(launchAgentsDirectory()),
    keepNewest = KEEP_NEWEST_GENERATIONS,
    graceMs = GENERATION_GRACE_MS,
    aliasRetentionMs = ALIAS_RETENTION_MS,
    stableHookCli,
    cliName = 'hotsheet-cli',
    ...lock
  }: PruneOptions = {},
): string[] {
  const isAlive = lock.isAlive ?? processIsAlive,
    clock = lock.now ?? Date.now;
  const generationsRoot = resolve(snapshotsRoot, GENERATIONS_DIR);
  if (!existsSync(generationsRoot)) return [];
  const trash: string[] = [];
  const evicted = withGenerationLock(
    generationsRoot,
    () => {
      const table = processTable(),
        agentTexts = agents(),
        now = clock();
      const generations: { root: string; created: number }[] = [];
      for (const name of readdirSync(generationsRoot)) {
        const root = resolve(generationsRoot, name);
        if (name.startsWith(STAGING_PREFIX)) {
          const pid = Number(/^\.staging-(\d+)-/u.exec(name)?.[1]);
          if (!(Number.isInteger(pid) && isAlive(pid)) && !executesFrom(root, table)) trash.push(root);
          continue;
        }
        if (name.startsWith(EVICTING_PREFIX)) {
          if (!executesFrom(root, table)) trash.push(root);
          continue;
        }
        if (!name.startsWith(GENERATION_PREFIX)) continue;
        if (existsSync(resolve(root, ALIAS_FILE))) {
          let age: number;
          try {
            age = now - statSync(resolve(root, ALIAS_FILE)).mtimeMs;
          } catch {
            continue;
          }
          if (age > aliasRetentionMs && !executesFrom(root, table)) {
            const aside = resolve(generationsRoot, `${EVICTING_PREFIX}${randomUUID()}`);
            renameSync(root, aside);
            trash.push(aside);
          }
          continue;
        }
        if (!existsSync(resolve(root, COMPLETE_FILE))) continue;
        generations.push({ root, created: published(root) ?? Infinity });
      }
      // Newest publication first; an unreadable record counts as newest.
      generations.sort((left, right) => right.created - left.created);
      const removed: string[] = [];
      for (const [index, { root }] of generations.entries()) {
        if (index < keepNewest || referenced(root, table, isAlive, now)) continue;
        const used = lastUsed(root);
        if (used === undefined || now - used < graceMs) continue;
        if (executesFrom(root, table) || namedByAgent(root, agentTexts)) continue;
        const aside = resolve(generationsRoot, `${EVICTING_PREFIX}${randomUUID()}`);
        try {
          renameSync(root, aside);
        } catch {
          // Windows refuses while an image inside still runs: keep it.
          continue;
        }
        trash.push(aside);
        removed.push(root);
        // Keep an old hook command that named this generation's CLI working (HS2-T1M4VA).
        if (stableHookCli && existsSync(stableHookCli))
          leaveHookAlias(generationsRoot, root, stableHookCli, cliName, now);
      }
      return removed;
    },
    lock,
  );
  for (const path of trash) {
    try {
      rmSync(path, { recursive: true, force: true });
    } catch {
      // Windows keeps a running image; the next prune retries.
    }
  }
  return evicted;
}

function leaveHookAlias(generationsRoot: string, root: string, stable: string, cliName: string, now: number): void {
  const staging = resolve(generationsRoot, `${STAGING_PREFIX}${String(process.pid)}-${randomUUID()}`);
  try {
    mkdirSync(resolve(staging, 'bin'), { recursive: true });
    symlinkSync(stable, resolve(staging, 'bin', cliName));
    writeFileSync(resolve(staging, 'bin/.stable-hook-cli'), stable);
    writeFileSync(resolve(staging, ALIAS_FILE), '');
    touch(resolve(staging, ALIAS_FILE), now);
    renameSync(staging, root);
  } catch {
    // No symbolic links here (Windows without the privilege): the old command name goes away.
    rmSync(staging, { recursive: true, force: true });
  }
}

/** The pid's birth stamp in `table`, if listed. */
export function processBirth(pid: number, table: readonly ProcessEntry[] | undefined): string | undefined {
  return table?.find((entry) => entry.pid === pid)?.birth;
}

/** The reference files a generation holds (diagnostics and tests). */
export function generationReferences(generation: string): string[] {
  try {
    return readdirSync(resolve(generation, REFS_DIR)).map((name) => resolve(generation, REFS_DIR, name));
  } catch {
    return [];
  }
}
