import { Badge } from '@kerfjs/ui/badge';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Text } from '@kerfjs/ui/text';
import { Clock, KeyRound, MonitorSmartphone, Server, ShieldCheck } from 'lucide';

import type { ContextMenuPosition } from '../context-menu-position';
import {
  DEVICE_ENROLLMENT_ID,
  type EnrollmentDialog,
  HOST_CERTIFICATE_ID,
  type RemoteDevicesState,
  type RenewalDownloadDialog,
  type RenewalDownloadFormat,
} from '../features/remote-devices';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import {
  type CertificateState,
  certificateSummary,
  type ClientCertificate,
  deviceTime,
  type HostCertificate,
  hostCertificateSummary,
  pendingDeviceSummary,
  type RemoteDevice,
  remoteDeviceLifetimeState,
  type RemoteDeviceList,
  remoteDeviceSummary,
} from '../remote-devices-model';
import { certificateItemId, REMOTE_DEVICES_SETTINGS_PAGE, remoteDevicesSelected } from '../remote-devices-selection';
import { CertificatePackageDialog } from './certificate-package-dialog';
import { DeviceEnrollmentDialog } from './device-enrollment-dialog';
import { RemoteDevicesSettingsMenu } from './remote-devices-settings-menu';
import { SettingsItemList } from './settings-item-list';

export interface RemoteDevicesSettingsProps {
  state?: RemoteDevicesState;
  /** The host's answer; absent while loading or when refused. */
  list?: RemoteDeviceList;
  /** The latest list read failure, cleared by a successful read. */
  readError?: string;
  /** The latest device action refusal, cleared when another action starts. */
  writeError?: string;
  /** Devices and requests with a change in flight. */
  busy?: readonly string[];
  /** Formats a Unix time in seconds; the catalog passes a fixed clock. */
  formatTime?: (seconds: number) => string;
  /** HS2-KQ8NEP: the open Download Renewal… dialog, with a `.p12` passphrase once downloaded. */
  renewalDownload?: RenewalDownloadDialog;
  enrollment?: EnrollmentDialog;
  /** The selected rows' ids (HS2-6348BN). */
  selectedIds?: readonly string[];
  /** The open selection menu's anchor; absent while it is closed. */
  menu?: ContextMenuPosition;
}

const ACTIONS = NOTIFICATIONS_AND_LINKS_ACTIONS;

/** A paired device row's status (HS2-4B0KSD): this device, then its lifetime state. */
function deviceStatus(device: RemoteDevice, self: boolean) {
  const state = remoteDeviceLifetimeState(device);
  if (state === 'expired')
    return (
      <Badge tone="danger" appearance="quiet" size="compact">
        Expired
      </Badge>
    );
  if (state === 'renewal_requested')
    return (
      <Badge tone="warning" appearance="quiet" size="compact">
        Renewal Requested
      </Badge>
    );
  if (state === 'reminder')
    return (
      <Badge tone="warning" appearance="quiet" size="compact">
        Renew Soon
      </Badge>
    );
  return self ? (
    <Badge tone="neutral" appearance="quiet" size="compact">
      This Device
    </Badge>
  ) : undefined;
}

/** A certificate row's status (HS2-MSXYJN): the same badges as a paired device's lifetime. */
function certificateStatus(state: CertificateState) {
  switch (state) {
    case 'expired':
      return (
        <Badge tone="danger" appearance="quiet" size="compact">
          Expired
        </Badge>
      );
    case 'renewal_requested':
      return (
        <Badge tone="warning" appearance="quiet" size="compact">
          Renewal Requested
        </Badge>
      );
    case 'reminder':
      return (
        <Badge tone="warning" appearance="quiet" size="compact">
          Renew Soon
        </Badge>
      );
    case 'export_needed':
      return (
        <Badge tone="warning" appearance="quiet" size="compact">
          Export Needed
        </Badge>
      );
    case 'awaiting_device':
      return (
        <Badge tone="neutral" appearance="quiet" size="compact">
          Waiting for Device
        </Badge>
      );
    case 'ok':
    case 'revoked':
      return undefined;
  }
}

/** The selection attributes every Devices row carries (HS2-6348BN). */
const selectable = (id: string) => ({
  'data-settings-selectable': 'true',
  'data-settings-page': REMOTE_DEVICES_SETTINGS_PAGE,
  'data-settings-item-id': id,
});

function hostCertificateRow(
  certificate: HostCertificate,
  busy: readonly string[],
  selected: ReadonlySet<string>,
  formatTime: (s: number) => string,
) {
  return (
    <ListItem
      action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
      itemId={HOST_CERTIFICATE_ID}
      label="Host Certificate"
      description={hostCertificateSummary(certificate, formatTime)}
      status={certificateStatus(certificate.state)}
      icon={<LucideIcon icon={Server} name="server" />}
      iconTile="neutral"
      pressed={selected.has(HOST_CERTIFICATE_ID)}
      busy={busy.includes(HOST_CERTIFICATE_ID)}
      rootAttributes={{ 'data-host-certificate': '', ...selectable(HOST_CERTIFICATE_ID) }}
    />
  );
}

function clientCertificateRow(
  certificate: ClientCertificate,
  busy: readonly string[],
  selected: ReadonlySet<string>,
  formatTime: (s: number) => string,
  local: boolean,
) {
  const id = certificateItemId(certificate.name);
  return (
    <ListItem
      action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
      itemId={id}
      label={certificate.name}
      description={certificateSummary(certificate, formatTime, local)}
      status={certificateStatus(certificate.state)}
      icon={<LucideIcon icon={KeyRound} name="key-round" />}
      iconTile="neutral"
      pressed={selected.has(id)}
      busy={busy.includes(id)}
      rootAttributes={{ 'data-client-certificate': certificate.name, ...selectable(id) }}
    />
  );
}

/** HS2-KQ8NEP: the two Download Renewal… formats. */
const RENEWAL_FORMATS: readonly { value: RenewalDownloadFormat; label: string; hint: string }[] = [
  {
    value: 'bundle',
    label: 'Pairing Bundle (.json)',
    hint: 'For Hot Sheet on the other computer: Import Pairing Bundle, or hotsheet-cli remote review.',
  },
  {
    value: 'p12',
    label: 'Certificate Package (.p12)',
    hint: 'For an iPhone or iPad, Keychain Access, or a browser. A passphrase protects it; it shows once after the download.',
  },
];

const RENEWAL_DESCRIPTION_ID = 'renewal-download-description';

/**
 * Download Renewal… (HS2-6GZ1XX, HS2-KQ8NEP): choose the file, download it once, and for a `.p12` read
 * its generated passphrase, shown only in this dialog and dropped when it closes. Cancel leads and the
 * download trails, per Kerf's "Actions, feedback, and dialogs"; after a `.p12` download, Copy
 * Passphrase leads and Done trails. A refusal (already downloaded) shows here, where the person looks.
 */
function renewalDownloadDialog(dialog: RenewalDownloadDialog, busy: readonly string[], writeError: string) {
  const downloading = busy.includes(`certificate:${dialog.name}`),
    done = dialog.downloaded;
  return (
    <CertificatePackageDialog
      label="Download Renewal"
      descriptionId={RENEWAL_DESCRIPTION_ID}
      actions={{
        close: ACTIONS.closeRenewalDownload.value,
        confirm: ACTIONS.confirmRenewalDownload.value,
        copy: ACTIONS.copyRenewalPassphrase.value,
      }}
      rootAttributes={{
        ...NOTIFICATIONS_AND_LINKS_TARGETS.renewalDownloadDialog.attrs,
        'data-key': `renewal-download-${dialog.name}`,
        'data-certificate-name': dialog.name,
      }}
      description={`The renewed certificate for ${dialog.name} downloads once, in one format. Copy it privately to the device, import it there, then delete it.`}
      choice={
        <RadioGroup
          label="Format"
          name="renewal-download-format"
          value={dialog.format}
          choices={RENEWAL_FORMATS}
          action={ACTIONS.chooseRenewalDownloadFormat.value}
          disabled={downloading}
        />
      }
      downloading={downloading}
      error={writeError}
      downloaded={
        done && {
          message: `Downloaded ${done.fileName}. Import it on ${dialog.name} with this passphrase. It shows only now and is not saved, so copy it before you close this dialog.`,
          passphrase: done.passphrase,
        }
      }
    />
  );
}

/**
 * App Settings → Devices (HS2-DXM0YN, docs/08 §8.2.2): pairing requests and paired browsers for the
 * trusted host and admin sessions. Rows are the shared selectable settings list (HS2-6348BN,
 * HS2-JK2XD0): click, Cmd/Ctrl-click and Shift-click select across the sections, and no row has its own
 * "…". Right-click, the keyboard menu key and the workspace toolbar's "…" open one selection menu
 * (`remote-devices-settings-menu.tsx`); the workspace toolbar's "+ Device…" pill opens Add Device. The
 * delegated handlers live in `remote-devices-settings-interactions.ts`. A session without the admin
 * grant sees the category with the reason instead of the list. Every administrator may change Host
 * Access, including its own (HS2-KTHQE5). On a host serving mTLS, a Certificates section lists the
 * host's own certificate and every device certificate with its expiry and renewal state (HS2-MSXYJN);
 * an Export Needed row's Download Renewal… opens the format choice (HS2-KQ8NEP).
 */
export function RemoteDevicesSettings({
  state = 'idle',
  list,
  readError = '',
  writeError = '',
  busy = [],
  formatTime = deviceTime,
  renewalDownload,
  enrollment,
  selectedIds = [],
  menu,
}: RemoteDevicesSettingsProps) {
  const loading = !list && state !== 'forbidden',
    pending = list?.pending ?? [],
    devices = list?.devices ?? [],
    minutes = Math.round((list?.pair_ttl_seconds ?? 900) / 60),
    selected = new Set(selectedIds),
    selection = remoteDevicesSelected(list, selectedIds);
  return (
    <div data-component="remote-devices-settings">
      <List gap="l">
        <List gap="xs">
          <Text tone="quiet">{`Browsers and computers paired with Hot Sheet on this computer. A pairing request expires after ${String(minutes)} minutes. An approval lasts 90 days, or 30 days without use; Renew restarts it without pairing again.`}</Text>
          {readError ? (
            <Text tone="danger" size="compact" role="alert">
              {readError}
            </Text>
          ) : null}
          {writeError ? (
            <Text tone="danger" size="compact">
              {writeError}
            </Text>
          ) : null}
        </List>
        {state === 'forbidden' ? (
          <EmptyState
            icon={<LucideIcon icon={ShieldCheck} name="shield-check" />}
            title="Administrator access required."
            detail="Ask an administrator to grant this device administrator access in Settings → Devices, or grant it on the host with the hotsheet-cli remote sessions update command."
            rootAttributes={{ 'data-remote-devices-state': 'forbidden' }}
          />
        ) : (
          <>
            <List gap="xs">
              <ListHeader label="Pairing Requests" />
              {loading ? (
                <SettingsItemList>
                  <ListItem label="Loading" placeholder />
                </SettingsItemList>
              ) : pending.length === 0 ? (
                <EmptyState
                  title="No pairing requests."
                  detail="A browser that opens Hot Sheet from another device asks to pair here."
                />
              ) : (
                <SettingsItemList rootAttributes={{ 'data-remote-pending-list': '' }}>
                  {pending.map((request) => (
                    <ListItem
                      action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                      itemId={request.id}
                      label={request.label}
                      description={pendingDeviceSummary(request, formatTime)}
                      status={
                        <Badge tone={request.approved ? 'success' : 'warning'} appearance="quiet" size="compact">
                          {request.approved ? 'Approved' : 'Waiting'}
                        </Badge>
                      }
                      icon={<LucideIcon icon={Clock} name="clock" />}
                      iconTile="neutral"
                      pressed={selected.has(request.id)}
                      busy={busy.includes(request.id)}
                      rootAttributes={{ 'data-remote-pending': request.id, ...selectable(request.id) }}
                    />
                  ))}
                </SettingsItemList>
              )}
            </List>
            <List gap="xs">
              <ListHeader label="Paired Devices" />
              {loading ? null : devices.length === 0 ? (
                <EmptyState title="No paired devices." detail="Approved browsers appear here until they are revoked." />
              ) : (
                <SettingsItemList rootAttributes={{ 'data-remote-device-list': '' }}>
                  {devices.map((device) => (
                    <ListItem
                      action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                      itemId={device.id}
                      label={device.label}
                      description={remoteDeviceSummary(device, formatTime)}
                      status={deviceStatus(device, device.id === list?.manager.device_id)}
                      icon={<LucideIcon icon={MonitorSmartphone} name="monitor-smartphone" />}
                      iconTile="neutral"
                      pressed={selected.has(device.id)}
                      busy={busy.includes(device.id)}
                      rootAttributes={{ 'data-remote-device': device.id, ...selectable(device.id) }}
                    />
                  ))}
                </SettingsItemList>
              )}
            </List>
            {list?.host_certificate || list?.certificates ? (
              <List gap="xs">
                <ListHeader
                  label="Certificates"
                  status={
                    list.enrollment?.phase === 'ready' || list.enrollment?.phase === 'redeeming'
                      ? 'Enrollment Active'
                      : undefined
                  }
                />
                <SettingsItemList rootAttributes={{ 'data-certificate-list': '' }}>
                  {list.host_certificate ? hostCertificateRow(list.host_certificate, busy, selected, formatTime) : null}
                  {(list.certificates ?? []).map((certificate) =>
                    clientCertificateRow(certificate, busy, selected, formatTime, list.manager.local),
                  )}
                </SettingsItemList>
              </List>
            ) : null}
          </>
        )}
      </List>
      {menu && selection.count > 0 && list ? (
        <RemoteDevicesSettingsMenu
          x={menu.x}
          y={menu.y}
          selected={selection}
          selfId={list.manager.device_id}
          local={list.manager.local}
        />
      ) : (
        <></>
      )}
      {renewalDownload ? renewalDownloadDialog(renewalDownload, busy, writeError) : null}
      {enrollment ? (
        <DeviceEnrollmentDialog
          dialog={enrollment}
          hosts={list?.enrollment_hosts ?? []}
          busy={busy.includes(DEVICE_ENROLLMENT_ID)}
          error={writeError}
          formatTime={formatTime}
        />
      ) : null}
    </div>
  );
}
