import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { Ban, Check, Download, Eye, House, Pencil, RefreshCw, ShieldCheck, X } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS } from '../interaction-attrs/notifications-and-links';
import type { ClientCertificate, RemoteDevice, RemotePendingDevice } from '../remote-devices-model';
import type { RemoteDevicesSelected } from '../remote-devices-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

const ids = (values: readonly string[]) => JSON.stringify(values);
const plural = (count: number, one: string, many: string) => `${String(count)} ${count === 1 ? one : many}`;
const divider = { kind: 'divider' as const };
const dangerIcon = (icon: typeof Ban, name: string) => (
  <LucideIcon icon={icon} name={name} color={uiColor('danger-on-quiet')} />
);

/** One pairing request's commands, as its row "…" held them (HS2-DXM0YN). */
function requestItems(request: RemotePendingDevice): PopupMenuEntry[] {
  const attributes = { 'data-device-ids': ids([request.id]) };
  return [
    {
      label: 'Approve Read-Write',
      action: ACTIONS.approveRemoteDevice.value,
      icon: <LucideIcon icon={Check} name="check" />,
      attributes: { ...attributes, 'data-role': 'read_write' },
      disabled: request.approved,
    },
    {
      label: 'Approve Read-Only',
      action: ACTIONS.approveRemoteDevice.value,
      icon: <LucideIcon icon={Eye} name="eye" />,
      attributes: { ...attributes, 'data-role': 'read_only' },
      disabled: request.approved,
    },
    divider,
    {
      label: 'Reject',
      action: ACTIONS.rejectRemoteDevice.value,
      tone: 'danger',
      icon: dangerIcon(X, 'x'),
      attributes,
    },
  ];
}

/** One paired device's commands (HS2-DXM0YN, HS2-4B0KSD, HS2-KTHQE5). */
function deviceItems(device: RemoteDevice, self: boolean): PopupMenuEntry[] {
  const attributes = { 'data-device-ids': ids([device.id]) },
    writable = device.role === 'read_write';
  return [
    {
      label: 'Renew',
      action: ACTIONS.renewRemoteDevice.value,
      icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
      attributes,
    },
    divider,
    {
      label: writable ? 'Make Read-Only' : 'Allow Changes',
      action: ACTIONS.setRemoteDeviceRole.value,
      icon: writable ? <LucideIcon icon={Eye} name="eye" /> : <LucideIcon icon={Pencil} name="pencil" />,
      attributes: { ...attributes, 'data-role': writable ? 'read_only' : 'read_write' },
    },
    {
      label: 'Administrator',
      action: ACTIONS.toggleRemoteDeviceAdmin.value,
      icon: <LucideIcon icon={ShieldCheck} name="shield-check" />,
      checked: device.admin,
      attributes,
    },
    {
      label: 'Host Access',
      action: ACTIONS.toggleRemoteDeviceHostAccess.value,
      icon: <LucideIcon icon={House} name="house" />,
      checked: device.local,
      attributes,
    },
    divider,
    {
      label: self ? 'Revoke This Device' : 'Revoke',
      action: ACTIONS.revokeRemoteDevice.value,
      tone: 'danger',
      icon: dangerIcon(Ban, 'ban'),
      attributes,
    },
  ];
}

/** One device certificate's commands (HS2-MSXYJN, HS2-6GZ1XX). */
function certificateItems(certificate: ClientCertificate, local: boolean): PopupMenuEntry[] {
  const attributes = { 'data-certificate-names': ids([certificate.name]) },
    writable = certificate.role !== 'read_only' && certificate.role !== 'deny';
  // HS2-6GZ1XX: only an Export Needed row offers its renewal, once; a manager without host access sees it
  // disabled, and the row says why.
  const download: PopupMenuEntry[] =
    certificate.state === 'export_needed'
      ? [
          {
            label: 'Download Renewal…',
            action: ACTIONS.downloadClientCertificateRenewal.value,
            icon: <LucideIcon icon={Download} name="download" />,
            attributes,
            disabled: !local,
          },
          divider,
        ]
      : [];
  return [
    ...download,
    {
      label: 'Renew Certificate',
      action: ACTIONS.renewClientCertificate.value,
      icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
      attributes,
    },
    divider,
    {
      label: writable ? 'Make Read-Only' : 'Allow Changes',
      action: ACTIONS.setClientCertificateRole.value,
      icon: writable ? <LucideIcon icon={Eye} name="eye" /> : <LucideIcon icon={Pencil} name="pencil" />,
      attributes: { ...attributes, 'data-role': writable ? 'read_only' : 'read_write' },
    },
    divider,
    {
      label: 'Revoke',
      action: ACTIONS.revokeClientCertificate.value,
      tone: 'danger',
      icon: dangerIcon(Ban, 'ban'),
      attributes,
    },
  ];
}

const hostCertificateItem: PopupMenuItem = {
  label: 'Renew Host Certificate',
  action: ACTIONS.renewHostCertificate.value,
  icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
};

/**
 * Several selected rows (HS2-6348BN): each kind present gets its batch verbs, one group per kind. Role,
 * grant toggles and Download Renewal… change one row at a time, so they stay in the one-row menu.
 */
function batchItems(selected: RemoteDevicesSelected): PopupMenuEntry[] {
  const groups: PopupMenuEntry[][] = [];
  const { requests, devices, certificates, hostCertificate } = selected;
  if (requests.length > 0) {
    const waiting = requests.filter((request) => !request.approved).map((request) => request.id),
      attributes = { 'data-device-ids': ids(waiting) },
      // Approval acts on the waiting requests only; with none it stays, disabled, without a count.
      approve = waiting.length === 0 ? 'Approve Requests' : `Approve ${plural(waiting.length, 'Request', 'Requests')}`;
    groups.push([
      {
        label: `${approve} Read-Write`,
        action: ACTIONS.approveRemoteDevice.value,
        icon: <LucideIcon icon={Check} name="check" />,
        attributes: { ...attributes, 'data-role': 'read_write' },
        disabled: waiting.length === 0,
      },
      {
        label: `${approve} Read-Only`,
        action: ACTIONS.approveRemoteDevice.value,
        icon: <LucideIcon icon={Eye} name="eye" />,
        attributes: { ...attributes, 'data-role': 'read_only' },
        disabled: waiting.length === 0,
      },
      {
        label: `Reject ${plural(requests.length, 'Request', 'Requests')}`,
        action: ACTIONS.rejectRemoteDevice.value,
        tone: 'danger',
        icon: dangerIcon(X, 'x'),
        attributes: { 'data-device-ids': ids(requests.map((request) => request.id)) },
      },
    ]);
  }
  if (devices.length > 0) {
    const attributes = { 'data-device-ids': ids(devices.map((device) => device.id)) };
    groups.push([
      {
        label: `Renew ${plural(devices.length, 'Device', 'Devices')}`,
        action: ACTIONS.renewRemoteDevice.value,
        icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
        attributes,
      },
      {
        label: `Revoke ${plural(devices.length, 'Device', 'Devices')}`,
        action: ACTIONS.revokeRemoteDevice.value,
        tone: 'danger',
        icon: dangerIcon(Ban, 'ban'),
        attributes,
      },
    ]);
  }
  if (hostCertificate) groups.push([hostCertificateItem]);
  if (certificates.length > 0) {
    const attributes = { 'data-certificate-names': ids(certificates.map((certificate) => certificate.name)) };
    groups.push([
      {
        label: `Renew ${plural(certificates.length, 'Certificate', 'Certificates')}`,
        action: ACTIONS.renewClientCertificate.value,
        icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
        attributes,
      },
      {
        label: `Revoke ${plural(certificates.length, 'Certificate', 'Certificates')}`,
        action: ACTIONS.revokeClientCertificate.value,
        tone: 'danger',
        icon: dangerIcon(Ban, 'ban'),
        attributes,
      },
    ]);
  }
  return groups.flatMap((group, index) => (index === 0 ? group : [divider, ...group]));
}

/** The menu's accessible name: the one row's name, or the count. */
function menuLabel(selected: RemoteDevicesSelected): string {
  if (selected.count > 1) return `Actions for ${String(selected.count)} Selected Devices`;
  const [request] = selected.requests,
    [device] = selected.devices,
    [certificate] = selected.certificates;
  const name = request?.label ?? device?.label ?? certificate?.name ?? 'Host Certificate';
  return `Actions for ${name}`;
}

/**
 * The Devices selection menu (HS2-6348BN), opened by right-click, the keyboard menu key, or the workspace
 * toolbar's "…". One row gets the commands its row "…" used to hold; several get batch verbs per kind.
 */
export function RemoteDevicesSettingsMenu({
  x,
  y,
  selected,
  selfId,
  local,
}: {
  x: number;
  y: number;
  selected: RemoteDevicesSelected;
  /** This session's own device id, so its row offers Revoke This Device. */
  selfId?: string;
  /** This session has Host Access (Download Renewal… needs it). */
  local: boolean;
}) {
  const [request] = selected.requests,
    [device] = selected.devices,
    [certificate] = selected.certificates;
  const items =
    selected.count > 1
      ? batchItems(selected)
      : request
        ? requestItems(request)
        : device
          ? deviceItems(device, device.id === selfId)
          : certificate
            ? certificateItems(certificate, local)
            : [{ ...hostCertificateItem, label: 'Renew Certificate' }];
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={menuLabel(selected)}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-remote-devices-menu': '' }}
      items={items}
    />
  );
}
