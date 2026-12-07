import { describe, expect, it } from 'vitest';

import { drawerAccessNotice, remoteSessionAccess } from './remote-session-access';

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
