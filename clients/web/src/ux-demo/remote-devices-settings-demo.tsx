import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { RemoteDevicesSettings, type RemoteDevicesSettingsProps } from '../components/remote-devices-settings';
import { wireRemoteDevicesSettings } from '../components/remote-devices-settings-interactions';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { TicketViewAction } from '../components/ticket-view-action';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { createRemoteDevices, DEVICE_ENROLLMENT_ID } from '../features/remote-devices';
import type {
  CertificateState,
  ClientCertificate,
  DeviceEnrollment,
  EnrollmentPhase,
  RemoteDeviceList,
  RemoteDeviceRole,
} from '../remote-devices-model';
import {
  deviceEnrollmentDisabledReason,
  REMOTE_DEVICES_SETTINGS_PAGE,
  remoteDevicesItemIds,
} from '../remote-devices-selection';
import { EMPTY_SETTINGS_SELECTION, pruneSettingsSelection, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import type { DemoModule } from './demo-module';

/** A fixed clock so the catalog renders the same times everywhere. */
const NOW = 1_794_000_000;
const time = (seconds: number) => {
  const minutes = Math.round((NOW - seconds) / 60);
  return minutes <= 0
    ? 'now'
    : minutes < 60
      ? `${String(minutes)} min ago`
      : `${String(Math.round(minutes / 60))} h ago`;
};

function fixtureList(): RemoteDeviceList {
  return {
    server_id: '01SYNTHETICSERVER00000000',
    revision: 1,
    pair_ttl_seconds: 900,
    manager: { local: true },
    pending: [
      {
        id: '01SYNTHETICREQUEST0000001',
        label: 'Safari on iPhone',
        origin: 'https://synthetic-host.example.ts.net',
        created_at: NOW - 120,
        expires_at: NOW + 780,
        approved: false,
      },
    ],
    devices: [
      {
        id: '01SYNTHETICDEVICE00000001',
        label: 'Chrome on macOS',
        role: 'read_write',
        admin: true,
        local: true,
        origin: 'http://127.0.0.1:4175',
        created_at: NOW - 86_400,
        last_used_at: NOW,
        expires_at: NOW + 89 * 86_400,
        renewed_at: NOW - 86_400,
        idle_expires_at: NOW + 30 * 86_400,
        renewal_requested_at: null,
        reminder_day: null,
        expired: false,
      },
      {
        id: '01SYNTHETICDEVICE00000002',
        label: 'Safari on iPad, the long-named living-room tablet that reads tickets',
        role: 'read_only',
        admin: false,
        local: false,
        origin: 'https://synthetic-host.example.ts.net',
        created_at: NOW - 400_000,
        last_used_at: NOW - 7_200,
        expires_at: NOW + 20 * 86_400,
        // HS2-4B0KSD: on its day-70 reminder.
        renewed_at: NOW - 70 * 86_400,
        idle_expires_at: NOW + 30 * 86_400 - 7_200,
        renewal_requested_at: null,
        reminder_day: 70,
        expired: false,
      },
      {
        id: '01SYNTHETICDEVICE00000003',
        label: 'Firefox on Linux',
        role: 'read_write',
        admin: false,
        local: false,
        origin: 'https://synthetic-host.example.ts.net',
        created_at: NOW - 120 * 86_400,
        last_used_at: NOW - 31 * 86_400,
        // Expired after 30 days without use, and asking to be renewed.
        expires_at: NOW + 60 * 86_400,
        renewed_at: NOW - 30 * 86_400,
        idle_expires_at: NOW - 86_400,
        renewal_requested_at: NOW - 3_600,
        reminder_day: null,
        expired: true,
      },
    ],
    // HS2-MSXYJN: the host serves mTLS; one certificate in each state the list shows.
    host_certificate: {
      fingerprint: 'a'.repeat(64),
      issued_at: NOW - 30 * 86_400,
      expires_at: NOW + 367 * 86_400,
      state: 'ok',
      reminder_days_left: null,
    },
    enrollment_hosts: ['localhost', '127.0.0.1', 'synthetic-host.example.ts.net'],
    enrollment_epoch: '01ARZ3NDEKTSV4RRFFQ69G5FAW',
    certificates: [
      certificate('build-server', 'ok', 'read_write', 80),
      { ...certificate('synthetic-phone', 'reminder', 'read_only', 38), reminder_days_left: 40 },
      { ...certificate('synthetic-desktop-remote', 'renewal_requested', null, 20), renewal_requested_at: NOW - 3_600 },
      { ...certificate('synthetic-laptop', 'awaiting_device', 'read_write', 90), renewal_approved_at: NOW - 600 },
      // HS2-6GZ1XX: renewed after it expired, so the host hands it over once (Download Renewal) ...
      { ...certificate('synthetic-old-tablet', 'export_needed', 'read_only', 90), renewal_approved_at: NOW - 900 },
      // ... and one already downloaded, waiting for the device to import it.
      {
        ...certificate('synthetic-kiosk', 'awaiting_device', 'read_write', 90),
        renewal_approved_at: NOW - 7_200,
        renewal_exported_at: NOW - 3_600,
      },
      certificate('old-tablet-with-a-long-device-name-for-wrapping', 'expired', null, -5),
    ],
  };
}

/** One synthetic device certificate expiring `days` from the fixed clock. */
function certificate(
  name: string,
  state: CertificateState,
  role: RemoteDeviceRole | null,
  days: number,
): ClientCertificate {
  return {
    name,
    fingerprint: name.padEnd(64, '0').slice(0, 64),
    role,
    issued_at: NOW + (days - 90) * 86_400,
    expires_at: NOW + days * 86_400,
    state,
    reminder_days_left: null,
    renewal_requested_at: null,
    renewal_approved_at: null,
    renewal_exported_at: null,
  };
}

/** The paired and pending devices, static, for the SettingsWorkspace demo's Devices category (HS2-ECXFFG). */
export function remoteDevicesSettingsWorkspaceFixture(): RemoteDevicesSettingsProps {
  return { state: 'ready', list: fixtureList(), formatTime: time };
}

/**
 * The production controller over an in-memory host: changes edit the fixture and wake the pending
 * long poll, exactly as the server's revision does. No network request and no timer.
 */
function createDemoHost() {
  let list = fixtureList();
  let enrollmentCounter = 0;
  let wake: (() => void) | undefined;
  const changed = () => {
    list = { ...list, revision: list.revision + 1 };
    wake?.();
  };
  const json = (body: unknown, status = 200) => Response.json(body, { status });
  const request: typeof fetch = async (input, init) => {
    const url = new URL(
      typeof input === 'string' ? input : input instanceof URL ? input.href : input.url,
      'http://demo',
    );
    const method = init?.method ?? 'GET';
    const body = typeof init?.body === 'string' ? (JSON.parse(init.body) as Record<string, unknown>) : {};
    if (url.pathname.endsWith('/changes')) {
      if (Number(url.searchParams.get('after')) === list.revision)
        await new Promise<void>((resolve) => {
          wake = resolve;
          init?.signal?.addEventListener(
            'abort',
            () => {
              resolve();
            },
            { once: true },
          );
        });
      return json(list);
    }
    if (method === 'GET') return json(list);
    if (url.pathname.endsWith('/enrollment') && method === 'POST') {
      if (
        typeof body.name !== 'string' ||
        typeof body.host !== 'string' ||
        (body.role !== 'read_only' && body.role !== 'read_write')
      )
        return json({ error: 'Choose a name, access and host address.' }, 400);
      if (list.enrollment?.phase === 'ready' || list.enrollment?.phase === 'redeeming')
        return json({ error: 'An enrollment is already active.' }, 409);
      const view: DeviceEnrollment = {
        id: `01ARZ3NDEKTSV4RRFFQ6${String(++enrollmentCounter).padStart(6, '0')}`,
        name: body.name,
        role: body.role,
        host: body.host,
        expires_at: NOW + 600,
        phase: 'ready',
      };
      list = {
        ...list,
        enrollment: view,
        enrollment_history: list.enrollment
          ? [list.enrollment, ...(list.enrollment_history ?? [])].slice(0, 8)
          : list.enrollment_history,
      };
      changed();
      const fingerprint = 'a'.repeat(64);
      return json(
        {
          ...view,
          url: `https://${view.host}:12345/enroll/${'A'.repeat(43)}#ca-sha256=${fingerprint}`,
          passphrase: 'demo-only-not-a-real-passphrase',
          ca_fingerprint: fingerprint,
          epoch: list.enrollment_epoch,
          revision: list.revision,
        },
        201,
      );
    }
    if (/\/enrollment\/[^/]+$/.test(url.pathname) && method === 'DELETE') {
      if (list.enrollment?.phase === 'ready' && url.pathname.endsWith(`/${list.enrollment.id}`)) {
        list = { ...list, enrollment: { ...list.enrollment, phase: 'cancelled' } };
        changed();
      }
      return new Response(null, { status: 204 });
    }
    // HS2-MSXYJN: certificate rows change in place, as the host's files do.
    if (url.pathname.endsWith('/host-certificate/renew')) {
      if (list.host_certificate)
        list = {
          ...list,
          host_certificate: { ...list.host_certificate, issued_at: NOW, expires_at: NOW + 397 * 86_400, state: 'ok' },
        };
      changed();
      return json(list.host_certificate);
    }
    const certificateName = /\/certificates\/([^/]+)/.exec(url.pathname)?.[1];
    if (certificateName !== undefined) {
      const name = decodeURIComponent(certificateName);
      const edit = (change: (entry: ClientCertificate) => ClientCertificate | undefined) =>
        (list.certificates ?? []).flatMap((entry) => {
          if (entry.name !== name) return [entry];
          const next = change(entry);
          return next ? [next] : [];
        });
      // HS2-KQ8NEP: the .p12 choice answers once with placeholder bytes (no key material) and a
      // synthetic passphrase; either format consumes the one export, as the host does.
      if (url.pathname.endsWith('/export-p12')) {
        if (list.certificates?.find((entry) => entry.name === name)?.state !== 'export_needed')
          return json(
            { error: 'this renewal was already downloaded; choose Renew Certificate', code: 'already_exported' },
            409,
          );
        list = {
          ...list,
          certificates: edit((entry) => ({ ...entry, state: 'awaiting_device', renewal_exported_at: NOW })),
        };
        changed();
        return json({
          file_name: `${name}-renewal.p12`,
          media_type: 'application/x-pkcs12',
          p12_base64: btoa('synthetic demo package'),
          passphrase: 'demo-only-not-a-real-passphrase',
          friendly_name: name,
          fingerprint: '0'.repeat(64),
          algorithm: 'pbeWithSHAAnd3-KeyTripleDES-CBC, HMAC-SHA1 MAC',
        });
      }
      // HS2-6GZ1XX: Download Renewal answers once with a synthetic bundle (no key material) and
      // then waits for the device, as the host does.
      if (url.pathname.endsWith('/export')) {
        if (list.certificates?.find((entry) => entry.name === name)?.state !== 'export_needed')
          return json(
            { error: 'this renewal was already downloaded; choose Renew Certificate', code: 'already_exported' },
            409,
          );
        list = {
          ...list,
          certificates: edit((entry) => ({ ...entry, state: 'awaiting_device', renewal_exported_at: NOW })),
        };
        changed();
        return new Response(JSON.stringify({ format: 'hotsheet-pairing-bundle/v1', device: name, demo: true }), {
          headers: {
            'content-type': 'application/json',
            'content-disposition': `attachment; filename="${name}-renewal.json"`,
          },
        });
      }
      if (url.pathname.endsWith('/renew'))
        list = {
          ...list,
          certificates: edit((entry) => ({
            ...entry,
            issued_at: NOW,
            expires_at: NOW + 90 * 86_400,
            state: entry.expires_at <= NOW ? 'export_needed' : 'awaiting_device',
            reminder_days_left: null,
            renewal_requested_at: null,
            renewal_approved_at: NOW,
            renewal_exported_at: null,
          })),
        };
      else if (method === 'DELETE') list = { ...list, certificates: edit(() => undefined) };
      else if (body.role === 'read_only' || body.role === 'read_write') {
        const role = body.role;
        list = { ...list, certificates: edit((entry) => ({ ...entry, role })) };
      }
      changed();
      return new Response(null, { status: 204 });
    }
    const segments = url.pathname.split('/'),
      renewing = url.pathname.endsWith('/renew');
    if (renewing) segments.pop();
    const id = typeof body.id === 'string' ? body.id : decodeURIComponent(segments.pop() ?? '');
    if (url.pathname.endsWith('/approve')) {
      const request = list.pending.find((entry) => entry.id === id);
      if (!request) return json({ error: 'pairing request not found' }, 410);
      list = {
        ...list,
        pending: list.pending.filter((entry) => entry.id !== id),
        devices: [
          ...list.devices,
          {
            id: `${id}-device`,
            label: request.label,
            role: body.role === 'read_only' ? 'read_only' : 'read_write',
            admin: false,
            local: false,
            origin: request.origin,
            created_at: NOW,
            last_used_at: NOW,
            expires_at: NOW + 90 * 86_400,
            renewed_at: NOW,
            idle_expires_at: NOW + 30 * 86_400,
            renewal_requested_at: null,
            reminder_day: null,
            expired: false,
          },
        ],
      };
    } else if (url.pathname.endsWith('/reject')) {
      list = { ...list, pending: list.pending.filter((entry) => entry.id !== id) };
    } else if (renewing) {
      // HS2-4B0KSD: renewal restarts the lifetime in place; the device keeps everything else.
      list = {
        ...list,
        devices: list.devices.map((entry) =>
          entry.id === id
            ? {
                ...entry,
                renewed_at: NOW,
                expires_at: NOW + 90 * 86_400,
                last_used_at: Math.max(entry.last_used_at, NOW),
                idle_expires_at: Math.max(entry.idle_expires_at, NOW + 30 * 86_400),
                renewal_requested_at: null,
                reminder_day: null,
                expired: false,
              }
            : entry,
        ),
      };
    } else if (method === 'DELETE') {
      list = { ...list, devices: list.devices.filter((entry) => entry.id !== id) };
    } else if (method === 'PATCH') {
      list = {
        ...list,
        devices: list.devices.map((entry) =>
          entry.id === id
            ? {
                ...entry,
                ...(body.role === 'read_only' || body.role === 'read_write' ? { role: body.role } : {}),
                ...(typeof body.admin === 'boolean' ? { admin: body.admin } : {}),
                ...(typeof body.local === 'boolean' ? { local: body.local } : {}),
              }
            : entry,
        ),
      };
    }
    changed();
    return new Response(null, { status: 204 });
  };
  return {
    devices: createRemoteDevices({ request, canManage: () => true }),
    enrollmentPhase: (phase: EnrollmentPhase) => {
      if (!list.enrollment) return;
      list = { ...list, enrollment: { ...list.enrollment, phase } };
      changed();
    },
    reset: () => {
      list = fixtureList();
      changed();
    },
  };
}

export const remoteDevicesDemoHost = createDemoHost();
const host = remoteDevicesDemoHost;
/** The Interactive example's selection and open menu (HS2-6348BN), over the production wiring. */
const selection = signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu = signal<TriggeredMenuState | undefined>(undefined);
const listedIds = () => remoteDevicesItemIds(host.devices.list.value);

export function RemoteDevicesSettingsDemo() {
  return (
    <>
      <CatalogExample label="Interactive">
        <List gap="m">
          {/* The workspace toolbar's "+ Device…" pill (HS2-6348BN), here above the page it acts on. */}
          <TicketViewAction
            action={{
              kind: 'add-device',
              disabledReason: deviceEnrollmentDisabledReason(
                host.devices.list.value,
                host.devices.busy.value.includes(DEVICE_ENROLLMENT_ID),
              ),
            }}
          />
          <RemoteDevicesSettings
            state={host.devices.state.value}
            list={host.devices.list.value}
            readError={host.devices.readError.value}
            writeError={host.devices.writeError.value}
            busy={host.devices.busy.value}
            formatTime={time}
            renewalDownload={host.devices.renewalDownload.value}
            enrollment={host.devices.enrollment.value}
            selectedIds={pruneSettingsSelection(selection.value, listedIds()).ids}
            menu={menu.value}
          />
        </List>
      </CatalogExample>
      <CatalogExample label="Seen From an Administrator Device">
        <RemoteDevicesSettings
          state="ready"
          list={{ ...fixtureList(), manager: { device_id: '01SYNTHETICDEVICE00000002', local: false } }}
          formatTime={time}
        />
      </CatalogExample>
      <CatalogExample label="Loading">
        <RemoteDevicesSettings state="loading" />
      </CatalogExample>
      <CatalogExample label="Empty">
        <RemoteDevicesSettings state="ready" list={{ ...fixtureList(), pending: [], devices: [] }} />
      </CatalogExample>
      <CatalogExample label="Administrator Required">
        <RemoteDevicesSettings state="forbidden" />
      </CatalogExample>
      <CatalogExample label="Several Selected">
        <RemoteDevicesSettings
          state="ready"
          list={fixtureList()}
          formatTime={time}
          selectedIds={['01SYNTHETICREQUEST0000001', '01SYNTHETICDEVICE00000002']}
        />
      </CatalogExample>
      <CatalogExample label="List and Action Failures">
        <RemoteDevicesSettings
          state="ready"
          list={fixtureList()}
          readError="Could not load the device list. The Hot Sheet server is not responding."
          writeError="The pairing request has already expired."
          formatTime={time}
        />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (HS2-DXM0YN): the production controller and handlers over a fixture host. */
export const demoModule: DemoModule = {
  entries: {
    'remote-devices-settings': {
      catalogExamples: true,
      Demo: RemoteDevicesSettingsDemo,
      reset: () => {
        host.reset();
        host.devices.closeRenewalDownload();
        host.devices.closeEnrollment(false);
        selection.value = EMPTY_SETTINGS_SELECTION;
        menu.value = undefined;
      },
    },
  },
  wire: (root) => {
    const scope = createScope();
    host.devices.start();
    scope.add(wireRemoteDevicesSettings(root, host.devices));
    // The production selection wiring over the demo's own selection and menu signals (HS2-6348BN).
    scope.add(
      wireSettingsSelection(root, {
        items: listedIds,
        selection: () => pruneSettingsSelection(selection.value, listedIds()),
        select: (_page, next) => {
          selection.value = next;
        },
        openMenu: (_page, at) => {
          menu.value = at;
          revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
        },
        currentPage: () => REMOTE_DEVICES_SETTINGS_PAGE,
      }),
    );
    scope.add(
      wireContextMenuDismissal(root, [
        {
          surface: SETTINGS_SELECTION_MENU_SURFACE,
          isOpen: () => Boolean(menu.value),
          stateToken: () => menu.value,
          close: () => {
            menu.value = undefined;
          },
          hide: true,
        },
      ]),
    );
    scope.add(() => {
      host.devices.stop();
    });
    return () => {
      scope.dispose();
    };
  },
};
