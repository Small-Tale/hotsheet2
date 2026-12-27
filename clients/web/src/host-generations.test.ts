import {
  chmodSync,
  constants,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, resolve, sep } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import { spawn } from './child-process';
import {
  acquireGeneration,
  executesFrom,
  fileDigest,
  GENERATION_GRACE_MS,
  generationKey,
  generationReferences,
  GENERATIONS_DIR,
  launchAgentsDirectory,
  linuxProcessBirth,
  parseDarwinProcessTable,
  type ProcessEntry,
  pruneGenerations,
  relayAgentTexts,
  systemProcessTable,
  withGenerationLock,
} from './host-generations';
import { defined } from './test-defined';

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

function fixture() {
  const root = mkdtempSync(resolve(tmpdir(), 'hs-generations-'));
  roots.push(root);
  const snapshots = resolve(root, 'home/local-host-snapshots'),
    build = resolve(root, 'target'),
    stable = resolve(root, 'home/bin/hotsheet-cli');
  mkdirSync(build, { recursive: true });
  mkdirSync(dirname(stable), { recursive: true });
  writeFileSync(stable, 'stable cli');
  const write = (name: string, contents: string) => {
    writeFileSync(resolve(build, name), contents);
    chmodSync(resolve(build, name), 0o755);
  };
  write('hotsheet-server', 'server one');
  write('hotsheet-cli', 'cli one');
  const sources = [
    { name: 'hotsheet-server', source: resolve(build, 'hotsheet-server') },
    { name: 'hotsheet-cli', source: resolve(build, 'hotsheet-cli') },
  ];
  return { root, snapshots, build, stable, write, sources };
}

/** A clock the test advances; every module call reads it. */
function clock(start = Date.parse('2026-12-07T00:00:00Z')) {
  let current = start;
  return { now: () => current, advance: (ms: number) => (current += ms) };
}

/**
 * Whether this host may create symbolic links (HS2-4WMG49). Eviction leaves a hook alias only
 * then: Windows grants the privilege to administrators and Developer Mode (CI runners), not to
 * every account, so the expected generation count follows the host, not the platform.
 */
function symlinksWork(): boolean {
  const root = mkdtempSync(resolve(tmpdir(), 'hs-generations-link-'));
  roots.push(root);
  writeFileSync(resolve(root, 'target'), '');
  try {
    symlinkSync(resolve(root, 'target'), resolve(root, 'link'));
    return true;
  } catch {
    return false;
  }
}

const generationsOf = (snapshots: string) =>
  readdirSync(resolve(snapshots, GENERATIONS_DIR))
    .filter((name) => name.startsWith('g-'))
    .sort();

describe('binary generation publication and reuse (HS2-AAG6JM)', () => {
  it('publishes one signed generation per build and reuses its files for every later host', () => {
    const { snapshots, sources, stable, write } = fixture();
    const signed: string[] = [];
    const sign = (_source: string, staged: string) => signed.push(staged);
    const first = acquireGeneration(snapshots, sources, { sign, stableHookCli: stable });
    expect(first.published).toBe(true);
    expect(signed).toHaveLength(2);
    for (const path of signed) expect(path).toContain(`${sep}.staging-`);
    const server = first.path('hotsheet-server');
    expect(readFileSync(server, 'utf8')).toBe('server one');
    if (process.platform !== 'win32') expect(statSync(server).mode & 0o777).toBe(0o755);
    expect(readFileSync(resolve(dirname(server), '.stable-hook-cli'), 'utf8')).toBe(stable);
    expect(first.digests['hotsheet-server']).toBe(fileDigest(defined(sources[0]).source));

    const second = acquireGeneration(snapshots, sources, { sign, stableHookCli: stable });
    expect(second.published).toBe(false);
    expect(second.root).toBe(first.root);
    expect(statSync(second.path('hotsheet-server')).ino).toBe(statSync(server).ino);
    expect(signed).toHaveLength(2);
    expect(generationReferences(first.root)).toHaveLength(2);

    // A rebuild is a new generation; the old one keeps running for its hosts.
    write('hotsheet-server', 'server two');
    const rebuilt = acquireGeneration(snapshots, sources, { sign, stableHookCli: stable });
    expect(rebuilt.published).toBe(true);
    expect(rebuilt.root).not.toBe(first.root);
    expect(readFileSync(server, 'utf8')).toBe('server one');
    expect(readFileSync(rebuilt.path('hotsheet-server'), 'utf8')).toBe('server two');
    // Nothing is left staged.
    expect(readdirSync(resolve(snapshots, GENERATIONS_DIR)).filter((name) => name.startsWith('.'))).toEqual([]);
    for (const lease of [first, second, rebuilt]) lease.release();
    expect(generationReferences(first.root)).toEqual([]);
  });

  it('keys by bytes, mode, names, platform and signing policy', () => {
    const base = [{ name: 'hotsheet-server', digest: 'a', mode: 0o755 }];
    const key = generationKey(base, 'darwin', 'none');
    expect(generationKey([...base], 'darwin', 'none')).toBe(key);
    expect(generationKey([{ ...defined(base[0]), digest: 'b' }], 'darwin', 'none')).not.toBe(key);
    expect(generationKey([{ ...defined(base[0]), mode: 0o700 }], 'darwin', 'none')).not.toBe(key);
    expect(generationKey([{ ...defined(base[0]), name: 'hotsheet-cli' }], 'darwin', 'none')).not.toBe(key);
    expect(generationKey(base, 'linux', 'none')).not.toBe(key);
    expect(generationKey(base, 'darwin', 'identity:abc')).not.toBe(key);
  });

  it('a concurrent start of the same build reuses the generation the other start published first', () => {
    const { snapshots, sources } = fixture();
    let inner: ReturnType<typeof acquireGeneration> | undefined;
    // The first start stages and signs; meanwhile another start of the same build publishes.
    const outer = acquireGeneration(snapshots, sources, {
      sign: (_source, _staged, name) => {
        if (name === 'hotsheet-cli' && !inner) inner = acquireGeneration(snapshots, sources);
      },
    });
    expect(inner?.published).toBe(true);
    expect(outer.published).toBe(false);
    expect(outer.root).toBe(inner?.root);
    expect(generationsOf(snapshots)).toHaveLength(1);
    expect(generationReferences(outer.root)).toHaveLength(2);
    expect(readdirSync(resolve(snapshots, GENERATIONS_DIR)).filter((name) => name.startsWith('.staging'))).toEqual([]);
  });

  it('refuses a build that changes while it is copied', () => {
    const { snapshots, sources, build } = fixture();
    expect(() =>
      acquireGeneration(snapshots, sources, {
        sign: () => undefined,
        // Simulate cargo replacing the file between the digest and the copy.
        now: (() => {
          let calls = 0;
          return () => {
            if (calls++ === 0) writeFileSync(resolve(build, 'hotsheet-server'), 'rebuilt mid-copy');
            return Date.now();
          };
        })(),
      }),
    ).toThrow(/changed while Hot Sheet was snapshotting/u);
    expect(generationsOf(snapshots)).toEqual([]);
  });
});

describe('binary generation lifetime (HS2-ZCP4QG)', () => {
  const host = (pid: number, birth = 'born') => ({ pid, birth });
  const alive = (...pids: number[]) => pids.map((pid): ProcessEntry => ({ pid, birth: 'born', executable: '/bin/x' }));

  function threeBuilds() {
    const env = fixture(),
      time = clock();
    const leases = [1, 2, 3].map((build) => {
      env.write('hotsheet-server', `server ${String(build)}`);
      const lease = acquireGeneration(env.snapshots, env.sources, { owner: host(100 + build), now: time.now });
      time.advance(1_000);
      return lease;
    });
    return { ...env, time, leases, oldest: leases[0] };
  }

  const prune = (
    snapshots: string,
    time: ReturnType<typeof clock>,
    table: readonly ProcessEntry[] | undefined,
    agents: readonly string[] | 'unreadable' = [],
    stable?: string,
  ) =>
    pruneGenerations(snapshots, {
      processTable: () => table,
      agents: () => (agents === 'unreadable' ? undefined : agents),
      now: time.now,
      isAlive: (pid) => table?.some((entry) => entry.pid === pid) ?? true,
      stableHookCli: stable,
    });

  it('evicts a proven-unused generation only after its owner is gone and the grace window passes', () => {
    const { snapshots, time, oldest, stable } = threeBuilds();
    // Owners 101-103 are all running: nothing goes.
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, alive(101, 102, 103))).toEqual([]);
    // Host 101 died (perhaps between spawn and its child's exec): its reference is dropped and the
    // grace window restarts from now, so a child that is about to exec still finds its file.
    expect(prune(snapshots, time, alive(102, 103))).toEqual([]);
    expect(generationReferences(defined(oldest).root)).toEqual([]);
    time.advance(GENERATION_GRACE_MS - 1);
    expect(prune(snapshots, time, alive(102, 103))).toEqual([]);
    time.advance(2);
    expect(prune(snapshots, time, alive(102, 103), [], stable)).toEqual([defined(oldest).root]);
    // The evicted generation's CLI name now leads to the stable hook CLI where links can be made.
    const aliased = symlinksWork();
    if (aliased) expect(readFileSync(defined(oldest).path('hotsheet-cli'), 'utf8')).toBe('stable cli');
    expect(existsSync(defined(oldest).path('hotsheet-server'))).toBe(false);
    expect(generationsOf(snapshots)).toHaveLength(aliased ? 3 : 2);
    expect(readdirSync(resolve(snapshots, GENERATIONS_DIR)).filter((name) => name.startsWith('.'))).toEqual([]);
  });

  it('keeps the newest generations even when no one references them', () => {
    const { snapshots, time, leases } = threeBuilds();
    for (const lease of leases) lease.release();
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, [])).toEqual([defined(leases[0]).root]);
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, [])).toEqual([]);
    expect(existsSync(defined(leases[1]).path('hotsheet-server'))).toBe(true);
    expect(existsSync(defined(leases[2]).path('hotsheet-server'))).toBe(true);
  });

  it('keeps a generation a detached server or broker still runs after its host and a rebuild', () => {
    const { snapshots, time, oldest } = threeBuilds();
    defined(oldest).release();
    time.advance(GENERATION_GRACE_MS * 2);
    // The host exited and two newer builds started, but its detached server and the broker that
    // re-executed the server's own path still run.
    const server = { pid: 900, birth: 'b', executable: defined(oldest).path('hotsheet-server') };
    expect(prune(snapshots, time, [...alive(102, 103), server])).toEqual([]);
    expect(existsSync(defined(oldest).path('hotsheet-server'))).toBe(true);
    // A detached migration from the generation counts the same way.
    const migration = { pid: 901, birth: 'b', executable: resolve(defined(oldest).root, 'bin/hotsheet-migrate') };
    expect(prune(snapshots, time, [...alive(102, 103), migration])).toEqual([]);
    // An unreadable process table keeps everything.
    expect(prune(snapshots, time, undefined)).toEqual([]);
    expect(prune(snapshots, time, alive(102, 103))).toEqual([defined(oldest).root]);
  });

  it('keeps a generation a persisted relay LaunchAgent can relaunch after every process exits', () => {
    const { snapshots, time, oldest } = threeBuilds();
    defined(oldest).release();
    time.advance(GENERATION_GRACE_MS * 2);
    const plist = `<array><string>${defined(oldest).path('hotsheet-server')}</string><string>--terminal-launch-relay</string></array>`;
    expect(prune(snapshots, time, alive(102, 103), [plist])).toEqual([]);
    // An agent that cannot be read counts as naming every generation.
    expect(prune(snapshots, time, alive(102, 103), 'unreadable')).toEqual([]);
    expect(existsSync(defined(oldest).path('hotsheet-server'))).toBe(true);
    // The agent now names a newer build: the old generation is free.
    const updated = plist.replace(defined(oldest).root, 'elsewhere');
    expect(prune(snapshots, time, alive(102, 103), [updated])).toEqual([defined(oldest).root]);
  });

  it('treats the same pid with another birth as a gone owner, and an unreadable reference as live', () => {
    const { snapshots, time, oldest } = threeBuilds();
    time.advance(GENERATION_GRACE_MS * 2);
    const reused = [{ pid: 101, birth: 'reborn', executable: '/bin/other' }, ...alive(102, 103)];
    expect(prune(snapshots, time, reused)).toEqual([]);
    expect(generationReferences(defined(oldest).root)).toEqual([]);
    // A reference that cannot be parsed is preserved.
    writeFileSync(resolve(defined(oldest).root, 'refs/corrupt.json'), '{');
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, reused)).toEqual([]);
    rmSync(resolve(defined(oldest).root, 'refs/corrupt.json'));
    expect(prune(snapshots, time, reused)).toEqual([defined(oldest).root]);
  });

  it('a start racing an eviction either keeps the generation referenced or republishes it', () => {
    const { snapshots, time, oldest, sources, write } = threeBuilds();
    defined(oldest).release();
    time.advance(GENERATION_GRACE_MS * 2);
    // A start that references the generation first wins: the prune finds its live reference.
    write('hotsheet-server', 'server 1');
    const again = acquireGeneration(snapshots, sources, { owner: host(104), now: time.now });
    expect(again.root).toBe(defined(oldest).root);
    expect(again.published).toBe(false);
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, alive(102, 103, 104))).toEqual([]);
    // Once evicted, the next start of that build publishes a complete generation again under the
    // same name, replacing the hook alias.
    again.release();
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, alive(102, 103), [], resolve(dirname(snapshots), 'bin/hotsheet-cli'))).toEqual([
      defined(oldest).root,
    ]);
    const republished = acquireGeneration(snapshots, sources, { owner: host(105), now: time.now });
    expect(republished.published).toBe(true);
    expect(readFileSync(republished.path('hotsheet-server'), 'utf8')).toBe('server 1');
    expect(readFileSync(republished.path('hotsheet-cli'), 'utf8')).toBe('cli one');
  });

  it('serializes lookup and eviction behind one lock and breaks a lock whose holder is gone', () => {
    const { snapshots, sources } = fixture();
    const generations = resolve(snapshots, GENERATIONS_DIR);
    // An eviction holds the lock: a start waits for it rather than referencing a folder being moved.
    expect(() =>
      withGenerationLock(generations, () => acquireGeneration(snapshots, sources, { waitMs: 50 }), { waitMs: 50 }),
    ).toThrow(/waiting for the Hot Sheet binary generation lock held by process/u);
    // A crashed holder's lock is broken.
    writeFileSync(resolve(generations, '.lock'), JSON.stringify({ pid: 999_999, token: 'dead', at: Date.now() }));
    const lease = acquireGeneration(snapshots, sources, { isAlive: (pid) => pid !== 999_999, waitMs: 1_000 });
    expect(lease.published).toBe(true);
    expect(existsSync(resolve(generations, '.lock'))).toBe(false);
    // So is one older than any critical section, even if its pid was reused by a live process.
    writeFileSync(resolve(generations, '.lock'), JSON.stringify({ pid: process.pid, token: 'old', at: 0 }));
    expect(acquireGeneration(snapshots, sources, { waitMs: 1_000 }).root).toBe(lease.root);
  });

  it('removes leftover staging and eviction folders only when nothing runs from them', () => {
    const { snapshots, time } = threeBuilds();
    const generations = resolve(snapshots, GENERATIONS_DIR),
      staging = resolve(generations, '.staging-999999-x'),
      evicting = resolve(generations, '.evicting-y');
    for (const folder of [staging, evicting]) mkdirSync(resolve(folder, 'bin'), { recursive: true });
    const running = { pid: 7, birth: 'b', executable: resolve(evicting, 'bin/hotsheet-server') };
    prune(snapshots, time, [...alive(101, 102, 103), running]);
    expect(existsSync(staging)).toBe(false);
    expect(existsSync(evicting)).toBe(true);
    prune(snapshots, time, alive(101, 102, 103));
    expect(existsSync(evicting)).toBe(false);
  });

  it('drops an evicted generation alias after its retention', () => {
    const { snapshots, time, oldest, stable } = threeBuilds();
    defined(oldest).release();
    time.advance(GENERATION_GRACE_MS * 2);
    expect(prune(snapshots, time, alive(102, 103), [], stable)).toEqual([defined(oldest).root]);
    if (!symlinksWork()) return;
    expect(existsSync(resolve(defined(oldest).root, '.alias'))).toBe(true);
    time.advance(13 * 24 * 60 * 60 * 1000);
    prune(snapshots, time, alive(102, 103));
    expect(existsSync(defined(oldest).root)).toBe(true);
    time.advance(2 * 24 * 60 * 60 * 1000);
    prune(snapshots, time, alive(102, 103));
    expect(existsSync(defined(oldest).root)).toBe(false);
  });
});

describe('process and relay evidence (HS2-ZCP4QG)', () => {
  it('parses the macOS process table with full executable paths', () => {
    const table = parseDarwinProcessTable(
      [
        '    1 Mon Dec  7 04:30:08 2026     /sbin/launchd',
        '62219 Sat Dec  5 21:21:19 2026     /Users/synthetic/a b/.hotsheet2/local-host-snapshots/generations/g-1/bin/hotsheet-server',
        'garbage',
      ].join('\n'),
    );
    expect(table).toEqual([
      { pid: 1, birth: 'Mon Dec 7 04:30:08 2026', executable: '/sbin/launchd' },
      {
        pid: 62219,
        birth: 'Sat Dec 5 21:21:19 2026',
        executable: '/Users/synthetic/a b/.hotsheet2/local-host-snapshots/generations/g-1/bin/hotsheet-server',
      },
    ]);
  });

  it('reads the Linux start time past a command name with spaces and parentheses', () => {
    const fields = Array.from({ length: 50 }, (_, index) => String(index + 4));
    expect(linuxProcessBirth(`42 (a (b) c) S ${fields.join(' ')}`)).toBe('22');
  });

  it('matches executables under a folder by path and by its resolved spelling, not by prefix', () => {
    const root = mkdtempSync(resolve(tmpdir(), 'hs-generation-exec-'));
    roots.push(root);
    const folder = resolve(root, 'g-1');
    mkdirSync(folder);
    expect(executesFrom(folder, [{ pid: 1, birth: '', executable: `${folder}${sep}bin${sep}x` }])).toBe(true);
    expect(executesFrom(folder, [{ pid: 1, birth: '', executable: `${folder}0${sep}bin${sep}x` }])).toBe(false);
    expect(executesFrom(folder, undefined)).toBe(true);
    // HS2-ZCP4QG: macOS `ps` falls back to the short (possibly truncated) command name when it
    // cannot read a process's arguments; one naming a binary here still counts as executing.
    mkdirSync(resolve(folder, 'bin'), { recursive: true });
    writeFileSync(resolve(folder, 'bin', 'hotsheet-server'), '');
    expect(executesFrom(folder, [{ pid: 2, birth: '', executable: 'hotsheet-server' }])).toBe(true);
    expect(executesFrom(folder, [{ pid: 2, birth: '', executable: 'hotsheet-serv' }])).toBe(true);
    expect(executesFrom(folder, [{ pid: 2, birth: '', executable: 'zsh' }])).toBe(false);
    expect(executesFrom(folder, [{ pid: 2, birth: '', executable: '/usr/bin/hotsheet-server' }])).toBe(false);
  });

  it('reads relay agents from the override directory and treats an unreadable one as naming everything', () => {
    const root = mkdtempSync(resolve(tmpdir(), 'hs-relay-agents-'));
    roots.push(root);
    expect(launchAgentsDirectory({ HOTSHEET_LAUNCH_AGENTS_DIR: root, HOME: '/h' })).toBe(root);
    expect(launchAgentsDirectory({ HOME: '/h' })).toBe(resolve('/h', 'Library/LaunchAgents'));
    expect(launchAgentsDirectory({})).toBeUndefined();
    writeFileSync(
      resolve(root, 'com.smalltale.hotsheet2.terminal-relay.plist'),
      '<string>/g/bin/hotsheet-server</string>',
    );
    writeFileSync(resolve(root, 'com.smalltale.hotsheet2.local-cleanup.plist'), 'other');
    expect(relayAgentTexts(root)).toEqual(['<string>/g/bin/hotsheet-server</string>']);
    expect(relayAgentTexts(resolve(root, 'missing'))).toEqual([]);
    expect(relayAgentTexts(resolve(root, 'com.smalltale.hotsheet2.local-cleanup.plist'))).toBeUndefined();
  });

  it.skipIf(process.platform !== 'darwin' && process.platform !== 'linux')(
    'keeps a generation while a real detached process executes from it',
    async () => {
      const { snapshots, root } = fixture();
      // HS2-ZCP4QG: the running Node binary stands in for the server. A copied `/bin/sleep` was
      // a multi-call coreutils on Linux CI (it exits when renamed) and, on macOS, a platform
      // binary the kernel kills outside the system volume. A relocated Homebrew Node cannot find
      // its `@rpath/libnode` dylib and aborts in dyld; the library path below keeps it loadable.
      // Either way the doomed child was still in the process table when an unloaded prune ran,
      // so the test passed alone and failed only when a loaded run let it die first.
      const node = realpathSync(process.execPath);
      const sleeper = resolve(root, 'target/sleeper');
      copyFileSync(node, sleeper, constants.COPYFILE_FICLONE);
      chmodSync(sleeper, 0o755);
      const libraries = [resolve(dirname(node), '../lib'), dirname(node)].join(':');
      const time = clock(Date.now());
      const lease = acquireGeneration(snapshots, [{ name: 'hotsheet-server', source: sleeper }], { now: time.now });
      const child = spawn(
        lease.path('hotsheet-server'),
        ['-e', "process.stdout.write('ready\\n'); setTimeout(() => {}, 30_000)"],
        {
          detached: true,
          stdio: ['ignore', 'pipe', 'pipe'],
          env: { ...process.env, DYLD_LIBRARY_PATH: libraries, LD_LIBRARY_PATH: libraries },
        },
      );
      try {
        // HS2-ZCP4QG: prune only once the stand-in is demonstrably running from the generation,
        // never while it may still be dying from a failed load.
        let stderr = '';
        child.stderr.on('data', (chunk: Buffer) => {
          stderr += chunk.toString();
        });
        const ready = await new Promise<boolean>((resolveReady) => {
          child.stdout.on('data', (chunk: Buffer) => {
            if (chunk.toString().includes('ready')) resolveReady(true);
          });
          child.once('exit', () => {
            resolveReady(false);
          });
          child.once('error', () => {
            resolveReady(false);
          });
        });
        expect(ready, `stand-in exited before it ran: ${stderr}`).toBe(true);
        lease.release();
        time.advance(GENERATION_GRACE_MS * 2);
        const options = {
          processTable: systemProcessTable(),
          agents: () => [],
          now: time.now,
          keepNewest: 0,
        };
        // HS2-ZCP4QG: a loaded full suite once saw this prune evict the generation. Report the
        // child's state and its process-table row so a recurrence names its cause.
        const evicted = pruneGenerations(snapshots, options);
        if (evicted.length > 0) {
          const row = systemProcessTable()()?.filter(({ pid }) => pid === child.pid);
          throw new Error(
            `evicted a generation with a live child: exit=${String(child.exitCode)} signal=${String(child.signalCode)} ` +
              `row=${JSON.stringify(row)} generation=${lease.root}`,
          );
        }
        expect(existsSync(lease.path('hotsheet-server'))).toBe(true);
        child.kill('SIGKILL');
        await new Promise((resolveExit) => child.once('exit', resolveExit));
        expect(pruneGenerations(snapshots, options)).toEqual([lease.root]);
        expect(basename(dirname(lease.root))).toBe(GENERATIONS_DIR);
      } finally {
        if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
      }
    },
    // HS2-ZCP4QG: copying and digesting a ~100 MB Node binary twice (no reflink on Linux CI ext4)
    // outlasts the 5 s default under shard load; the readiness wait above still bounds the child.
    60_000,
  );
});
