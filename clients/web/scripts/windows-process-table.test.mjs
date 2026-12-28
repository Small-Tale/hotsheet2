import { spawn } from 'node:child_process';
import { basename } from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  createProcessTable,
  descendantsIn,
  parseProcessRows,
  powershellHelperCommand,
  provenChild,
  windowsFiletime,
} from './windows-process-table.mjs';

// HS2-S5BQRD: the line protocol, sharing, restart, and timeout of the Windows process-table helper,
// driven by a synthetic Node helper so they run on every platform.
const FAKE = `
const mode = process.argv[1];
const releaseHeldReply = mode === 'held' ? new Promise((release) => process.once('message', release)) : undefined;
let queries = 0;
if (mode === 'mute') process.stderr.write('synthetic startup failure\\n');
else process.stdout.write(mode === 'silent' ? '#ready\\r\\n' : '#ready\\r\\n#native\\r\\n');
process.stdin.setEncoding('utf8');
let buffer = '';
process.stdin.on('data', (chunk) => {
  buffer += chunk;
  let end;
  while ((end = buffer.indexOf('\\n')) >= 0) {
    buffer = buffer.slice(end + 1);
    queries += 1;
    if (mode === 'silent' || mode === 'mute') continue;
    if (mode === 'partial') {
      process.stdout.write('4\\t0\\t0\\tSystem\\t\\r\\n');
      continue;
    }
    const reply = () => process.stdout.write('4\\t0\\t0\\tSystem\\t\\r\\n' + (100 + queries) + '\\t4\\t132000000000000000\\tsynthetic tool.exe\\t"C:\\\\synthetic tool.exe" --home C:\\\\home\\r\\nnot a row\\r\\n.\\r\\n');
    if (releaseHeldReply && queries > 1) void releaseHeldReply.then(reply);
    else reply();
    if (mode === 'exit-after-answer') process.exit(0);
  }
});
`;
const fake = (mode = 'answer') => ({ command: process.execPath, args: ['-e', FAKE, mode] });

describe('Windows process table (HS2-S5BQRD)', () => {
  it('answers each query from one warm helper and shares a query in flight', async () => {
    const table = createProcessTable({ command: fake() });
    try {
      const [first, shared] = await Promise.all([table.snapshot(), table.snapshot()]);
      expect(shared).toBe(first);
      expect(first.get(4)).toEqual({ pid: 4, ppid: 0, started: '0', name: 'System', command: '' });
      expect(first.get(101)).toEqual({
        pid: 101,
        ppid: 4,
        started: '132000000000000000',
        name: 'synthetic tool.exe',
        command: '"C:\\synthetic tool.exe" --home C:\\home',
      });
      expect(first.size).toBe(2);
      // A later query reaches the same helper, which counts it as its second.
      expect((await table.snapshot()).has(102)).toBe(true);
    } finally {
      table.close();
    }
  });

  it('starts a new helper after the previous one exits', async () => {
    const table = createProcessTable({ command: fake('exit-after-answer') });
    try {
      expect((await table.snapshot()).has(101)).toBe(true);
      // The first helper exited after answering; the next query may race its exit, then restarts.
      const next = await table.snapshot().catch(() => table.snapshot());
      expect(next.has(101)).toBe(true);
    } finally {
      table.close();
    }
  });

  it('keeps a slow helper working and gives its late answer to the next caller', async () => {
    const children = [];
    const table = createProcessTable({
      command: fake('held'),
      timeoutMs: 700,
      spawnImpl: (command, args, options) => {
        const child = spawn(command, args, { ...options, stdio: [...options.stdio, 'ipc'] });
        children.push(child);
        return child;
      },
    });
    try {
      // The first answer comes at once; the second remains held even after the caller times out.
      expect((await table.snapshot()).has(101)).toBe(true);
      // The caller's bound expires first, and the error names the stage: started, query running.
      await expect(table.snapshot()).rejects.toThrow(
        /did not answer within 700 ms: PowerShell started after \d+ ms; its process reader was ready after \d+ ms; the query has run \d+ ms with 0 rows so far\./,
      );
      // HS2-F68X2D: attach the next caller before releasing the same helper's pending reply.
      const late = table.snapshot();
      children[0].send('release');
      expect((await late).has(102)).toBe(true);
      expect(children).toHaveLength(1);
    } finally {
      table.close();
      for (const child of children) {
        if (!child.stdin.writableEnded) child.stdin.end();
        if (child.connected) child.disconnect();
      }
    }
  });

  it('replaces a helper whose query stays unanswered past the restart bound', async () => {
    let started = 0;
    const table = createProcessTable({
      command: fake('silent'),
      timeoutMs: 1_000,
      restartAfterMs: 1_500,
      spawnImpl: (...args) => {
        started += 1;
        return (started === 1 ? spawnSilent : spawnAnswering)(...args);
      },
    });
    try {
      await expect(table.snapshot()).rejects.toThrow(/did not answer within 1000 ms/);
      // Within the restart bound the stuck query is shared, not repeated or replaced.
      await expect(table.snapshot()).rejects.toThrow(/did not answer within 1000 ms/);
      expect(started).toBe(1);
      // Past it, the stuck helper is replaced and a new one answers.
      expect((await table.snapshot()).has(101)).toBe(true);
      expect(started).toBe(2);
    } finally {
      table.close();
    }
  }, 15_000);

  it('HS2-V9PS2V names the reader stage and the last process a stalled query read', async () => {
    const stalled = createProcessTable({ command: fake('partial'), timeoutMs: 1_000 });
    const unprepared = createProcessTable({ command: fake('silent'), timeoutMs: 1_000 });
    try {
      await expect(stalled.snapshot()).rejects.toThrow(
        /its process reader was ready after \d+ ms; the query has run \d+ ms with 1 rows so far \(last pid 4 System\)\./,
      );
      await expect(unprepared.snapshot()).rejects.toThrow(
        /PowerShell started after \d+ ms; its process reader is not ready; the query has run \d+ ms with 0 rows so far\./,
      );
    } finally {
      stalled.close();
      unprepared.close();
    }
  });

  it('names a helper that never started and reports its stderr', async () => {
    const table = createProcessTable({ command: fake('mute'), timeoutMs: 3_000 });
    try {
      await expect(table.snapshot()).rejects.toThrow(
        /PowerShell has not started after \d+ ms\. Helper stderr: synthetic startup failure/,
      );
    } finally {
      table.close();
    }
  });

  it('warms the helper before the first poll and bounds the warm-up', async () => {
    const warm = createProcessTable({ command: fake() });
    const silent = createProcessTable({ command: fake('silent'), timeoutMs: 2_000 });
    try {
      await warm.warm(5_000);
      expect((await warm.snapshot()).has(102)).toBe(true);
      await silent.snapshot().catch(() => undefined);
      await expect(silent.warm(200)).rejects.toThrow(/did not warm within 200 ms: PowerShell started after \d+ ms/);
    } finally {
      warm.close();
      silent.close();
    }
  });

  it('reads names and command lines with spaces and CRLF endings and skips lines that are not rows', () => {
    const table = parseProcessRows(['12\t4\t99\ta b c.exe\tc.exe --flag  two\r', '', 'garbage', '13\t12\t100\tx']);
    expect([...table.keys()]).toEqual([12, 13]);
    expect(table.get(12)?.name).toBe('a b c.exe');
    expect(table.get(12)?.command).toBe('c.exe --flag  two');
    expect(table.get(13)?.command).toBe('');
  });

  it('walks every descendant generation of a root, nearest first', () => {
    const table = parseProcessRows([
      '10\t1\t1\troot\t',
      '11\t10\t1\tchild\t',
      '12\t11\t1\tgrandchild\t',
      '13\t1\t1\tunrelated\t',
    ]);
    expect(descendantsIn(table, 10)).toEqual([11, 12]);
    expect(descendantsIn(table, 13)).toEqual([]);
  });

  it('HS2-2XEDBD skips a stale process that names a reused pid as its parent', () => {
    // Platforms 52258506352: an MSBuild node and its conhost from an earlier native build kept the
    // pid of their exited creator, and Windows reused that pid for a Vite fixture process.
    const table = parseProcessRows([
      '1460\t900\t1000\tMSBuild.exe\t',
      '4200\t1460\t1001\tconhost.exe\t',
      '900\t20\t5000\tnode.exe\tlauncher',
      '901\t900\t5001\tnode.exe\tvite',
      '902\t901\t5002\tesbuild.exe\t',
      '903\t901\t5001\tesbuild.exe\tcreated in the same tick as its parent',
    ]);
    expect(descendantsIn(table, 900)).toEqual([901, 902, 903]);
    // The conhost's own link to the stale MSBuild node is real.
    expect(descendantsIn(table, 1460)).toEqual([4200]);
  });

  it('HS2-2XEDBD skips a stale grandchild under a reused intermediate pid', () => {
    const table = parseProcessRows([
      '10\t1\t100\troot\t',
      '11\t10\t200\tchild\t',
      '12\t11\t150\tolder than its claimed parent\t',
      '13\t12\t300\tchild of the stale process\t',
      '14\t11\t250\tgrandchild\t',
    ]);
    expect(descendantsIn(table, 10)).toEqual([11, 14]);
  });

  it('HS2-2XEDBD does not count a link whose creation time is unknown', () => {
    // The helper reports 0 for a process it may not open.
    const table = parseProcessRows([
      '10\t1\t100\troot\t',
      '11\t10\t0\tprotected child\t',
      '12\t1\t0\tunreadable root\t',
      '13\t12\t500\tchild\t',
    ]);
    expect(descendantsIn(table, 10)).toEqual([]);
    expect(descendantsIn(table, 12)).toEqual([]);
    expect(descendantsIn(table, 99)).toEqual([]);
  });

  it('HS2-2XEDBD proves the children of an exited root against a lower bound', () => {
    const table = parseProcessRows(['11\t10\t200\torphan\t', '12\t10\t50\tstale\t', '13\t11\t300\tgrandchild\t']);
    expect(descendantsIn(table, 10)).toEqual([]);
    expect(descendantsIn(table, 10, { rootStarted: '100' })).toEqual([11, 13]);
    // The bound overrides the row of a later process that reuses the root pid.
    const reused = parseProcessRows(['10\t1\t900\tnewer process\t', '11\t10\t200\torphan\t']);
    expect(descendantsIn(reused, 10)).toEqual([]);
    expect(descendantsIn(reused, 10, { rootStarted: '100' })).toEqual([11]);
  });

  it('HS2-2XEDBD keeps the ppid walk for POSIX rows, whose orphans the kernel reparents', () => {
    const table = new Map(
      [
        { pid: 10, ppid: 1, started: 'Mon Dec 28 10:00:05 2026' },
        { pid: 11, ppid: 10, started: 'Mon Dec 28 10:00:01 2026' },
      ].map((row) => [row.pid, row]),
    );
    expect(descendantsIn(table, 10)).toEqual([11]);
    expect(descendantsIn(table, 20)).toEqual([]);
    expect(provenChild({ started: 'Mon Dec 28 10:00:01 2026' }, undefined)).toBe(true);
    // A Windows time on one side only is not a proof.
    expect(provenChild({ started: '5' }, 'Mon Dec 28 10:00:01 2026')).toBe(false);
    expect(provenChild({ started: '5' }, undefined)).toBe(false);
  });

  it('HS2-2XEDBD converts epoch milliseconds to the FILETIME the helper prints', () => {
    expect(windowsFiletime(0)).toBe('116444736000000000');
    expect(windowsFiletime(1.9)).toBe('116444736000010000');
    expect(BigInt(windowsFiletime(Date.UTC(2026, 11, 28)))).toBe(
      BigInt(Date.UTC(2026, 11, 28)) * 10_000n + 116_444_736_000_000_000n,
    );
  });

  it('passes the helper script encoded, so it needs no shell quoting', () => {
    const { command, args } = powershellHelperCommand();
    expect(command).toBe('powershell.exe');
    expect(args.slice(0, 3)).toEqual(['-NoProfile', '-NonInteractive', '-EncodedCommand']);
    const script = Buffer.from(args[3] ?? '', 'base64').toString('utf16le');
    expect(script).toContain("[Console]::Out.WriteLine('.')");
    expect(script).toContain('-join [char]9');
    expect(script.indexOf("WriteLine('#ready')")).toBeLessThan(script.indexOf('ReadLine()'));
  });

  it('HS2-V9PS2V reads the table through Toolhelp and process handles, never WMI or a compiler', () => {
    const script = Buffer.from(powershellHelperCommand().args[3] ?? '', 'base64').toString('utf16le');
    // The first WMI query stalled 20-41 s on the hosted arm64 runner after PowerShell had started.
    expect(script).not.toMatch(/Cim|Wmi|Win32_Process|Add-Type|Get-Process/iu);
    // Nor any cmdlet: the first one loads and discovers modules, which stalled the arm64 helper
    // between `#ready` and `#native` for 41 s (Platforms 52091215407). Only its own function runs.
    expect(new Set(script.match(/\b[A-Z][a-z]+-[A-Z][A-Za-z]+\b/gu))).toEqual(new Set(['Add-Native']));
    expect(script.indexOf("WriteLine('#native')")).toBeLessThan(script.indexOf('ReadLine()'));
    for (const call of ['CreateToolhelp32Snapshot', 'Process32NextW', 'GetProcessTimes', 'NtQueryInformationProcess'])
      expect(script).toContain(`'${call}'`);
    // Every handle the helper opens is closed in a finally block.
    expect(script.match(/CloseHandle\(/gu)).toHaveLength(2);
    expect(script.match(/finally \{\n\s+\[void\]\$api::CloseHandle/gu)).toHaveLength(2);
  });

  it.runIf(process.platform === 'win32')(
    'HS2-V9PS2V answers a cold helper with the parent, name, start time and command line of real processes',
    async () => {
      const marker = `hs2-v9ps2v-${process.pid}`;
      const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1e6)', marker], {
        stdio: 'ignore',
        windowsHide: true,
      });
      const table = createProcessTable();
      try {
        const rows = await table.snapshot();
        const own = rows.get(process.pid);
        expect(own?.ppid).toBe(process.ppid);
        expect(own?.name.toLowerCase()).toBe(basename(process.execPath).toLowerCase());
        expect(Number(own?.started)).toBeGreaterThan(0);
        const spawned = rows.get(child.pid ?? -1);
        expect(spawned?.ppid).toBe(process.pid);
        expect(spawned?.command).toContain(marker);
        expect(descendantsIn(rows, process.pid)).toContain(child.pid);
        // A second query of the same helper names the same processes by the same start times.
        const again = await table.snapshot();
        expect(again.get(child.pid ?? -1)?.started).toBe(spawned?.started);
        expect(again.get(process.pid)?.started).toBe(own?.started);
      } finally {
        table.close();
        child.kill();
      }
    },
  );
});

function spawnSilent(_command, _args, options) {
  return spawn(process.execPath, ['-e', FAKE, 'silent'], options);
}

function spawnAnswering(_command, _args, options) {
  return spawn(process.execPath, ['-e', FAKE, 'answer'], options);
}
