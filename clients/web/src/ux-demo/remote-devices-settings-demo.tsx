import { CatalogExample } from '@kerfjs/ui/catalog';

import { RemoteDevicesSettings, type RemoteDevicesSettingsProps } from '../components/remote-devices-settings';
import { wireRemoteDevicesSettings } from '../components/remote-devices-settings-interactions';
import { createRemoteDevices } from '../features/remote-devices';
import type { RemoteDeviceList } from '../remote-devices-model';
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
    reset: () => {
      list = fixtureList();
      changed();
    },
  };
}

const host = createDemoHost();

export function RemoteDevicesSettingsDemo() {
  return (
    <>
      <CatalogExample label="Interactive">
        <RemoteDevicesSettings
          state={host.devices.state.value}
          list={host.devices.list.value}
          readError={host.devices.readError.value}
          writeError={host.devices.writeError.value}
          busy={host.devices.busy.value}
          formatTime={time}
        />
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
      },
    },
  },
  wire: (root) => {
    host.devices.start();
    const unwire = wireRemoteDevicesSettings(root, host.devices);
    return () => {
      unwire();
      host.devices.stop();
    };
  },
};
