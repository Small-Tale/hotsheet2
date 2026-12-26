import { describe, expect, it } from 'vitest';

import type { RemoteDeviceList } from '../remote-devices-model';
import { defined } from '../test-defined';
import { RemoteDevicesSettings } from './remote-devices-settings';
import { TicketViewAction } from './ticket-view-action';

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
/** HS2-6348BN: the page with `ids` selected and its selection menu open, as right-click leaves it. */
const withMenu = (props: Parameters<typeof RemoteDevicesSettings>[0], ids: readonly string[]) =>
  render({ ...props, selectedIds: ids, menu: { x: 0, y: 0 } });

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
    // HS2-6348BN: Renew sits in each device's selection menu, not on the row.
    expect(markup).not.toContain('data-action="renew-remote-device"');
    for (const id of ['D1', 'D2', 'D3'])
      expect(
        withMenu({ state: 'ready', list, formatTime: at }, [id]).match(/data-action="renew-remote-device"/g),
        id,
      ).toHaveLength(1);
    expect(markup).toContain('approval expired t9; renew to restore it');
    expect(markup).toContain('An approval lasts 90 days, or 30 days without use');
  });
});

describe('HS2-DXM0YN App Settings → Devices', () => {
  it('lists requests and devices with every command in each row’s selection menu', () => {
    const props = { state: 'ready' as const, list: fixture({ local: true }), formatTime: at };
    const markup = render(props);
    expect(markup).toContain('A pairing request expires after 15 minutes.');
    expect(markup).toContain('data-remote-pending="P1"');
    expect(markup).toContain('Request P1 · expires t2 · https://h.example');
    const request = withMenu(props, ['P1']),
      writable = withMenu(props, ['D1']),
      readOnly = withMenu(props, ['D2']);
    for (const command of ['Approve Read-Write', 'Approve Read-Only', 'Reject'])
      expect(request, command).toContain(command);
    for (const command of ['Make Read-Only', 'Administrator', 'Host Access', 'Revoke'])
      expect(writable, command).toContain(command);
    expect(readOnly).toContain('Allow Changes');
    expect(request).toContain('data-action="approve-remote-device"');
    expect(request).toContain('data-role="read_write"');
    expect(readOnly).toContain('data-device-ids="[&quot;D2&quot;]"');
    expect(markup).toContain('Read-write, administrator, host access · last used t5');
    expect(markup).not.toContain('Only the host or a device with host access');
    expect(markup).not.toContain('This Device');
  });

  it('HS2-KTHQE5 offers Host Access to an administrator without host access, and marks its own row', () => {
    const markup = withMenu({ state: 'ready', list: fixture({ device_id: 'D2', local: false }), formatTime: at }, [
      'D2',
    ]);
    expect(markup).toContain('Host Access');
    expect(markup).not.toContain('Only the host or a device with host access');
    expect(markup).toContain('This Device');
    expect(markup).toContain('Revoke This Device');
    // The manager's own host access no longer changes what it may do.
    expect(markup).toBe(
      withMenu({ state: 'ready', list: fixture({ device_id: 'D2', local: true }), formatTime: at }, ['D2']),
    );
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
    const props = { state: 'ready' as const, list, formatTime: at, busy: ['certificate:synthetic-asks'] };
    const markup = render(props);
    expect(markup).toContain('Certificates');
    expect(markup).toContain('data-host-certificate');
    expect(markup).toContain('Host Certificate');
    for (const name of ['synthetic-ok', 'synthetic-soon', 'synthetic-asks', 'synthetic-waits', 'synthetic-export'])
      expect(markup).toContain(`data-client-certificate="${name}"`);
    for (const badge of ['Renew Soon', 'Renewal Requested', 'Waiting for Device', 'Export Needed', 'Expired'])
      expect(markup).toContain(badge);
    const soon = withMenu(props, ['certificate:synthetic-soon']),
      ok = withMenu(props, ['certificate:synthetic-ok']),
      hostMenu = withMenu(props, ['host-certificate']);
    expect(soon).toContain('Actions for synthetic-soon');
    expect(soon).toContain('Renew Certificate');
    expect(soon).toContain('Allow Changes');
    expect(ok).toContain('Make Read-Only');
    expect(soon).toContain('data-action="renew-client-certificate"');
    expect(soon).toContain('data-action="set-client-certificate-role"');
    expect(soon).toContain('data-action="revoke-client-certificate"');
    expect(soon).toContain('data-certificate-names="[&quot;synthetic-soon&quot;]"');
    expect(hostMenu).toContain('Actions for Host Certificate');
    expect(hostMenu).toContain('data-action="renew-host-certificate"');
    expect(markup).not.toContain('data-action="renew-host-certificate"');
  });

  // HS2-6GZ1XX: the action button of the Download Renewal entry, or undefined when the row has none.
  const downloadEntry = (markup: string) =>
    /<[^>]*data-action="download-client-certificate-renewal"[^>]*>/.exec(markup)?.[0];

  it('HS2-6GZ1XX offers Download Renewal only on an Export Needed row, and only with host access', () => {
    const withState = (state: Parameters<typeof certificate>[1], local: boolean, exported: number | null = null) =>
      withMenu(
        {
          state: 'ready',
          list: {
            ...fixture({ local }),
            certificates: [{ ...certificate('synthetic-tablet', state, 'read_only'), renewal_exported_at: exported }],
          },
          formatTime: at,
        },
        ['certificate:synthetic-tablet'],
      );

    // Export Needed, seen on the host: the first, enabled entry, and the row says what to do.
    const host = withState('export_needed', true);
    const entry = downloadEntry(host);
    expect(entry).toContain('data-certificate-names="[&quot;synthetic-tablet&quot;]"');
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

  it('HS2-KQ8NEP Download Renewal… opens the format choice, then shows a .p12 passphrase once', () => {
    const list = {
      ...fixture({ local: true }),
      certificates: [certificate('synthetic-tablet', 'export_needed', null)],
    };
    const dialog = (markup: string) => /<dialog[^>]*renewal-download-dialog[\s\S]*<\/dialog>/.exec(markup)?.[0];

    // The row's entry is a command that opens a dialog, so it ends with an ellipsis.
    const closed = withMenu({ state: 'ready', list, formatTime: at }, ['certificate:synthetic-tablet']);
    expect(closed).toContain('Download Renewal…');
    expect(dialog(closed)).toBeUndefined();

    const choosing = defined(
      dialog(render({ state: 'ready', list, renewalDownload: { name: 'synthetic-tablet', format: 'bundle' } })),
    );
    expect(choosing).toContain('data-controlled-open="true"');
    expect(choosing).toContain('data-certificate-name="synthetic-tablet"');
    expect(choosing).toContain('data-renewal-download-state="choosing"');
    expect(choosing).toContain('Pairing Bundle (.json)');
    expect(choosing).toContain('Certificate Package (.p12)');
    expect(choosing).toMatch(/value="bundle"[^>]*checked|checked[^>]*value="bundle"/);
    expect(choosing).not.toMatch(/value="p12"[^>]*checked|checked[^>]*value="p12"/);
    expect(choosing).toContain('data-action="choose-renewal-download-format"');
    // Cancel leads, Download trails.
    expect(choosing.indexOf('data-action="close-renewal-download"')).toBeLessThan(
      choosing.indexOf('data-action="confirm-renewal-download"'),
    );
    expect(choosing).not.toContain('data-renewal-passphrase');
    expect(choosing).not.toContain('role="alert"');

    const p12 = defined(
      dialog(
        render({
          state: 'ready',
          list,
          busy: ['certificate:synthetic-tablet'],
          writeError: 'this renewal was already downloaded; choose Renew Certificate',
          renewalDownload: { name: 'synthetic-tablet', format: 'p12' },
        }),
      ),
    );
    expect(p12).toMatch(/value="p12"[^>]*checked|checked[^>]*value="p12"/);
    // Busy: the download cannot be pressed again; a refusal shows inside the dialog.
    expect(/<button[^>]*data-action="confirm-renewal-download"[^>]*>/.exec(p12)?.[0]).toMatch(/\sdisabled/);
    expect(p12).toContain('role="alert"');
    expect(p12).toContain('this renewal was already downloaded; choose Renew Certificate');

    const downloaded = defined(
      dialog(
        render({
          state: 'ready',
          list,
          renewalDownload: {
            name: 'synthetic-tablet',
            format: 'p12',
            downloaded: { fileName: 'synthetic-tablet-renewal.p12', passphrase: 'aaaa-bbbb-cccc-dddd-eeee-ffff' },
          },
        }),
      ),
    );
    expect(downloaded).toContain('data-renewal-download-state="downloaded"');
    expect(downloaded).toContain('Downloaded synthetic-tablet-renewal.p12');
    expect(downloaded).toContain('is not saved');
    expect(downloaded).toMatch(
      /<input[^>]*value="aaaa-bbbb-cccc-dddd-eeee-ffff"[^>]*readonly|readonly[^>]*value="aaaa-bbbb/,
    );
    expect(downloaded).not.toContain('data-action="choose-renewal-download-format"');
    expect(downloaded).not.toContain('data-action="confirm-renewal-download"');
    // Copy Passphrase leads, Done trails.
    expect(downloaded.indexOf('data-action="copy-renewal-passphrase"')).toBeLessThan(
      downloaded.indexOf('data-action="close-renewal-download"'),
    );
    expect(downloaded).toContain('data-lucide="copy"');
  });

  it('leaves the section out on a host without mTLS', () => {
    const markup = render({ state: 'ready', list: fixture({ local: true }), formatTime: at });
    expect(markup).not.toContain('Certificates');
    expect(markup).not.toContain('data-host-certificate');
  });
});

describe('HS2-KQ8NEP initial device enrollment in Devices', () => {
  const hosts = ['localhost', '127.0.0.1'];
  const list = { ...fixture({ local: true }), enrollment_hosts: hosts, certificates: [] };
  const draft = { name: 'synthetic-phone', role: 'read_only' as const, host: '127.0.0.1' };
  const view = { ...draft, id: '01ARZ3NDEKTSV4RRFFQ69G5FAV', expires_at: 600, phase: 'ready' as const };
  it('HS2-6348BN leaves Add Device to the workspace toolbar pill', () => {
    // The Certificates header no longer carries the action; `deviceEnrollmentDisabledReason` gates the pill.
    expect(render({ state: 'ready', list })).not.toContain('Add Device…');
    expect(render({ state: 'ready', list })).not.toContain('data-action="open-device-enrollment"');
    const active = render({ state: 'ready', list: { ...list, enrollment: { ...view, phase: 'ready' } } });
    expect(active).toContain('Enrollment Active');
  });
  it('HS2-6348BN renders the toolbar pill, enabled or disabled with its reason', () => {
    const pill = (action: Parameters<typeof TicketViewAction>[0]['action']) =>
      /<[^>]*data-action="open-device-enrollment"[^>]*>/.exec(String(TicketViewAction({ action })))?.[0] ?? '';
    const enabled = pill({ kind: 'add-device' });
    expect(enabled).not.toMatch(/\sdisabled/);
    expect(String(TicketViewAction({ action: { kind: 'add-device' } }))).toContain('Add Device…');
    expect(String(TicketViewAction({ action: { kind: 'add-device', size: 'compact' } }))).toContain('Device…');
    const disabled = pill({ kind: 'add-device', disabledReason: 'Adding a device needs administrator access.' });
    expect(disabled).toMatch(/\sdisabled/);
    expect(String(TicketViewAction({ action: { kind: 'add-device', disabledReason: 'Why not.' } }))).toContain(
      'title="Why not."',
    );
  });
  it('renders the form, one-time QR, passphrase after redemption and no secret after expiry', () => {
    const form = render({ state: 'ready', list, enrollment: { draft } });
    expect(form).toContain('Device Name');
    expect(form).toContain('Read-Only');
    expect(form).toContain('Host Address');
    const ready = render({
      state: 'ready',
      list,
      enrollment: {
        draft,
        view,
        url: 'https://synthetic.invalid',
        passphrase: 'demo-only',
        caFingerprint: 'a'.repeat(64),
      },
    });
    expect(ready).toContain('wa-qr-code');
    expect(ready).toContain('Copy Link');
    expect(ready).toContain('Copy Passphrase');
    const complete = render({
      state: 'ready',
      list,
      enrollment: { draft, view: { ...view, phase: 'downloaded' }, passphrase: 'demo-only' },
    });
    expect(complete).not.toContain('wa-qr-code');
    expect(complete).toContain('demo-only');
    const expired = render({ state: 'ready', list, enrollment: { draft, view: { ...view, phase: 'expired' } } });
    expect(expired).toContain('The enrollment link expired.');
    expect(expired).not.toContain('demo-only');
  });
});

describe('HS2-6348BN selectable Devices rows', () => {
  const certificateOf = (name: string) => ({
    name,
    fingerprint: name.padEnd(64, '0'),
    role: 'read_write' as const,
    issued_at: 1,
    expires_at: 90,
    state: 'ok' as const,
    reminder_days_left: null,
    renewal_requested_at: null,
    renewal_approved_at: null,
    renewal_exported_at: null,
  });
  const list: RemoteDeviceList = {
    ...fixture({ local: true, device_id: 'D1' }),
    host_certificate: {
      fingerprint: 'h'.repeat(64),
      issued_at: 1,
      expires_at: 400,
      state: 'ok',
      reminder_days_left: null,
    },
    certificates: [certificateOf('synthetic-a'), certificateOf('synthetic-b')],
  };
  const props = { state: 'ready' as const, list, formatTime: at };

  it('renders every row as a selectable settings item without its own "…"', () => {
    const markup = render({ ...props, selectedIds: ['D2', 'certificate:synthetic-b'] });
    for (const id of ['P1', 'D1', 'D2', 'host-certificate', 'certificate:synthetic-a', 'certificate:synthetic-b'])
      expect(markup, id).toContain(`data-settings-item-id="${id}"`);
    expect(markup.match(/data-settings-page="devices"/g)).toHaveLength(6);
    expect(markup.match(/data-action="select-settings-item"/g)).toHaveLength(6);
    expect(markup.match(/aria-pressed="true"/g)).toHaveLength(2);
    expect(markup).not.toMatch(/aria-label="Actions for /);
    expect(markup).not.toContain('data-remote-devices-menu');
  });

  it('opens one menu for several rows with batch verbs per kind', () => {
    const markup = withMenu(props, [
      'P1',
      'D1',
      'D2',
      'host-certificate',
      'certificate:synthetic-a',
      'certificate:synthetic-b',
    ]);
    expect(markup).toContain('Actions for 6 Selected Devices');
    for (const verb of [
      'Approve 1 Request Read-Write',
      'Approve 1 Request Read-Only',
      'Reject 1 Request',
      'Renew 2 Devices',
      'Revoke 2 Devices',
      'Renew Host Certificate',
      'Renew 2 Certificates',
      'Revoke 2 Certificates',
    ])
      expect(markup, verb).toContain(verb);
    // One-row commands stay out of the batch.
    for (const single of ['Administrator', 'Host Access', 'Make Read-Only', 'Download Renewal'])
      expect(markup, single).not.toContain(single);
    expect(markup).toContain('data-device-ids="[&quot;D1&quot;,&quot;D2&quot;]"');
    expect(markup).toContain('data-certificate-names="[&quot;synthetic-a&quot;,&quot;synthetic-b&quot;]"');
  });

  it('disables batch approval when every selected request is already approved', () => {
    const request = { ...defined(list.pending[0]), approved: true };
    const menu = withMenu({ ...props, list: { ...list, pending: [request, { ...request, id: 'P2' }] } }, ['P1', 'P2']);
    const approve = /<[^>]*data-action="approve-remote-device"[^>]*>/.exec(menu)?.[0];
    expect(approve).toMatch(/\sdisabled|aria-disabled="true"/);
    expect(menu).toContain('Approve Requests Read-Write');
    expect(menu).toContain('Reject 2 Requests');
  });

  it('opens no menu when the selection names no listed row', () => {
    expect(withMenu(props, ['gone'])).not.toContain('data-remote-devices-menu');
  });
});
