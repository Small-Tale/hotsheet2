import type {
  ClientCertificate,
  HostCertificate,
  RemoteDevice,
  RemoteDeviceList,
  RemotePendingDevice,
} from './remote-devices-model';

/** The settings page id App Settings › Devices' selection is kept under (HS2-6348BN). */
export const REMOTE_DEVICES_SETTINGS_PAGE = 'devices';

/** The host certificate row's selection id, matching its busy mark. */
export const HOST_CERTIFICATE_ITEM_ID = 'host-certificate';

/** A device certificate row's selection id, matching its busy mark (HS2-MSXYJN). */
export const certificateItemId = (name: string): string => `certificate:${name}`;

/**
 * App Settings › Devices' selectable ids in display order (HS2-6348BN): pairing requests, paired devices,
 * the host certificate, then device certificates. A Shift range runs across the sections in this order.
 */
export function remoteDevicesItemIds(list: RemoteDeviceList | undefined): readonly string[] {
  if (!list) return [];
  return [
    ...list.pending.map((request) => request.id),
    ...list.devices.map((device) => device.id),
    ...(list.host_certificate ? [HOST_CERTIFICATE_ITEM_ID] : []),
    ...(list.certificates ?? []).map((certificate) => certificateItemId(certificate.name)),
  ];
}

/** The selected rows of each kind, in display order. */
export interface RemoteDevicesSelected {
  readonly requests: readonly RemotePendingDevice[];
  readonly devices: readonly RemoteDevice[];
  readonly hostCertificate?: HostCertificate;
  readonly certificates: readonly ClientCertificate[];
  /** Every selected row, of any kind. */
  readonly count: number;
}

/** Split the selected ids into the rows they name; ids no longer listed drop out. */
export function remoteDevicesSelected(
  list: RemoteDeviceList | undefined,
  ids: readonly string[],
): RemoteDevicesSelected {
  const chosen = new Set(ids),
    requests = (list?.pending ?? []).filter((request) => chosen.has(request.id)),
    devices = (list?.devices ?? []).filter((device) => chosen.has(device.id)),
    hostCertificate = chosen.has(HOST_CERTIFICATE_ITEM_ID) ? list?.host_certificate : undefined,
    certificates = (list?.certificates ?? []).filter((certificate) => chosen.has(certificateItemId(certificate.name)));
  return {
    requests,
    devices,
    ...(hostCertificate ? { hostCertificate } : {}),
    certificates,
    count: requests.length + devices.length + certificates.length + (hostCertificate ? 1 : 0),
  };
}

/**
 * Why the toolbar's "+ Device…" pill is disabled (HS2-6348BN), or undefined when it may open Add Device.
 * Enrolling needs this session's Host Access and a host serving certificates (HS2-KQ8NEP).
 */
export function deviceEnrollmentDisabledReason(
  list: RemoteDeviceList | undefined,
  starting: boolean,
  forbidden = false,
): string | undefined {
  if (forbidden) return 'Adding a device needs administrator access.';
  if (!list) return 'The device list is loading.';
  if (!list.manager.local) return 'Adding a device needs host access on this computer.';
  if (!list.enrollment_hosts?.length) return 'Adding a device needs Hot Sheet to serve client certificates (mTLS).';
  if (starting) return 'An enrollment is starting.';
  return undefined;
}
