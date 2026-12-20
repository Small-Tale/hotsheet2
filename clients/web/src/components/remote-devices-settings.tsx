import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { rem, remify } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import {
  Ban,
  Check,
  Clock,
  Copy,
  Download,
  Eye,
  House,
  KeyRound,
  MonitorSmartphone,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Server,
  ShieldCheck,
  X,
} from 'lucide';

import {
  HOST_CERTIFICATE_ID,
  type RemoteDevicesState,
  type RenewalDownloadDialog,
  type RenewalDownloadFormat,
} from '../features/remote-devices';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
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
}

const ACTIONS = NOTIFICATIONS_AND_LINKS_ACTIONS;

const menuIcon = <LucideIcon icon={MoreHorizontal} name="more-horizontal" />;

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

function hostCertificateRow(certificate: HostCertificate, busy: readonly string[], formatTime: (s: number) => string) {
  return (
    <ListActionRow
      label="Host Certificate"
      description={hostCertificateSummary(certificate, formatTime)}
      status={certificateStatus(certificate.state)}
      icon={<LucideIcon icon={Server} name="server" />}
      iconTile="neutral"
      action={ACTIONS.openRemoteDeviceActions.value}
      itemId={HOST_CERTIFICATE_ID}
      busy={busy.includes(HOST_CERTIFICATE_ID)}
      rootAttributes={{ 'data-host-certificate': '' }}
      trailingMenu={{
        label: 'Actions for Host Certificate',
        icon: menuIcon,
        items: [
          {
            label: 'Renew Certificate',
            action: ACTIONS.renewHostCertificate.value,
            icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
          },
        ],
      }}
    />
  );
}

function clientCertificateRow(
  certificate: ClientCertificate,
  busy: readonly string[],
  formatTime: (s: number) => string,
  local: boolean,
) {
  const attributes = { 'data-certificate-name': certificate.name },
    writable = certificate.role !== 'read_only' && certificate.role !== 'deny',
    id = `certificate:${certificate.name}`;
  // HS2-6GZ1XX: only an Export Needed row offers its renewal, once; a row the device collects itself
  // never hands its key out here. A manager without host access sees it disabled, and the row says why.
  const download =
    certificate.state === 'export_needed'
      ? [
          {
            label: 'Download Renewal…',
            action: ACTIONS.downloadClientCertificateRenewal.value,
            icon: <LucideIcon icon={Download} name="download" />,
            attributes,
            disabled: !local,
          },
          { kind: 'divider' as const },
        ]
      : [];
  return (
    <ListActionRow
      label={certificate.name}
      description={certificateSummary(certificate, formatTime, local)}
      status={certificateStatus(certificate.state)}
      icon={<LucideIcon icon={KeyRound} name="key-round" />}
      iconTile="neutral"
      action={ACTIONS.openRemoteDeviceActions.value}
      itemId={id}
      busy={busy.includes(id)}
      rootAttributes={{ 'data-client-certificate': certificate.name }}
      trailingMenu={{
        label: `Actions for ${certificate.name}`,
        icon: menuIcon,
        items: [
          ...download,
          {
            label: 'Renew Certificate',
            action: ACTIONS.renewClientCertificate.value,
            icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
            attributes,
          },
          { kind: 'divider' as const },
          {
            label: writable ? 'Make Read-Only' : 'Allow Changes',
            action: ACTIONS.setClientCertificateRole.value,
            icon: writable ? <LucideIcon icon={Eye} name="eye" /> : <LucideIcon icon={Pencil} name="pencil" />,
            attributes: { ...attributes, 'data-role': writable ? 'read_only' : 'read_write' },
          },
          { kind: 'divider' as const },
          {
            label: 'Revoke',
            action: ACTIONS.revokeClientCertificate.value,
            tone: 'danger' as const,
            icon: <LucideIcon icon={Ban} name="ban" />,
            attributes,
          },
        ],
      }}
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
    <DialogSurface
      label="Download Renewal"
      describedBy={RENEWAL_DESCRIPTION_ID}
      // The body owns no inset: prose sits on the title's 17px text edge through ListInsetText, and each
      // control's own text column lands there through an 8px control inset, as in ConfirmationDialog.
      bodyInset="none"
      viewportGutter={remify(16)}
      rootAttributes={{
        ...NOTIFICATIONS_AND_LINKS_TARGETS.renewalDownloadDialog.attrs,
        'data-key': `renewal-download-${dialog.name}`,
        'data-certificate-name': dialog.name,
        'data-renewal-download-state': done ? 'downloaded' : 'choosing',
        'data-controlled-open': 'true',
      }}
      footer={
        done ? (
          <Row vAlign="middle" gap="xs" flex>
            <Button
              type="button"
              emphasis="secondary"
              icon={<LucideIcon icon={Copy} name="copy" />}
              action={ACTIONS.copyRenewalPassphrase.value}
            >
              Copy Passphrase
            </Button>
            <Spacer flex />
            <Button type="button" tone="brand" action={ACTIONS.closeRenewalDownload.value}>
              Done
            </Button>
          </Row>
        ) : (
          <Row vAlign="middle" gap="xs" flex>
            <Button type="button" emphasis="secondary" action={ACTIONS.closeRenewalDownload.value}>
              Cancel
            </Button>
            <Spacer flex />
            <Button
              type="button"
              tone="brand"
              icon={<LucideIcon icon={Download} name="download" />}
              action={ACTIONS.confirmRenewalDownload.value}
              loading={downloading}
              disabled={downloading}
            >
              Download
            </Button>
          </Row>
        )
      }
    >
      {done ? (
        <List gap="m">
          <ListInsetText>
            <Text flush id={RENEWAL_DESCRIPTION_ID}>
              {`Downloaded ${done.fileName}. Import it on ${dialog.name} with this passphrase. It shows only now and is not saved, so copy it before you close this dialog.`}
            </Text>
          </ListInsetText>
          <List controlInsets="rbl">
            <TextField
              label="Passphrase"
              value={done.passphrase}
              readOnly
              autocomplete="off"
              autocapitalize="off"
              autocorrect="off"
              spellcheck={false}
              rootAttributes={{ 'data-renewal-passphrase': '' }}
            />
          </List>
        </List>
      ) : (
        <List gap="m">
          <ListInsetText>
            <Text flush tone="quiet" id={RENEWAL_DESCRIPTION_ID}>
              {`The renewed certificate for ${dialog.name} downloads once, in one format. Copy it privately to the device, import it there, then delete it.`}
            </Text>
          </ListInsetText>
          <List controlInsets={writeError ? 'rl' : 'rbl'}>
            <RadioGroup
              label="Format"
              name="renewal-download-format"
              value={dialog.format}
              choices={RENEWAL_FORMATS}
              action={ACTIONS.chooseRenewalDownloadFormat.value}
              disabled={downloading}
            />
          </List>
          {writeError ? (
            <ListInsetText sides="rbl">
              <Text flush tone="danger" role="alert">
                {writeError}
              </Text>
            </ListInsetText>
          ) : null}
        </List>
      )}
    </DialogSurface>
  );
}

/**
 * App Settings → Devices (HS2-DXM0YN, docs/08 §8.2.2): pairing requests and paired browsers for the
 * trusted host and admin sessions. Every row action sits in its "…" menu, which the row itself and a
 * right-click also open; the delegated handlers live in `remote-devices-settings-interactions.ts`. A
 * session without the admin grant sees the category with the reason instead of the list. Every
 * administrator may change Host Access, including its own (HS2-KTHQE5). On a host serving mTLS, a
 * Certificates section lists the host's own certificate and every device certificate with its expiry
 * and renewal state (HS2-MSXYJN); an Export Needed row's Download Renewal… opens the format choice
 * (HS2-KQ8NEP).
 */
export function RemoteDevicesSettings({
  state = 'idle',
  list,
  readError = '',
  writeError = '',
  busy = [],
  formatTime = deviceTime,
  renewalDownload,
}: RemoteDevicesSettingsProps) {
  const loading = !list && state !== 'forbidden',
    pending = list?.pending ?? [],
    devices = list?.devices ?? [],
    minutes = Math.round((list?.pair_ttl_seconds ?? 900) / 60);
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
                <List gap={rem(0.125)}>
                  <ListActionRow
                    label="Loading"
                    action={ACTIONS.openRemoteDeviceActions.value}
                    placeholder
                    trailingMenu={{ label: 'Request Actions', icon: menuIcon, items: [] }}
                  />
                </List>
              ) : pending.length === 0 ? (
                <EmptyState
                  title="No pairing requests."
                  detail="A browser that opens Hot Sheet from another device asks to pair here."
                />
              ) : (
                <List gap={rem(0.125)}>
                  {pending.map((request) => {
                    const attributes = { 'data-device-id': request.id };
                    return (
                      <ListActionRow
                        label={request.label}
                        description={pendingDeviceSummary(request, formatTime)}
                        status={
                          <Badge tone={request.approved ? 'success' : 'warning'} appearance="quiet" size="compact">
                            {request.approved ? 'Approved' : 'Waiting'}
                          </Badge>
                        }
                        icon={<LucideIcon icon={Clock} name="clock" />}
                        iconTile="neutral"
                        action={ACTIONS.openRemoteDeviceActions.value}
                        itemId={request.id}
                        busy={busy.includes(request.id)}
                        rootAttributes={{ 'data-remote-pending': request.id }}
                        trailingMenu={{
                          label: `Actions for ${request.label}`,
                          icon: menuIcon,
                          items: [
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
                            { kind: 'divider' as const },
                            {
                              label: 'Reject',
                              action: ACTIONS.rejectRemoteDevice.value,
                              tone: 'danger' as const,
                              icon: <LucideIcon icon={X} name="x" />,
                              attributes,
                            },
                          ],
                        }}
                      />
                    );
                  })}
                </List>
              )}
            </List>
            <List gap="xs">
              <ListHeader label="Paired Devices" />
              {loading ? null : devices.length === 0 ? (
                <EmptyState title="No paired devices." detail="Approved browsers appear here until they are revoked." />
              ) : (
                <List gap={rem(0.125)}>
                  {devices.map((device) => {
                    const attributes = { 'data-device-id': device.id },
                      self = device.id === list?.manager.device_id,
                      writable = device.role === 'read_write';
                    return (
                      <ListActionRow
                        label={device.label}
                        description={remoteDeviceSummary(device, formatTime)}
                        status={deviceStatus(device, self)}
                        icon={<LucideIcon icon={MonitorSmartphone} name="monitor-smartphone" />}
                        iconTile="neutral"
                        action={ACTIONS.openRemoteDeviceActions.value}
                        itemId={device.id}
                        busy={busy.includes(device.id)}
                        rootAttributes={{ 'data-remote-device': device.id }}
                        trailingMenu={{
                          label: `Actions for ${device.label}`,
                          icon: menuIcon,
                          items: [
                            {
                              label: 'Renew',
                              action: ACTIONS.renewRemoteDevice.value,
                              icon: <LucideIcon icon={RefreshCw} name="refresh-cw" />,
                              attributes,
                            },
                            { kind: 'divider' as const },
                            {
                              label: writable ? 'Make Read-Only' : 'Allow Changes',
                              action: ACTIONS.setRemoteDeviceRole.value,
                              icon: writable ? (
                                <LucideIcon icon={Eye} name="eye" />
                              ) : (
                                <LucideIcon icon={Pencil} name="pencil" />
                              ),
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
                            { kind: 'divider' as const },
                            {
                              label: self ? 'Revoke This Device' : 'Revoke',
                              action: ACTIONS.revokeRemoteDevice.value,
                              tone: 'danger' as const,
                              icon: <LucideIcon icon={Ban} name="ban" />,
                              attributes,
                            },
                          ],
                        }}
                      />
                    );
                  })}
                </List>
              )}
            </List>
            {list?.host_certificate || list?.certificates ? (
              <List gap="xs">
                <ListHeader label="Certificates" />
                <List gap={rem(0.125)}>
                  {list.host_certificate ? hostCertificateRow(list.host_certificate, busy, formatTime) : null}
                  {(list.certificates ?? []).map((certificate) =>
                    clientCertificateRow(certificate, busy, formatTime, list.manager.local),
                  )}
                </List>
              </List>
            ) : null}
          </>
        )}
      </List>
      {renewalDownload ? renewalDownloadDialog(renewalDownload, busy, writeError) : null}
    </div>
  );
}
