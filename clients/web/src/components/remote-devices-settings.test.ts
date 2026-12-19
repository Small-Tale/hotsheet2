import { describe, expect, it } from 'vitest';

import type { RemoteDeviceList } from '../remote-devices-model';
import { defined } from '../test-defined';
import { RemoteDevicesSettings } from './remote-devices-settings';

const at = (seconds: number) => `t${String(seconds)}`;
const fixture = (manager: RemoteDeviceList['manager']): RemoteDeviceList => ({
  server_id: 'synthetic-server',
  revision: 1,
  pair_ttl_seconds: 900,
  manager,
  pending: [
    { id: 'P1', label: 'Safari on iPhone', origin: 'https://h.example', created_at: 1, expires_at: 2, approved: false },
  ],
  devices: [
    {
      id: 'D1',
      label: 'Chrome on macOS',
      role: 'read_write',
      admin: true,
      local: true,
      origin: 'http://127.0.0.1:4175',
      created_at: 1,
      last_used_at: 5,
      expires_at: 9,
      renewed_at: 1,
      idle_expires_at: 30,
      renewal_requested_at: null,
      reminder_day: null,
      expired: false,
    },
    {
      id: 'D2',
      label: 'Safari on iPad',
      role: 'read_only',
      admin: false,
      local: false,
      origin: 'https://h.example',
      created_at: 1,
      last_used_at: 6,
      expires_at: 9,
      renewed_at: 1,
      idle_expires_at: 30,
      renewal_requested_at: null,
      reminder_day: null,
      expired: false,
    },
  ],
});
const render = (props: Parameters<typeof RemoteDevicesSettings>[0]) => String(RemoteDevicesSettings(props));

describe('HS2-4B0KSD device lifetime in App Settings → Devices', () => {
  it('marks expired, renewal-requested and reminder devices and offers Renew on every row', () => {
    const list = fixture({ local: true });
    list.devices = [
      { ...defined(list.devices[0]), expired: true },
      { ...defined(list.devices[1]), renewal_requested_at: 8 },
      { ...defined(list.devices[1]), id: 'D3', reminder_day: 70 },
    ];
    const markup = render({ state: 'ready', list, formatTime: at });
    expect(markup).toContain('Expired');
    expect(markup).toContain('Renewal Requested');
    expect(markup).toContain('Renew Soon');
    expect(markup.match(/data-action="renew-remote-device"/g)).toHaveLength(3);
    expect(markup).toContain('approval expired t9; renew to restore it');
    expect(markup).toContain('An approval lasts 90 days, or 30 days without use');
  });
});

describe('HS2-DXM0YN App Settings → Devices', () => {
  it('lists requests and devices with every command in each row menu', () => {
    const markup = render({ state: 'ready', list: fixture({ local: true }), formatTime: at });
    expect(markup).toContain('A pairing request expires after 15 minutes.');
    expect(markup).toContain('data-remote-pending="P1"');
    expect(markup).toContain('Request P1 · expires t2 · https://h.example');
    for (const command of [
      'Approve Read-Write',
      'Approve Read-Only',
      'Reject',
      'Make Read-Only',
      'Allow Changes',
      'Administrator',
      'Host Access',
      'Revoke',
    ])
      expect(markup, command).toContain(command);
    expect(markup).toContain('data-action="approve-remote-device"');
    expect(markup).toContain('data-role="read_write"');
    expect(markup).toContain('data-device-id="D2"');
    expect(markup).toContain('Read-write, administrator, host access · last used t5');
    expect(markup).not.toContain('Only the host or a device with host access');
    expect(markup).not.toContain('This Device');
  });

  it('HS2-KTHQE5 offers Host Access to an administrator without host access, and marks its own row', () => {
    const markup = render({ state: 'ready', list: fixture({ device_id: 'D2', local: false }), formatTime: at });
    expect(markup).toContain('Host Access');
    expect(markup).not.toContain('Only the host or a device with host access');
    expect(markup).toContain('This Device');
    expect(markup).toContain('Revoke This Device');
    // The manager's own host access no longer changes what it may do.
    expect(markup).toBe(render({ state: 'ready', list: fixture({ device_id: 'D2', local: true }), formatTime: at }));
  });

  it('distinguishes loading, empty, refused, and failed states', () => {
    const loading = render({ state: 'loading' });
    expect(loading).toContain('data-placeholder');
    expect(loading).not.toContain('No pairing requests.');

    const empty = render({ state: 'ready', list: { ...fixture({ local: true }), pending: [], devices: [] } });
    expect(empty).toContain('No pairing requests.');
    expect(empty).toContain('No paired devices.');

    const refused = render({ state: 'forbidden' });
    expect(refused).toContain('Administrator access required.');
    expect(refused).toContain('data-remote-devices-state="forbidden"');
    expect(refused).not.toContain('Pairing Requests');

    const failed = render({
      state: 'loading',
      readError: 'Could not load the device list.',
      writeError: 'The pairing request has already expired.',
    });
    expect(failed).toContain('role="alert"');
    expect(failed).toContain('Could not load the device list.');
    expect(failed).toContain('The pairing request has already expired.');
    expect(failed.match(/role="alert"/g)).toHaveLength(1);
  });

  it('keeps an approved request visible without offering a second approval', () => {
    const list = fixture({ local: true });
    list.pending = [{ ...defined(list.pending[0]), approved: true }];
    const markup = render({ state: 'ready', list, formatTime: at });
    expect(markup).toContain('Approved');
    expect(markup).toContain('waiting for https://h.example to finish pairing');
  });
});

describe('HS2-MSXYJN certificates in App Settings → Devices', () => {
  const certificate = (
    name: string,
    state: NonNullable<RemoteDeviceList['certificates']>[number]['state'],
    role: 'read_only' | 'read_write' | null,
  ) => ({
    name,
    fingerprint: name.padEnd(64, '0'),
    role,
    issued_at: 1,
    expires_at: 90,
    state,
    reminder_days_left: state === 'reminder' ? 40 : null,
    renewal_requested_at: state === 'renewal_requested' ? 50 : null,
    renewal_approved_at: state === 'awaiting_device' || state === 'export_needed' ? 60 : null,
    renewal_exported_at: null,
  });

  it('lists the host and device certificates with a badge per state and every command in each menu', () => {
    const list: RemoteDeviceList = {
      ...fixture({ local: true }),
      host_certificate: {
        fingerprint: 'h'.repeat(64),
        issued_at: 1,
        expires_at: 400,
        state: 'ok',
        reminder_days_left: null,
      },
      certificates: [
        certificate('synthetic-ok', 'ok', 'read_write'),
        certificate('synthetic-soon', 'reminder', 'read_only'),
        certificate('synthetic-asks', 'renewal_requested', null),
        certificate('synthetic-waits', 'awaiting_device', 'read_write'),
        certificate('synthetic-export', 'export_needed', null),
        certificate('synthetic-expired', 'expired', null),
      ],
    };
    const markup = render({ state: 'ready', list, formatTime: at, busy: ['certificate:synthetic-asks'] });
    expect(markup).toContain('Certificates');
    expect(markup).toContain('data-host-certificate');
    expect(markup).toContain('Host Certificate');
    for (const name of ['synthetic-ok', 'synthetic-soon', 'synthetic-asks', 'synthetic-waits', 'synthetic-export'])
      expect(markup).toContain(`data-client-certificate="${name}"`);
    for (const badge of ['Renew Soon', 'Renewal Requested', 'Waiting for Device', 'Export Needed', 'Expired'])
      expect(markup).toContain(badge);
    expect(markup).toContain('Actions for synthetic-soon');
    expect(markup).toContain('Renew Certificate');
    expect(markup).toContain('Allow Changes');
    expect(markup).toContain('Make Read-Only');
    expect(markup).toContain('data-action="renew-client-certificate"');
    expect(markup).toContain('data-action="set-client-certificate-role"');
    expect(markup).toContain('data-action="revoke-client-certificate"');
    expect(markup).toContain('data-action="renew-host-certificate"');
    expect(markup).toContain('data-certificate-name="synthetic-soon"');
  });

  // HS2-6GZ1XX: the action button of the Download Renewal entry, or undefined when the row has none.
  const downloadEntry = (markup: string) =>
    /<[^>]*data-action="download-client-certificate-renewal"[^>]*>/.exec(markup)?.[0];

  it('HS2-6GZ1XX offers Download Renewal only on an Export Needed row, and only with host access', () => {
    const withState = (state: Parameters<typeof certificate>[1], local: boolean, exported: number | null = null) =>
      render({
        state: 'ready',
        list: {
          ...fixture({ local }),
          certificates: [{ ...certificate('synthetic-tablet', state, 'read_only'), renewal_exported_at: exported }],
        },
        formatTime: at,
      });

    // Export Needed, seen on the host: the first, enabled entry, and the row says what to do.
    const host = withState('export_needed', true);
    const entry = downloadEntry(host);
    expect(entry).toContain('data-certificate-name="synthetic-tablet"');
    expect(entry).not.toMatch(/\sdisabled|aria-disabled="true"/);
    expect(host.indexOf('Download Renewal')).toBeLessThan(host.indexOf('Renew Certificate'));
    expect(host).toContain('Download Renewal once and copy it to the device');
    expect(host).toContain('data-lucide="download"');

    // The same row seen from an administrator device without host access: shown, disabled, explained.
    const remote = withState('export_needed', false);
    expect(downloadEntry(remote)).toMatch(/\sdisabled|aria-disabled="true"/);
    expect(remote).toContain('download it on the host, or run hotsheet-cli cert export synthetic-tablet there');
    expect(remote).not.toContain('Download Renewal once');

    // Once downloaded the row waits for the device and the entry is gone; every other state has none.
    const downloaded = withState('awaiting_device', true, 70);
    expect(downloadEntry(downloaded)).toBeUndefined();
    expect(downloaded).toContain('Waiting for Device');
    expect(downloaded).toContain('Renewal downloaded t70 · import it on the device · read-only');
    for (const state of ['ok', 'reminder', 'renewal_requested', 'awaiting_device', 'expired'] as const)
      expect(downloadEntry(withState(state, true)), state).toBeUndefined();

    // Renewing again brings the row, and its entry, back.
    expect(downloadEntry(withState('export_needed', true))).toBeDefined();
  });

  it('leaves the section out on a host without mTLS', () => {
    const markup = render({ state: 'ready', list: fixture({ local: true }), formatTime: at });
    expect(markup).not.toContain('Certificates');
    expect(markup).not.toContain('data-host-certificate');
  });
});
