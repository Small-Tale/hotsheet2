import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { RemoteChangeDialog } from '../components/remote-change-dialog';
import { RemoteChangeSettings, type RemoteChangeSettingsProps } from '../components/remote-change-settings';
import { wireRemoteChangeSettings } from '../components/remote-change-settings-interactions';
import {
  createRemoteChangeSettings,
  type RemoteChangeDialogState,
  type RemoteChangeTransport,
} from '../features/remote-change-settings';
import { REMOTE_CHANGE_ACTIONS } from '../interaction-attrs/remote-change';
import type { RemoteChangeDialogKind } from '../remote-change-model';
import type { RemoteChangeHealth, RemoteChangeList } from '../remote-change-response-schema';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';

/** A fixed clock, so the demo's relative times never drift. */
export const REMOTE_CHANGE_DEMO_NOW = Date.UTC(2026, 11, 19, 12, 0, 0);
const CODE = 'checkout:demo-0123456789ab';
const STORE = 'store:01DEMOSTOREINSTANCE';

const PLUGINS: RemoteChangeList['plugins'] = [
  {
    id: 'ably',
    display_name: 'Ably',
    contract: 1,
    settings: [
      {
        key: 'endpoint',
        label: 'Realtime endpoint',
        required: false,
        help: 'wss://host[:port]; default wss://main.realtime.ably.net',
      },
    ],
    credential: true,
    credential_help: 'An Ably API key with subscribe capability on the bound channels',
  },
];

const SOURCES: RemoteChangeList['sources_available'] = [
  { source: CODE, kind: 'code', label: 'demo-app', repository: 'synthetic-owner/demo-app' },
  {
    source: STORE,
    kind: 'store',
    label: 'demo-tickets',
    connection_id: 'git-demo',
    repository: 'synthetic-owner/demo-tickets',
    last_sync_at: new Date(REMOTE_CHANGE_DEMO_NOW - 4 * 60_000).toISOString(),
  },
];

/** Synthetic connections and bindings for Project Settings › Remote changes (HS2-9DHKTF). */
export function demoList(): RemoteChangeList {
  const code = {
      source: CODE,
      connection: 'github-pushes',
      channel: 'demo-app',
      repository: { full_name: 'synthetic-owner/demo-app' },
      refs: ['refs/heads/*'],
    },
    store = {
      source: STORE,
      connection: 'github-pushes',
      channel: 'demo-tickets',
      repository: { id: 4242, full_name: 'synthetic-owner/demo-tickets' },
      refs: ['refs/heads/main'],
    };
  return {
    plugins: PLUGINS,
    connections: [
      { id: 'github-pushes', plugin: 'ably', settings: {}, credential: 'stored', bindings: [code, store] },
      {
        id: 'staging-hints',
        plugin: 'ably',
        settings: { endpoint: 'wss://staging.example.invalid' },
        credential: 'missing',
        bindings: [],
      },
    ],
    bindings: [code, store],
    sources_available: SOURCES,
    health: demoHealth(),
  };
}

function demoHealth(): RemoteChangeHealth {
  return {
    connections: {
      'github-pushes': { state: 'connected', since_ms: REMOTE_CHANGE_DEMO_NOW - 3 * 3_600_000 },
      'staging-hints': { state: 'idle' },
    },
    sources: { [STORE]: { last_event_ms: REMOTE_CHANGE_DEMO_NOW - 90_000 } },
  };
}

const EMPTY: RemoteChangeList = {
  plugins: PLUGINS,
  connections: [],
  bindings: [],
  sources_available: SOURCES,
  health: { connections: {}, sources: {} },
};

/** An in-memory server, so the demo's menus and dialogs behave as shipped. */
let server = demoList();
const transport: RemoteChangeTransport = {
  remoteChange: () => Promise.resolve(structuredClone(server)),
  putRemoteChangeConnection: (_project, id, write) => {
    const existing = server.connections.find((entry) => entry.id === id);
    server.connections = [
      ...server.connections.filter((entry) => entry.id !== id),
      {
        id,
        plugin: write.plugin,
        settings: write.settings,
        credential: existing?.credential ?? 'missing',
        bindings: [],
      },
    ];
    return Promise.resolve({ change: existing ? 'updated' : 'created', connection: id });
  },
  removeRemoteChangeConnection: (_project, id) => {
    if (server.bindings.some((binding) => binding.connection === id))
      return Promise.reject(new Error(`conflict: connection '${id}' is still bound; unbind it first`));
    server.connections = server.connections.filter((entry) => entry.id !== id);
    return Promise.resolve({ change: 'removed', connection: id });
  },
  putRemoteChangeCredential: (_project, id) => {
    const connection = server.connections.find((entry) => entry.id === id);
    if (connection) connection.credential = 'stored';
    return Promise.resolve({ change: 'created', connection: id });
  },
  testRemoteChangeConnection: (_project, id) =>
    Promise.resolve(
      server.connections.find((entry) => entry.id === id)?.credential === 'stored'
        ? { connection: id, ok: true }
        : {
            connection: id,
            ok: false,
            code: 'missing_credential',
            error: `no credential is stored for connection '${id}'`,
            next_steps: [
              `run \`hotsheet-cli remote-change connection secret ${id}\` with the credential on standard input`,
            ],
          },
    ),
  bindRemoteChange: (_project, write) => {
    const binding = {
      source: write.source,
      connection: write.connection,
      channel: write.channel,
      repository: {
        ...(write.repository ? { full_name: write.repository } : {}),
        ...(write.repository_id === undefined ? {} : { id: write.repository_id }),
      },
      refs: write.refs,
    };
    server.bindings = [...server.bindings, binding];
    for (const connection of server.connections)
      connection.bindings = server.bindings.filter((entry) => entry.connection === connection.id);
    return Promise.resolve({ change: 'created', source: write.source, channel: write.channel });
  },
  unbindRemoteChange: (_project, key) => {
    server.bindings = server.bindings.filter(
      (entry) => !(entry.source === key.source && entry.connection === key.connection && entry.channel === key.channel),
    );
    for (const connection of server.connections)
      connection.bindings = server.bindings.filter((entry) => entry.connection === connection.id);
    return Promise.resolve({ change: 'removed', source: key.source, channel: key.channel });
  },
};

export const remoteChangeDemo = {
  state: signal<DemoState>('configured'),
  dialog: signal<RemoteChangeDialogKind>('add'),
  event: signal(''),
};
const controller = createRemoteChangeSettings({
  project: () => ({ id: 'demo' }),
  transport: () => transport,
  confirm: () => Promise.resolve(true),
  notify: (message) => {
    remoteChangeDemo.event.value = message;
  },
});

const failing = (state: 'reconnecting' | 'auth_failed' | 'misconfigured'): RemoteChangeList => {
  const list = demoList();
  list.health.connections['github-pushes'] = state === 'reconnecting' ? { state, retry_in_ms: 8_000 } : { state };
  return list;
};

const STATES: Record<
  'configured' | 'empty' | 'reconnecting' | 'refused' | 'misconfigured' | 'loading' | 'failed',
  { label: string; list?: RemoteChangeList; error?: string }
> = {
  configured: { label: 'Configured' },
  empty: { label: 'Nothing Configured', list: EMPTY },
  reconnecting: { label: 'Reconnecting', list: failing('reconnecting') },
  refused: { label: 'Credential Refused', list: failing('auth_failed') },
  misconfigured: { label: 'Misconfigured', list: failing('misconfigured') },
  loading: { label: 'Loading' },
  failed: { label: 'Read Failed', error: 'The server is unreachable.' },
};
type DemoState = keyof typeof STATES;

/** The Remote changes entry's fixed dialog, opened from the dialog entry's trigger. */
export const fixedRemoteChangeDialog = signal<RemoteChangeDialogState | undefined>(undefined);
export const REMOTE_CHANGE_DEMO_DIALOGS: Record<RemoteChangeDialogKind, string> = {
  add: 'Add Connection',
  credential: 'Replace Credential',
  bind: 'Bind Source',
};

/** Configured, static, for the SettingsWorkspace demo. */
export function remoteChangeSettingsWorkspaceFixture(): RemoteChangeSettingsProps {
  return { list: demoList(), now: REMOTE_CHANGE_DEMO_NOW };
}

export function resetRemoteChangeSettingsDemo(): void {
  remoteChangeDemo.state.value = 'configured';
  remoteChangeDemo.dialog.value = 'add';
  remoteChangeDemo.event.value = '';
  fixedRemoteChangeDialog.value = undefined;
  server = demoList();
  controller.reset();
  void controller.refresh();
}

function RemoteChangeSettingsSettings() {
  return (
    <DemoSettingsForm settings="remote-change-settings">
      <Select
        name="state"
        label="State"
        value={remoteChangeDemo.state.value}
        choices={Object.entries(STATES).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings page; in Configured its menus and dialogs work as in the app. */
function RemoteChangeSettingsDemo() {
  const state: { list?: RemoteChangeList; error?: string } = STATES[remoteChangeDemo.state.value];
  const live = remoteChangeDemo.state.value === 'configured',
    view = live
      ? controller.view('demo')
      : {
          ...(state.list ? { list: state.list } : {}),
          ...(state.error ? { error: state.error, failed: 'read' as const } : {}),
        };
  return (
    <>
      <CatalogExample label="Remote Changes" viewport={{ width: 'full' }}>
        <Button action={REMOTE_CHANGE_ACTIONS.addRemoteChangeConnection.value}>Add Connection…</Button>
        <RemoteChangeSettings {...view} now={REMOTE_CHANGE_DEMO_NOW} />
        {live && <RemoteChangeDialog state={controller.dialog.value} list={controller.view('demo').list} />}
      </CatalogExample>
      <DemoEvent>{remoteChangeDemo.event.value}</DemoEvent>
    </>
  );
}

function wireRemoteChangeSettingsDemo(root: HTMLElement): () => void {
  const scope = createScope();
  const fixed = () => fixedRemoteChangeDialog.value !== undefined;
  void controller.refresh();
  scope.add(
    wireRemoteChangeSettings(root, {
      open: controller.open,
      test: (id) => void controller.test(id),
      remove: (id) => void controller.remove(id),
      unbind: (key) => void controller.unbind(key),
      changeDraft: (form) => {
        if (!fixed()) controller.changeDraft(form);
      },
      submit: (form) => {
        if (fixed()) {
          fixedRemoteChangeDialog.value = undefined;
          remoteChangeDemo.event.value = 'Submit: writes through the same workflow as hotsheet-cli remote-change.';
        } else void controller.submit(form);
      },
      cancel: () => {
        if (fixed()) fixedRemoteChangeDialog.value = undefined;
        else controller.cancel();
      },
      retry: () => {
        remoteChangeDemo.event.value = 'Retry: reads the connections again.';
      },
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="remote-change-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(STATES, value)) remoteChangeDemo.state.value = value as DemoState;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Remote changes (HS2-9DHKTF); its dialog entry is remote-change-dialog-demo.tsx. */
export const demoModule: DemoModule = {
  entries: {
    'remote-change-settings': {
      catalogExamples: true,
      Demo: RemoteChangeSettingsDemo,
      Settings: RemoteChangeSettingsSettings,
      reset: resetRemoteChangeSettingsDemo,
    },
  },
  wire: wireRemoteChangeSettingsDemo,
};
