import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { RemoteDevices } from '../features/remote-devices';
import { REMOTE_DEVICES_SETTINGS_PAGE } from '../remote-devices-selection';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import {
  certificateNamesOf,
  remoteDeviceIdsOf,
  wireRemoteDevicesSettings,
} from './remote-devices-settings-interactions';
import { wireSettingsSelection } from './settings-selection-interactions';

const PAGE = REMOTE_DEVICES_SETTINGS_PAGE;
let root: HTMLElement;
beforeEach(() => {
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  document.body.replaceChildren();
});

function controller() {
  const calls: unknown[][] = [];
  const record =
    (name: string) =>
    (...args: unknown[]) => {
      calls.push([name, ...args]);
      return Promise.resolve(true);
    };
  const devices = {
    list: {
      value: {
        devices: [{ id: 'D1', admin: false, local: true }],
      },
    },
    approve: record('approve'),
    approveMany: record('approveMany'),
    reject: record('reject'),
    rejectMany: record('rejectMany'),
    update: record('update'),
    renew: record('renew'),
    renewMany: record('renewMany'),
    revoke: record('revoke'),
    revokeMany: record('revokeMany'),
    renewCertificate: record('renewCertificate'),
    renewCertificates: record('renewCertificates'),
    revokeCertificate: record('revokeCertificate'),
    revokeCertificates: record('revokeCertificates'),
    setCertificateRole: record('setCertificateRole'),
    openRenewalDownload: record('openRenewalDownload'),
    renewHostCertificate: record('renewHostCertificate'),
    openEnrollment: record('openEnrollment'),
  } as unknown as RemoteDevices;
  return { devices, calls };
}

const entry = (action: string, attributes: string) =>
  `<button type="button" data-action="${action}" ${attributes}>${action}</button>`;

describe('HS2-6348BN App Settings → Devices interactions', () => {
  it('runs a one-row entry as the single command and a several-row entry as the batch', () => {
    const { devices, calls } = controller();
    const dispose = wireRemoteDevicesSettings(root, devices);
    root.innerHTML = [
      entry('approve-remote-device', `data-device-ids='["P1"]' data-role="read_write"`),
      entry('approve-remote-device', `data-device-ids='["P1","P2"]' data-role="read_only"`),
      entry('approve-remote-device', `data-device-ids='["P1"]'`),
      entry('reject-remote-device', `data-device-ids='["P1"]'`),
      entry('reject-remote-device', `data-device-ids='["P1","P2"]'`),
      entry('renew-remote-device', `data-device-ids='["D1"]'`),
      entry('renew-remote-device', `data-device-ids='["D1","D2"]'`),
      entry('revoke-remote-device', `data-device-ids='["D1"]'`),
      entry('revoke-remote-device', `data-device-ids='["D1","D2"]'`),
      entry('set-remote-device-role', `data-device-ids='["D1"]' data-role="read_only"`),
      entry('set-remote-device-role', `data-device-ids='["D1","D2"]' data-role="read_only"`),
      entry('toggle-remote-device-admin', `data-device-ids='["D1"]'`),
      entry('toggle-remote-device-host-access', `data-device-ids='["D1"]'`),
      entry('renew-client-certificate', `data-certificate-names='["a"]'`),
      entry('renew-client-certificate', `data-certificate-names='["a","b"]'`),
      entry('revoke-client-certificate', `data-certificate-names='["a"]'`),
      entry('revoke-client-certificate', `data-certificate-names='["a","b"]'`),
      entry('set-client-certificate-role', `data-certificate-names='["a"]' data-role="read_write"`),
      entry('download-client-certificate-renewal', `data-certificate-names='["a"]'`),
      entry('renew-host-certificate', ''),
      entry('open-device-enrollment', ''),
      entry('revoke-remote-device', `data-device-ids='not json'`),
    ].join('');
    for (const button of root.querySelectorAll('button')) button.click();
    expect(calls).toEqual([
      ['approve', 'P1', 'read_write'],
      ['approveMany', ['P1', 'P2'], 'read_only'],
      ['reject', 'P1'],
      ['rejectMany', ['P1', 'P2']],
      ['renew', 'D1'],
      ['renewMany', ['D1', 'D2']],
      ['revoke', 'D1'],
      ['revokeMany', ['D1', 'D2']],
      ['update', 'D1', { role: 'read_only' }],
      ['update', 'D1', { admin: true }],
      ['update', 'D1', { local: false }],
      ['renewCertificate', 'a'],
      ['renewCertificates', ['a', 'b']],
      ['revokeCertificate', 'a'],
      ['revokeCertificates', ['a', 'b']],
      ['setCertificateRole', 'a', 'read_write'],
      ['openRenewalDownload', 'a'],
      ['renewHostCertificate'],
      ['openEnrollment'],
    ]);
    dispose();
    root.querySelector('button')?.click();
    expect(calls).toHaveLength(19);
  });

  it('reads only non-empty string ids from an entry', () => {
    const button = document.createElement('button');
    button.dataset.deviceIds = JSON.stringify(['a', 3, '', 'b']);
    button.dataset.certificateNames = '{"a":1}';
    expect(remoteDeviceIdsOf(button)).toEqual(['a', 'b']);
    expect(certificateNamesOf(button)).toEqual([]);
  });

  it('selects across the sections and opens the selection menu through the shared settings selection', () => {
    let selection: SettingsSelection = EMPTY_SETTINGS_SELECTION;
    const opened: string[] = [];
    const ids = ['P1', 'D1', 'host-certificate', 'certificate:a'];
    const dispose = wireSettingsSelection(root, {
      items: () => ids,
      selection: () => selection,
      select: (_page, next) => {
        selection = next;
      },
      openMenu: (page) => opened.push(page),
      currentPage: () => PAGE,
    });
    root.innerHTML = ids
      .map(
        (id) =>
          `<div data-settings-selectable="true" data-settings-page="${PAGE}" data-settings-item-id="${id}"><button type="button" data-action="select-settings-item">${id}</button></div>`,
      )
      .join('');
    const button = (id: string) => root.querySelector<HTMLElement>(`[data-settings-item-id="${id}"] button`)!;
    button('P1').click();
    button('certificate:a').dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }));
    expect(selection.ids).toEqual(ids);
    button('D1').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect(selection.ids).toEqual(ids);
    expect(opened).toEqual([PAGE]);
    dispose();
  });
});
