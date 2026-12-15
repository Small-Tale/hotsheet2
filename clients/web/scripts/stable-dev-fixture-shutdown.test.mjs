import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, it } from 'vitest';

import { fixtureProjectId } from './local-host-fixture-owner.mjs';
import {
  exitingShortName,
  inspectFixtureProcess,
  matchesStableDevFixture,
  parseLinuxProcessStart,
  removeStoppedStableDevHome,
  stableDevFixtureServer,
} from './stable-dev-fixture-shutdown.mjs';
import { parseProcessRows } from './windows-process-table.mjs';

it('HS2-1HRQGR waits for the exact delayed fixture writer after stop acknowledgement', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
  const instances = join(home, 'instances');
  await mkdir(instances);
  const child = spawn(
    process.execPath,
    [
      '-e',
      `
    const { writeFileSync } = require('node:fs');
    process.on('message', (message) => {
      if (message === 'stop') process.send('acknowledged');
      if (message === 'finish') {
        writeFileSync(process.argv[1], 'synthetic');
        process.send('last write', () => process.disconnect());
      }
    });
    process.send('ready');
  `,
      join(instances, 'synthetic.lock.mutex'),
    ],
    { stdio: ['ignore', 'ignore', 'ignore', 'ipc'] },
  );
  const closed = once(child, 'close');
  const ready = once(child, 'message');
  let teardown;
  try {
    expect((await ready)[0]).toBe('ready');
    const server = await inspectFixtureProcess(child.pid);
    expect(server).toBeDefined();
    const ack = once(child, 'message');
    let checkedAfterStop;
    const afterStop = new Promise((resolve) => {
      checkedAfterStop = resolve;
    });
    let stopAcknowledged = false;
    let removed = false;
    teardown = removeStoppedStableDevHome({
      home,
      server,
      registration: async () => child.pid,
      stop: async () => {
        child.send('stop');
        expect((await ack)[0]).toBe('acknowledged');
        stopAcknowledged = true;
      },
      inspect: async (pid) => {
        const state = await inspectFixtureProcess(pid);
        if (stopAcknowledged) checkedAfterStop();
        return state;
      },
    }).then(() => {
      removed = true;
    });
    await Promise.race([afterStop, teardown]);
    expect(removed).toBe(false);
    expect(await readdir(instances)).toEqual([]);
    const lastWrite = once(child, 'message');
    child.send('finish');
    expect((await lastWrite)[0]).toBe('last write');
    await expect(closed).resolves.toEqual([0, null]);
    await teardown;
    await expect(readdir(home)).rejects.toMatchObject({ code: 'ENOENT' });
  } finally {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await closed.catch(() => undefined);
    await teardown?.catch(() => undefined);
    await rm(home, { recursive: true, force: true });
  }
}, 30_000);

it('HS2-1HRQGR retains the fixture home when the stop fails or the exact writer remains live', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
  const server = { pid: 12345, started: 'synthetic start', command: 'synthetic daemon' };
  const fixture = { home, server, registration: async () => server.pid, inspect: async () => server };
  try {
    await expect(
      removeStoppedStableDevHome({
        ...fixture,
        stop: async () => {
          throw new Error('stop failed');
        },
      }),
    ).rejects.toThrow('stop failed');
    await expect(readdir(home)).resolves.toEqual([]);
    await expect(removeStoppedStableDevHome({ ...fixture, stop: async () => undefined, timeoutMs: 0 })).rejects.toThrow(
      'did not exit',
    );
    await expect(readdir(home)).resolves.toEqual([]);
    await expect(removeStoppedStableDevHome({ ...fixture, registration: async () => server.pid + 1 })).rejects.toThrow(
      'was replaced',
    );
    await expect(readdir(home)).resolves.toEqual([]);
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

it('HS2-7JSRW5 keeps waiting while an exiting writer reports only its short ps name', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
  const server = { pid: 12345, started: 'synthetic start', command: '/synthetic/bin/node -e script /synthetic/arg' };
  // macOS `ps` prints `(node)` once an exiting process has released its arguments (probed: 626
  // such rows across 360 exits); the same start identity is the same process, still exiting.
  const states = [server, server, { ...server, command: '(node)' }, { ...server, command: '(node)' }, undefined];
  let stops = 0;
  try {
    await removeStoppedStableDevHome({
      home,
      server,
      platform: 'darwin',
      registration: async () => (states.length > 0 ? server.pid : undefined),
      stop: async () => {
        stops += 1;
      },
      inspect: async () => states.shift(),
    });
    expect(stops).toBe(1);
    expect(states).toEqual([]);
    await expect(readdir(home)).rejects.toMatchObject({ code: 'ENOENT' });
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

it('HS2-7JSRW5 recognizes only the executable short name as an exiting process', () => {
  const command = '/synthetic/bin/hotsheet-server -C /synthetic/home/server-bootstrap.hs2';
  expect(exitingShortName('(hotsheet-server)', command)).toBe(true);
  expect(exitingShortName('(hotsheet-serv)', command)).toBe(true);
  expect(exitingShortName('(zsh)', command)).toBe(false);
  expect(exitingShortName('hotsheet-server', command)).toBe(false);
  expect(exitingShortName('/other/bin/hotsheet-server -C x', command)).toBe(false);
});

it('HS2-1HRQGR requires the registered PID to belong to the exact bootstrap store', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
  const bootstrap = join(home, 'server-bootstrap.hs2');
  const pid = 12345;
  try {
    await mkdir(bootstrap);
    await mkdir(join(home, 'instances'));
    await writeFile(join(home, 'instances', `${await fixtureProjectId(home)}.json`), JSON.stringify({ pid }));
    const processAt = (store) => ({
      pid,
      started: 'synthetic start',
      command: `hotsheet-server -C "${store}" --bind 127.0.0.1:0`,
    });
    await expect(stableDevFixtureServer(home, async () => processAt(bootstrap))).resolves.toEqual(processAt(bootstrap));
    await expect(stableDevFixtureServer(home, async () => processAt(`${bootstrap}-different`))).rejects.toThrow(
      'Could not attribute',
    );
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

it('HS2-1HRQGR matches the Windows process-table start identity and quoted bootstrap argument', () => {
  const path = String.raw`D:\Synthetic Fixtures\home\server-bootstrap.hs2`;
  const command = String.raw`"D:\Test Tools\HotSheet-Server.EXE" -C "${path}" --bind 127.0.0.1:0`;
  const server = parseProcessRows([`43\t12\t133989120042000000\tHotSheet-Server.EXE\t${command}`]).get(43);
  expect(server).toMatchObject({ pid: 43, started: '133989120042000000', command });
  expect(matchesStableDevFixture(server, [path.toLowerCase()], 'win32')).toBe(true);
  expect(matchesStableDevFixture(server, [`${path}-other`], 'win32')).toBe(false);
  expect(matchesStableDevFixture({ ...server, started: '0' }, [path], 'win32')).toBe(false);
});

it.each([
  { initial: 'full command', expectedStops: 1 },
  { initial: 'short name', expectedStops: 0 },
  { initial: 'arguments disappearing during registration', expectedStops: 0 },
])(
  'HS2-QZZGGH waits for the Linux short name after $initial without assuming stop authority',
  async ({ initial, expectedStops }) => {
    const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
    const server = {
      pid: 12345,
      started: '815471',
      command: '/synthetic/bin/hotsheet-server -C /synthetic/home/server-bootstrap.hs2',
    };
    const brief = { ...server, command: '[hotsheet-server]' };
    const states = [brief, brief];
    if (initial !== 'short name') states.unshift(server);
    if (initial === 'full command') states.unshift(server);
    let stops = 0;
    try {
      await removeStoppedStableDevHome({
        home,
        server,
        platform: 'linux',
        registration: async () => (states.length > 0 ? server.pid : undefined),
        stop: async () => {
          stops += 1;
        },
        inspect: async () => {
          await expect(readdir(home)).resolves.toEqual([]);
          return states.shift();
        },
      });
      expect(stops).toBe(expectedStops);
      expect(states).toEqual([]);
      await expect(readdir(home)).rejects.toMatchObject({ code: 'ENOENT' });
    } finally {
      await rm(home, { recursive: true, force: true });
    }
  },
);

it.each([
  { command: '[hotsheet-serve]', started: '815471', error: 'changed identity' },
  { command: '[hotsheet-server]', started: '815472', error: 'still has a live registration' },
  { command: '/other/bin/hotsheet-server -C /other/home', started: '815471', error: 'changed identity' },
])(
  'HS2-QZZGGH retains the home without stopping a foreign or reused PID ($command, $started)',
  async ({ command, started, error }) => {
    const home = await mkdtemp(join(tmpdir(), 'hotsheet-stable-home-'));
    const server = {
      pid: 12345,
      started: '815471',
      command: '/synthetic/bin/hotsheet-server -C /synthetic/home/server-bootstrap.hs2',
    };
    let stops = 0;
    try {
      await expect(
        removeStoppedStableDevHome({
          home,
          server,
          platform: 'linux',
          registration: async () => server.pid,
          stop: async () => {
            stops += 1;
          },
          inspect: async () => ({ ...server, command, started }),
        }),
      ).rejects.toThrow(error);
      expect(stops).toBe(0);
      await expect(readdir(home)).resolves.toEqual([]);
    } finally {
      await rm(home, { recursive: true, force: true });
    }
  },
);

it('HS2-QZZGGH reads precise Linux start ticks after arbitrary comm text', () => {
  const line = '12345 (state) with spaces) S 1 1 1 0 -1 0 0 0 0 0 1 2 3 4 20 0 1 0 815471 42';
  expect(parseLinuxProcessStart(line)).toBe('815471');
  expect(parseLinuxProcessStart(line.replace('815471', '815472'))).toBe('815472');
  expect(() => parseLinuxProcessStart('12345 (malformed) S 1 1')).toThrow('start ticks');
});
