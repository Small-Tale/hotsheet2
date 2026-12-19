import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { spawnSync } from './child-process';
import {
  holdPinnedHostLease,
  PINNED_HOST_LEASE_RENEW_MS,
  PINNED_HOST_LEASE_TTL_MS,
  pinnedHostLeaseLive,
  pinnedHostLeasePath,
  pinnedHostLive,
  processIsAlive,
  readPinnedHostLease,
  writePinnedHostLease,
} from './pinned-host-lease';

const homes: string[] = [];
function home() {
  const path = mkdtempSync(join(tmpdir(), 'hs2-fdtzx3-'));
  homes.push(path);
  return path;
}
afterEach(() => {
  for (const path of homes.splice(0)) rmSync(path, { recursive: true, force: true });
});

function fakeClock(start: number) {
  let now = start;
  const timers: { callback: () => void; ms: number; unref: ReturnType<typeof vi.fn>; cleared: boolean }[] = [];
  return {
    clock: {
      now: () => now,
      setInterval: (callback: () => void, ms: number) => {
        const timer = { callback, ms, unref: vi.fn(), cleared: false };
        timers.push(timer);
        return timer;
      },
      clearInterval: (timer: unknown) => {
        (timer as { cleared: boolean }).cleared = true;
      },
    },
    advance: (ms: number) => {
      now += ms;
      for (const timer of timers) if (!timer.cleared) timer.callback();
    },
    timers,
  };
}

describe('HS2-FDTZX3 pinned host lease', () => {
  it('is live only unexpired with a running host', () => {
    const lease = { pid: 7, expires_at_ms: 1_000 };
    expect(pinnedHostLeaseLive(lease, 999, (pid) => pid === 7)).toBe(true);
    expect(pinnedHostLeaseLive(lease, 1_000, () => true)).toBe(false);
    expect(pinnedHostLeaseLive(lease, 999, () => false)).toBe(false);
    expect(pinnedHostLeaseLive(undefined, 0, () => true)).toBe(false);
  });

  it('reads only a well-formed lease, in the shape the Rust server reads', () => {
    const machine = home();
    expect(readPinnedHostLease(machine)).toBeUndefined();
    writePinnedHostLease(machine, 42, 1_000);
    // `PinnedHostLease` in crates/hotsheet-server/src/lifecycle.rs: {pid, expires_at_ms}.
    expect(JSON.parse(readFileSync(pinnedHostLeasePath(machine), 'utf8'))).toEqual({
      pid: 42,
      expires_at_ms: 1_000 + PINNED_HOST_LEASE_TTL_MS,
    });
    expect(pinnedHostLeasePath(machine)).toBe(join(machine, 'instances', 'pinned-host.json'));
    // The staged temporary file never remains beside it.
    expect(readdirSync(join(machine, 'instances'))).toEqual(['pinned-host.json']);
    for (const text of ['{not json', '{"pid":"42","expires_at_ms":1}', '{"pid":0,"expires_at_ms":1}', '{"pid":4}']) {
      writeFileSync(pinnedHostLeasePath(machine), text);
      expect(readPinnedHostLease(machine), text).toBeUndefined();
    }
  });

  it('protects while this host runs and lapses once its process is gone', () => {
    const machine = home();
    writePinnedHostLease(machine, process.pid);
    expect(pinnedHostLive(machine)).toBe(true);
    const exited = spawnSync(process.execPath, ['-e', 'process.stdout.write(String(process.pid))']);
    const gone = Number(exited.stdout);
    expect(processIsAlive(gone)).toBe(false);
    writePinnedHostLease(machine, gone);
    expect(pinnedHostLive(machine)).toBe(false);
    writePinnedHostLease(machine, process.pid, Date.now() - PINNED_HOST_LEASE_TTL_MS - 1);
    expect(pinnedHostLive(machine)).toBe(false);
  });

  it('renews on its interval without holding the process open, and releases only its own lease', () => {
    const machine = home(),
      { clock, advance, timers } = fakeClock(10_000);
    const release = holdPinnedHostLease(machine, process.pid, clock);
    expect(readPinnedHostLease(machine)).toEqual({
      pid: process.pid,
      expires_at_ms: 10_000 + PINNED_HOST_LEASE_TTL_MS,
    });
    expect(timers).toHaveLength(1);
    expect(timers[0]?.ms).toBe(PINNED_HOST_LEASE_RENEW_MS);
    expect(timers[0]?.unref).toHaveBeenCalled();
    advance(PINNED_HOST_LEASE_RENEW_MS);
    expect(readPinnedHostLease(machine)?.expires_at_ms).toBe(
      10_000 + PINNED_HOST_LEASE_RENEW_MS + PINNED_HOST_LEASE_TTL_MS,
    );
    release();
    expect(timers[0]?.cleared).toBe(true);
    expect(existsSync(pinnedHostLeasePath(machine))).toBe(false);
    release();

    // Another pinned host took over: releasing never removes its lease.
    const second = fakeClock(20_000);
    const releaseSecond = holdPinnedHostLease(machine, process.pid, second.clock);
    writePinnedHostLease(machine, 999_999, 20_000);
    releaseSecond();
    expect(readPinnedHostLease(machine)?.pid).toBe(999_999);
  });

  it('reports a failed renewal and keeps the host running', () => {
    const machine = home(),
      { clock, advance } = fakeClock(0),
      report = vi.fn();
    const release = holdPinnedHostLease(machine, process.pid, clock, report);
    // A directory where the lease belongs makes the next publish fail.
    rmSync(pinnedHostLeasePath(machine));
    mkdirSync(pinnedHostLeasePath(machine));
    advance(PINNED_HOST_LEASE_RENEW_MS);
    expect(report).toHaveBeenCalledTimes(1);
    expect(() => {
      release();
    }).not.toThrow();
  });
});
