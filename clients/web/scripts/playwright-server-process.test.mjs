import { EventEmitter } from 'node:events';

import { describe, expect, it } from 'vitest';

import { trackServerProcess, windowsDescendants } from './playwright-server-process.mjs';
import { parseProcessRows, windowsFiletime } from './windows-process-table.mjs';

// HS2-2XEDBD: an owned server's Windows children are proven by creation time, never by ppid alone.
const TRACKED_AT = Date.UTC(2026, 11, 28, 12, 0, 0);
const at = (offsetMs) => windowsFiletime(TRACKED_AT + offsetMs);

function server(pid) {
  return trackServerProcess(Object.assign(new EventEmitter(), { pid }), { now: () => TRACKED_AT });
}

function table(rows) {
  const snapshot = parseProcessRows(rows);
  return { snapshot: async () => snapshot };
}

describe('windowsDescendants (HS2-2XEDBD)', () => {
  it('brackets the server creation time when it starts tracking a server', () => {
    const tracked = server(900);
    expect(tracked.spawnedAfter).toBe(at(-5_000));
    expect(tracked.trackedAt).toBe(at(100));
  });

  it('names live children of a live server and skips a stale process that names its pid', async () => {
    const rows = table([
      `900\t20\t${at(-50)}\tnode.exe\tvite`,
      `901\t900\t${at(100)}\tesbuild.exe\t`,
      `1460\t900\t${at(-600_000)}\tMSBuild.exe\t`,
      `902\t901\t${at(200)}\tgrandchild.exe\t`,
    ]);
    expect(await windowsDescendants(server(900), rows, 'win32')).toEqual([{ ProcessId: 901, Name: 'esbuild.exe' }]);
  });

  it('proves the orphans of an exited server against the spawn bound', async () => {
    const rows = table([`901\t900\t${at(100)}\tesbuild.exe\t`, `1460\t900\t${at(-600_000)}\tMSBuild.exe\t`]);
    expect(await windowsDescendants(server(900), rows, 'win32')).toEqual([{ ProcessId: 901, Name: 'esbuild.exe' }]);
  });

  it('keeps a real orphan but skips the children of a later process that reuses the server pid', async () => {
    const rows = table([
      `900\t20\t${at(60_000)}\tother.exe\t`,
      `950\t900\t${at(61_000)}\tchild-of-other.exe\t`,
      `901\t900\t${at(100)}\tesbuild.exe\t`,
      `1460\t900\t${at(-600_000)}\tMSBuild.exe\t`,
    ]);
    expect(await windowsDescendants(server(900), rows, 'win32')).toEqual([{ ProcessId: 901, Name: 'esbuild.exe' }]);
  });

  it('uses the spawn bound when the server row has no readable creation time', async () => {
    const rows = table([
      `900\t20\t0\tnode.exe\t`,
      `901\t900\t${at(100)}\tesbuild.exe\t`,
      `902\t900\t0\tunreadable.exe\t`,
    ]);
    expect(await windowsDescendants(server(900), rows, 'win32')).toEqual([{ ProcessId: 901, Name: 'esbuild.exe' }]);
  });

  it('answers no descendants off Windows and requires the server pid on Windows', async () => {
    expect(await windowsDescendants(server(900), table([]), 'linux')).toEqual([]);
    await expect(windowsDescendants(server(undefined), table([]), 'win32')).rejects.toThrow(
      'Missing owned Windows server PID.',
    );
  });

  it('reports a process-table failure as a descendant inspection failure', async () => {
    const failing = { snapshot: async () => Promise.reject(new Error('helper timed out')) };
    await expect(windowsDescendants(server(900), failing, 'win32')).rejects.toThrow(
      'Could not inspect owned Windows descendants (helper timed out).',
    );
  });
});
