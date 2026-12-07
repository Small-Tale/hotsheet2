import { describe, expect, it } from 'vitest';

import {
  createRemoteSessionFollower,
  drawerAccessNotice,
  remoteSessionAccess,
  remoteSessionMayHaveChanged,
} from './remote-session-access';

const device = (role?: string) => ({
  renewed_at: 1,
  expires_at: 2,
  idle_expires_at: 3,
  reminder_day: null,
  renewal_requested_at: null,
  ...(role === undefined ? {} : { role }),
});

describe('remote session access (HS2-NHB2XF)', () => {
  it('reads the role from the session device record', () => {
    expect(remoteSessionAccess({ device: device('read_only') })).toEqual({ kind: 'read_only' });
    expect(remoteSessionAccess({ device: device('read_write') })).toEqual({ kind: 'read_write' });
  });

  it('treats an ended approval as no access, with the failure sentence', () => {
    expect(remoteSessionAccess({ failure: 'session_revoked' })).toEqual({
      kind: 'none',
      reason: 'The remote server revoked this computer’s access.',
    });
    expect(remoteSessionAccess({ failure: 'session_expired' })?.kind).toBe('none');
    expect(remoteSessionAccess({ failure: 'unauthorized' })?.kind).toBe('none');
  });

  it('says nothing for an unreachable host, a certificate binding, an older peer, or a bad role', () => {
    expect(remoteSessionAccess({ failure: 'unreachable' })).toBeUndefined();
    expect(remoteSessionAccess({ failure: 'unsupported' })).toBeUndefined();
    expect(remoteSessionAccess({ device: device() })).toBeUndefined();
    expect(remoteSessionAccess({ device: device('admin') })).toBeUndefined();
    expect(remoteSessionAccess({ device: null })).toBeUndefined();
    expect(remoteSessionAccess({})).toBeUndefined();
  });

  it('explains read-only and ended access in the drawer, and nothing for read-write or unknown access', () => {
    expect(drawerAccessNotice({ kind: 'read_only' }, 'Build host')).toEqual({
      title: 'Read-Only Access',
      detail: 'Build host gave this computer read-only access, so terminals there can’t be started or opened.',
    });
    expect(drawerAccessNotice(remoteSessionAccess({ failure: 'session_revoked' }), 'Build host')).toEqual({
      title: 'No Access',
      detail: 'The remote server revoked this computer’s access. Terminals there can’t be started or opened.',
    });
    expect(drawerAccessNotice({ kind: 'read_write' }, 'Build host')).toBeUndefined();
    expect(drawerAccessNotice(undefined, 'Build host')).toBeUndefined();
  });
});

describe('following remote session changes (HS2-X8E1M2)', () => {
  it('recognizes only the anonymous grants event as a possible session change', () => {
    expect(remoteSessionMayHaveChanged([{ kind: 'ticket_updated' }, { kind: 'browser_grants' }])).toBe(true);
    expect(remoteSessionMayHaveChanged([{ kind: 'pairing_requests' }, { kind: 'live_state' }])).toBe(false);
    expect(remoteSessionMayHaveChanged([])).toBe(false);
  });

  it('reads each server once at a time, queues exactly one more read per burst, and keeps servers apart', async () => {
    const reads: string[] = [],
      gates: Array<() => void> = [];
    const recheck = createRemoteSessionFollower(async (binding) => {
      reads.push(binding);
      await new Promise<void>((resolve) => gates.push(resolve));
    });
    const first = recheck('A');
    void recheck('A');
    void recheck('A');
    void recheck('B');
    expect(reads).toEqual(['A', 'B']);
    gates.shift()!();
    await new Promise((resolve) => setTimeout(resolve, 0));
    // The burst during A's first read became exactly one more read of A.
    expect(reads).toEqual(['A', 'B', 'A']);
    gates.shift()!();
    gates.shift()!();
    await first;
    expect(reads).toEqual(['A', 'B', 'A']);
    // Empty, then refilled: a later change starts a fresh read.
    const later = recheck('A');
    expect(reads).toEqual(['A', 'B', 'A', 'A']);
    gates.shift()!();
    await later;
  });

  it('drops a failed read and reads again on the next request', async () => {
    let calls = 0;
    const recheck = createRemoteSessionFollower(async () => {
      calls += 1;
      if (calls === 1) throw new Error('offline');
    });
    await recheck('A');
    await recheck('A');
    expect(calls).toBe(2);
  });
});
