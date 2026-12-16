import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

/**
 * The pinned production host's owner lease (HS2-FDTZX3): `instances/pinned-host.json` under the
 * machine home. The host writes it at start, renews it while it runs and removes it on a clean exit;
 * a restarted host that adopts a same-build server writes its own. A pinned server
 * (`launcher=local-host-snapshot`) is protected from an ordinary stop and from replacement by
 * another host only while some pinned host holds a live lease. `PinnedHostLease` in
 * `crates/hotsheet-server/src/lifecycle.rs` reads the same file.
 */
export const PINNED_HOST_LEASE = 'pinned-host.json';

/** How often the host renews its lease, and how long a lease lives without renewal. */
export const PINNED_HOST_LEASE_RENEW_MS = 60_000;
export const PINNED_HOST_LEASE_TTL_MS = 180_000;

export interface PinnedHostLease {
  pid: number;
  expires_at_ms: number;
}

export function pinnedHostLeasePath(machineHome: string): string {
  return resolve(machineHome, 'instances', PINNED_HOST_LEASE);
}

/** The recorded lease, when present and well formed. */
export function readPinnedHostLease(machineHome: string): PinnedHostLease | undefined {
  try {
    const lease: unknown = JSON.parse(readFileSync(pinnedHostLeasePath(machineHome), 'utf8'));
    if (
      lease &&
      typeof lease === 'object' &&
      'pid' in lease &&
      Number.isSafeInteger(lease.pid) &&
      (lease.pid as number) > 0 &&
      'expires_at_ms' in lease &&
      Number.isSafeInteger(lease.expires_at_ms)
    )
      return { pid: lease.pid as number, expires_at_ms: lease.expires_at_ms as number };
  } catch {
    // Missing or unreadable: no lease.
  }
  return undefined;
}

export function processIsAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}

/** Live while unexpired and its host process runs. The expiry bounds pid reuse after a host crash;
 * the pid check lets a host that exited release protection at once. */
export function pinnedHostLeaseLive(
  lease: PinnedHostLease | undefined,
  now = Date.now(),
  alive: (pid: number) => boolean = processIsAlive,
): boolean {
  return lease !== undefined && lease.expires_at_ms > now && alive(lease.pid);
}

/** Whether a pinned host still protects the machine server under this home. */
export function pinnedHostLive(
  machineHome: string,
  now = Date.now(),
  alive: (pid: number) => boolean = processIsAlive,
): boolean {
  return pinnedHostLeaseLive(readPinnedHostLease(machineHome), now, alive);
}

/** Publish this host's lease atomically, so a reader never sees a half-written file. */
export function writePinnedHostLease(machineHome: string, pid: number, now = Date.now()): void {
  const path = pinnedHostLeasePath(machineHome),
    staged = `${path}.${pid}.tmp`;
  mkdirSync(resolve(machineHome, 'instances'), { recursive: true });
  writeFileSync(staged, `${JSON.stringify({ pid, expires_at_ms: now + PINNED_HOST_LEASE_TTL_MS })}\n`, {
    mode: 0o600,
  });
  renameSync(staged, path);
}

interface LeaseClock {
  now: () => number;
  setInterval: (callback: () => void, ms: number) => { unref?: () => void };
  clearInterval: (timer: ReturnType<LeaseClock['setInterval']>) => void;
}

const systemClock: LeaseClock = {
  now: () => Date.now(),
  setInterval: (callback, ms) => setInterval(callback, ms),
  clearInterval: (timer) => {
    clearInterval(timer as ReturnType<typeof setInterval>);
  },
};

/**
 * Hold the lease for this host: write it now, renew it until released, and on release remove it
 * only while it still names this host (another pinned host may have taken over). Renewal never
 * keeps the process alive, and a failed write never stops the host; its server is then simply
 * unprotected.
 */
export function holdPinnedHostLease(
  machineHome: string,
  pid = process.pid,
  clock: LeaseClock = systemClock,
  report: (error: unknown) => void = (error) => {
    console.warn(`Hot Sheet could not renew the pinned host lease: ${String(error)}`);
  },
): () => void {
  const renew = () => {
    try {
      writePinnedHostLease(machineHome, pid, clock.now());
    } catch (error) {
      report(error);
    }
  };
  renew();
  const timer = clock.setInterval(renew, PINNED_HOST_LEASE_RENEW_MS);
  timer.unref?.();
  let released = false;
  return () => {
    if (released) return;
    released = true;
    clock.clearInterval(timer);
    if (readPinnedHostLease(machineHome)?.pid === pid) rmSync(pinnedHostLeasePath(machineHome), { force: true });
  };
}
