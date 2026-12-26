import { describe, expect, it } from 'vitest';

import { HOST_CERTIFICATE_ID } from './features/remote-devices';
import type { RemoteDeviceList } from './remote-devices-model';
import {
  certificateItemId,
  deviceEnrollmentDisabledReason,
  HOST_CERTIFICATE_ITEM_ID,
  remoteDevicesItemIds,
  remoteDevicesSelected,
} from './remote-devices-selection';
import { APP_SCOPED_SETTINGS_PAGES, SELECTABLE_SETTINGS_PAGES } from './settings-selection-state';

const certificate = (name: string) => ({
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
const device = (id: string) => ({
  id,
  label: `Device ${id}`,
  role: 'read_write' as const,
  admin: false,
  local: false,
  origin: 'https://h.example',
  created_at: 1,
  last_used_at: 2,
  expires_at: 9,
  renewed_at: 1,
  idle_expires_at: 30,
  renewal_requested_at: null,
  reminder_day: null,
  expired: false,
});
const list: RemoteDeviceList = {
  server_id: 'synthetic-server',
  revision: 1,
  pair_ttl_seconds: 900,
  manager: { local: true },
  pending: [{ id: 'P1', label: 'Request', origin: 'https://h.example', created_at: 1, expires_at: 2, approved: false }],
  devices: [device('D1'), device('D2')],
  host_certificate: {
    fingerprint: 'h'.repeat(64),
    issued_at: 1,
    expires_at: 400,
    state: 'ok',
    reminder_days_left: null,
  },
  certificates: [certificate('synthetic-a')],
  enrollment_hosts: ['localhost'],
};

describe('HS2-6348BN Devices selection model', () => {
  it('lists every row id in display order, across the sections', () => {
    expect(remoteDevicesItemIds(list)).toEqual(['P1', 'D1', 'D2', HOST_CERTIFICATE_ITEM_ID, 'certificate:synthetic-a']);
    expect(remoteDevicesItemIds({ ...list, host_certificate: undefined, certificates: undefined })).toEqual([
      'P1',
      'D1',
      'D2',
    ]);
    expect(remoteDevicesItemIds(undefined)).toEqual([]);
    // The selection ids match the controller's busy marks.
    expect(HOST_CERTIFICATE_ITEM_ID).toBe(HOST_CERTIFICATE_ID);
    expect(certificateItemId('x')).toBe('certificate:x');
  });

  it('splits a selection by kind and drops ids no longer listed', () => {
    const selected = remoteDevicesSelected(list, [
      'D2',
      'gone',
      'certificate:synthetic-a',
      'P1',
      HOST_CERTIFICATE_ITEM_ID,
    ]);
    expect(selected.requests.map((request) => request.id)).toEqual(['P1']);
    expect(selected.devices.map((entry) => entry.id)).toEqual(['D2']);
    expect(selected.hostCertificate).toBe(list.host_certificate);
    expect(selected.certificates.map((entry) => entry.name)).toEqual(['synthetic-a']);
    expect(selected.count).toBe(4);
    expect(remoteDevicesSelected(undefined, ['D1']).count).toBe(0);
    expect(remoteDevicesSelected({ ...list, host_certificate: undefined }, [HOST_CERTIFICATE_ITEM_ID]).count).toBe(0);
  });

  it('keeps Devices selectable once for the app', () => {
    expect(SELECTABLE_SETTINGS_PAGES.devices).toBe('Devices');
    expect(APP_SCOPED_SETTINGS_PAGES.has('devices')).toBe(true);
  });

  it('explains why the "+ Device…" pill is disabled', () => {
    expect(deviceEnrollmentDisabledReason(list, false)).toBeUndefined();
    expect(deviceEnrollmentDisabledReason(list, true)).toBe('An enrollment is starting.');
    expect(deviceEnrollmentDisabledReason(undefined, false)).toBe('The device list is loading.');
    expect(deviceEnrollmentDisabledReason(undefined, false, true)).toBe('Adding a device needs administrator access.');
    expect(deviceEnrollmentDisabledReason({ ...list, manager: { local: false } }, false)).toMatch(/host access/);
    expect(deviceEnrollmentDisabledReason({ ...list, enrollment_hosts: [] }, false)).toMatch(/mTLS/);
    expect(deviceEnrollmentDisabledReason({ ...list, enrollment_hosts: undefined }, false)).toMatch(/mTLS/);
  });
});
