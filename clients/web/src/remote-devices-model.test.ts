import { describe, expect, it } from 'vitest';

import {
  certificateSummary,
  deviceTime,
  hostCertificateSummary,
  parseRemoteDeviceList,
  pendingDeviceSummary,
  remoteDeviceLifetime,
  remoteDeviceLifetimeState,
  remoteDeviceSummary,
} from './remote-devices-model';
import { defined } from './test-defined';

/** The server's `/remote-auth/owner` shape (crates/hotsheet-server/src/routes/remote_auth.rs `DeviceList`). */
const SERVER_DEVICE_LIST = {
  server_id: 'synthetic-server',
  revision: 1_794_000_000_123,
  pair_ttl_seconds: 900,
  manager: { device_id: 'D1', local: false },
  devices: [
    {
      id: 'D1',
      server_id: 'synthetic-server',
      label: 'Chrome on macOS',
      role: 'read_write',
      admin: true,
      local: false,
      origin: 'http://127.0.0.1:4175',
      created_at: 100,
      last_used_at: 200,
      expires_at: 300,
    },
  ],
  pending: [
    { id: 'P1', label: 'Safari on iPhone', origin: 'https://h.example', created_at: 1, expires_at: 2, approved: false },
  ],
};

describe('HS2-4B0KSD device lifetime in the list', () => {
  const lifetime = {
    renewed_at: 100,
    idle_expires_at: 250,
    renewal_requested_at: null,
    reminder_day: null,
    expired: false,
  };
  const device = (overrides: Record<string, unknown> = {}) =>
    parseRemoteDeviceList({
      ...SERVER_DEVICE_LIST,
      devices: [{ ...defined(SERVER_DEVICE_LIST.devices[0]), ...lifetime, ...overrides }],
    }).devices[0];
  const at = (seconds: number) => `t${String(seconds)}`;

  it('reads the lifetime and names each state, ending at the earlier clock', () => {
    expect(device()).toMatchObject(lifetime);
    expect(remoteDeviceLifetimeState(defined(device()))).toBe('active');
    expect(remoteDeviceLifetime(defined(device()), at)).toBe('expires t250');
    expect(remoteDeviceLifetimeState(defined(device({ reminder_day: 70 })))).toBe('reminder');
    expect(remoteDeviceLifetimeState(defined(device({ renewal_requested_at: 240, reminder_day: 70 })))).toBe(
      'renewal_requested',
    );
    expect(remoteDeviceLifetime(defined(device({ renewal_requested_at: 240 })), at)).toBe(
      'asks to be renewed · expires t250',
    );
    const expired = device({ expired: true, renewal_requested_at: 240 });
    expect(remoteDeviceLifetimeState(defined(expired))).toBe('expired');
    expect(remoteDeviceLifetime(defined(expired), at)).toBe('approval expired t250; renew to restore it');
  });

  it('reads a host from before the lifetime fields as counted from approval', () => {
    expect(parseRemoteDeviceList(SERVER_DEVICE_LIST).devices[0]).toMatchObject({
      renewed_at: 100,
      idle_expires_at: 300,
      renewal_requested_at: null,
      reminder_day: null,
      expired: false,
    });
    expect(() => device({ expired: 'yes' })).toThrow(/invalid device list/);
    expect(() => device({ reminder_day: 'soon' })).toThrow(/invalid device list/);
  });
});

describe('HS2-DXM0YN remote device list contract', () => {
  it('parses the server answer and keeps an absent manager device for the trusted host', () => {
    const parsed = parseRemoteDeviceList(SERVER_DEVICE_LIST);
    expect(parsed.manager).toEqual({ device_id: 'D1', local: false });
    expect(parsed.devices[0]).toMatchObject({ id: 'D1', role: 'read_write', admin: true, local: false });
    expect(parsed.pending[0]?.approved).toBe(false);
    const host = parseRemoteDeviceList({ ...SERVER_DEVICE_LIST, manager: { local: true } });
    expect(host.manager).toEqual({ local: true });
  });

  it.each([
    [
      'a missing grant',
      { ...SERVER_DEVICE_LIST, devices: [{ ...defined(SERVER_DEVICE_LIST.devices[0]), admin: undefined }] },
    ],
    [
      'an unknown role',
      { ...SERVER_DEVICE_LIST, devices: [{ ...defined(SERVER_DEVICE_LIST.devices[0]), role: 'owner' }] },
    ],
    ['a missing cursor', { ...SERVER_DEVICE_LIST, revision: 'next' }],
    ['a numeric manager id', { ...SERVER_DEVICE_LIST, manager: { device_id: 7, local: true } }],
    ['no pending list', { ...SERVER_DEVICE_LIST, pending: undefined }],
    ['a pending entry without approval state', { ...SERVER_DEVICE_LIST, pending: [{ id: 'P1' }] }],
    ['an array body', []],
  ])('refuses %s', (_reason, body) => {
    expect(() => parseRemoteDeviceList(body)).toThrow(/invalid device list/);
  });

  it('describes access in words, not color alone', () => {
    const device = defined(parseRemoteDeviceList(SERVER_DEVICE_LIST).devices[0]);
    const at = (seconds: number) => `t${String(seconds)}`;
    expect(remoteDeviceSummary(device, at)).toBe('Read-write, administrator · last used t200 · expires t300');
    expect(remoteDeviceSummary({ ...device, role: 'read_only', admin: false, local: true }, at)).toBe(
      'Read-only, host access · last used t200 · expires t300',
    );
    const pending = defined(parseRemoteDeviceList(SERVER_DEVICE_LIST).pending[0]);
    expect(pendingDeviceSummary(pending, at)).toBe('Request P1 · expires t2 · https://h.example');
    expect(pendingDeviceSummary({ ...pending, approved: true }, at)).toBe(
      'Request P1 · waiting for https://h.example to finish pairing',
    );
  });
});

describe('HS2-MSXYJN certificate rows in the device list', () => {
  /** The server's `CertificateInfo` and `HostCertificateInfo` (crates/hotsheet-tls/src/renewal.rs). */
  const withCertificates = {
    ...SERVER_DEVICE_LIST,
    host_certificate: {
      fingerprint: 'h'.repeat(64),
      issued_at: 10,
      expires_at: 20,
      state: 'reminder',
      reminder_days_left: 25,
    },
    certificates: [
      {
        name: 'synthetic-desk',
        fingerprint: 'd'.repeat(64),
        role: 'read_only',
        issued_at: 10,
        expires_at: 100,
        state: 'renewal_requested',
        reminder_days_left: 40,
        renewal_requested_at: 50,
        renewal_approved_at: null,
      },
      {
        name: 'synthetic-tablet',
        fingerprint: 't'.repeat(64),
        role: null,
        issued_at: 10,
        expires_at: 5,
        state: 'export_needed',
        reminder_days_left: null,
        renewal_requested_at: null,
        renewal_approved_at: 60,
      },
      {
        name: 'synthetic-denied',
        fingerprint: 'x'.repeat(64),
        role: 'deny',
        issued_at: 10,
        expires_at: 100,
        state: 'ok',
        reminder_days_left: null,
        renewal_requested_at: null,
        renewal_approved_at: null,
      },
    ],
  };

  it('parses the rows, leaves them out for a host without mTLS, and refuses an unknown state', () => {
    const list = parseRemoteDeviceList(withCertificates);
    expect(list.host_certificate?.state).toBe('reminder');
    expect(list.certificates?.map((row) => [row.name, row.role, row.state])).toEqual([
      ['synthetic-desk', 'read_only', 'renewal_requested'],
      ['synthetic-tablet', null, 'export_needed'],
      ['synthetic-denied', 'deny', 'ok'],
    ]);
    expect(list.certificates?.[0]?.renewal_requested_at).toBe(50);
    const bare = parseRemoteDeviceList(SERVER_DEVICE_LIST);
    expect('certificates' in bare || 'host_certificate' in bare).toBe(false);
    expect(() =>
      parseRemoteDeviceList({
        ...withCertificates,
        certificates: [{ ...defined(withCertificates.certificates[0]), state: 'mystery' }],
      }),
    ).toThrow('certificates[0].state');
  });

  it('describes expiry first, then the role, and names the next step after an approval', () => {
    const list = parseRemoteDeviceList(withCertificates);
    const [desk, tablet, denied] = list.certificates ?? [];
    const at = (seconds: number) => `t${String(seconds)}`;
    expect(certificateSummary(defined(desk), at)).toBe('Expires t100 · read-only');
    // HS2-6GZ1XX: Download Renewal on the host; another manager is sent to the host or its CLI.
    expect(certificateSummary(defined(tablet), at)).toContain('Download Renewal once and copy it to the device');
    expect(certificateSummary(defined(tablet), at, false)).toContain(
      'download it on the host, or run hotsheet-cli cert export synthetic-tablet there',
    );
    expect(certificateSummary({ ...defined(tablet), state: 'awaiting_device', renewal_exported_at: 70 }, at)).toMatch(
      /^Renewal downloaded t70 · import it on the device · /,
    );
    expect(tablet?.renewal_exported_at).toBeNull();
    const exported = { ...defined(withCertificates.certificates[0]), renewal_exported_at: 5 };
    expect(
      parseRemoteDeviceList({ ...withCertificates, certificates: [exported] }).certificates?.[0]?.renewal_exported_at,
    ).toBe(5);
    expect(() =>
      parseRemoteDeviceList({ ...withCertificates, certificates: [{ ...exported, renewal_exported_at: 'soon' }] }),
    ).toThrow('certificates[0].renewal_exported_at');
    expect(certificateSummary(defined(denied), at)).toBe('Expires t100 · denied');
    expect(certificateSummary({ ...defined(desk), state: 'awaiting_device', role: 'read_write' }, at)).toBe(
      'Renewed · the device collects it on its next connection · read-write',
    );
    expect(certificateSummary({ ...defined(desk), state: 'expired', role: null }, at)).toBe(
      'Expired t100 · read-write (no role set)',
    );
    expect(list.host_certificate && hostCertificateSummary(list.host_certificate, at)).toBe('Expires t20');
  });
});

describe('HS2-MSXYJN device times', () => {
  it('names the year only for a time in another year', () => {
    const now = Date.UTC(2026, 5, 15, 12);
    expect(deviceTime(Date.UTC(2026, 6, 1, 12) / 1000, now)).not.toContain('2026');
    expect(deviceTime(Date.UTC(2027, 6, 1, 12) / 1000, now)).toContain('2027');
  });
});
