import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { ClaimBackendDialogKind } from '../claim-backends-model';
import type {
  ClaimBackendConfiguration,
  ClaimBackendList,
  ClaimBackendScopeName,
} from '../claim-backends-response-schema';
import { ClaimBackendDialog } from '../components/claim-backend-dialog';
import { ClaimBackendSettings, type ClaimBackendSettingsProps } from '../components/claim-backend-settings';
import { wireClaimBackendSettings } from '../components/claim-backend-settings-interactions';
import {
  type ClaimBackendDialogState,
  type ClaimBackendTransport,
  createClaimBackendSettings,
} from '../features/claim-backend-settings';
import { CLAIM_BACKEND_ACTIONS } from '../interaction-attrs/claim-backends';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';

/** Synthetic configurations and bindings for Project Settings › Claim backends (HS2-VXGJTD). */
export function demoList(): ClaimBackendList {
  return {
    scopes: [
      {
        scope: 'machine',
        configurations: [
          {
            scope: 'machine',
            id: 'build-box',
            kind: 'local',
            settings: {},
            credential: null,
            offline: 'fail_closed',
            bindings: ['project namespace builds'],
          },
        ],
        namespaces: [],
        sources: [],
      },
      {
        scope: 'project',
        configurations: [
          {
            scope: 'project',
            id: 'shared-tickets',
            kind: 'git_ref',
            settings: { remote: 'origin' },
            credential: 'resource-claims.shared-tickets',
            offline: 'provisional',
            bindings: ['source store:01DEMOSTORE'],
          },
          {
            scope: 'project',
            id: 'device-lab',
            kind: 'upstash_redis',
            settings: { url: 'https://example.upstash.io' },
            credential: null,
            offline: 'fail_closed',
            bindings: [],
          },
        ],
        namespaces: [{ namespace: 'builds', configuration: 'build-box' }],
        sources: [{ source: 'store:01DEMOSTORE', configuration: 'shared-tickets' }],
      },
    ],
    sources_available: [
      { source: 'store:01DEMOSTORE', provider: 'git', connection_id: 'git-demo', shared: true },
      { source: 'git-demo', provider: 'git', connection_id: 'git-demo', shared: false },
    ],
  };
}

const EMPTY: ClaimBackendList = {
  scopes: [
    { scope: 'machine', configurations: [], namespaces: [], sources: [] },
    { scope: 'project', configurations: [], namespaces: [], sources: [] },
  ],
  sources_available: [],
};

/** An in-memory server, so the demo's menus and dialogs behave as shipped. */
let server = demoList();
const scopeOf = (scope: ClaimBackendScopeName) => server.scopes.find((entry) => entry.scope === scope);
const transport: ClaimBackendTransport = {
  claimBackends: () => Promise.resolve(structuredClone(server)),
  putClaimBackend: (_project, scope, id, write) => {
    const configuration: ClaimBackendConfiguration = {
      scope,
      id,
      kind: write.kind.replace('-', '_') as ClaimBackendConfiguration['kind'],
      settings: write.settings,
      credential: write.credential ? `resource-claims.${id}` : null,
      offline: write.offline === 'provisional' ? 'provisional' : 'fail_closed',
      bindings: [],
    };
    const target = scopeOf(scope);
    if (target) target.configurations = [...target.configurations.filter((entry) => entry.id !== id), configuration];
    return Promise.resolve({ change: 'created', configuration, key: null, plugin: null, next_steps: [] });
  },
  removeClaimBackend: (_project, scope, id) => {
    const target = scopeOf(scope);
    if (target) target.configurations = target.configurations.filter((entry) => entry.id !== id);
    return Promise.resolve({ change: 'removed', id });
  },
  testClaimBackend: (_project, id) =>
    Promise.resolve(
      id === 'device-lab'
        ? {
            configuration: id,
            kind: 'upstash_redis',
            ok: false,
            reachable: false,
            error: 'unsupported: no REST token is stored for this configuration',
          }
        : { configuration: id, kind: 'git_ref', ok: true, reachable: true, key_present: true },
    ),
  claimBackendKey: (_project, id) => Promise.resolve({ change: 'unchanged', configuration: id }),
  bindClaimNamespace: (_project, scope, namespace, configuration) => {
    scopeOf(scope)?.namespaces.push({ namespace, configuration });
    return Promise.resolve({ change: 'created', namespace, configuration });
  },
  unbindClaimNamespace: (_project, scope, namespace) => {
    const target = scopeOf(scope);
    if (target) target.namespaces = target.namespaces.filter((entry) => entry.namespace !== namespace);
    return Promise.resolve({ change: 'removed', namespace });
  },
  bindClaimSource: (_project, scope, source, target) => {
    const configuration = 'configuration' in target ? target.configuration : 'shared-tickets';
    scopeOf(scope)?.sources.push({ source, configuration });
    return Promise.resolve({ change: 'created', source, configuration });
  },
  unbindClaimSource: (_project, scope, source) => {
    const target = scopeOf(scope);
    if (target) target.sources = target.sources.filter((entry) => entry.source !== source);
    return Promise.resolve({ change: 'removed', source });
  },
};

export const claimBackendDemo = {
  state: signal<DemoState>('several'),
  dialog: signal<ClaimBackendDialogKind>('add'),
  event: signal(''),
};
const controller = createClaimBackendSettings({
  project: () => ({ id: 'demo' }),
  transport: () => transport,
  confirm: () => Promise.resolve(true),
  notify: (message) => {
    claimBackendDemo.event.value = message;
  },
});

const STATES: Record<
  'several' | 'empty' | 'loading' | 'failed',
  { label: string; list?: ClaimBackendList; error?: string }
> = {
  several: { label: 'Several Backends' },
  empty: { label: 'Nothing Configured', list: EMPTY },
  loading: { label: 'Loading' },
  failed: { label: 'Read Failed', error: 'The server is unreachable.' },
};
type DemoState = keyof typeof STATES;

/** The Claim backends entry's fixed dialog, opened from the dialog entry's trigger. */
export const fixedClaimBackendDialog = signal<ClaimBackendDialogState | undefined>(undefined);
export const CLAIM_BACKEND_DEMO_DIALOGS: Record<ClaimBackendDialogKind, string> = {
  add: 'Add Backend',
  'bind-namespace': 'Bind Namespace',
  'bind-source': 'Bind Source',
  'import-key': 'Import Key',
};

/** Several backends, static, for the SettingsWorkspace demo. */
export function claimBackendSettingsWorkspaceFixture(): ClaimBackendSettingsProps {
  return { list: demoList() };
}

export function resetClaimBackendSettingsDemo(): void {
  claimBackendDemo.state.value = 'several';
  claimBackendDemo.dialog.value = 'add';
  claimBackendDemo.event.value = '';
  fixedClaimBackendDialog.value = undefined;
  server = demoList();
  controller.reset();
  void controller.refresh();
}

function ClaimBackendSettingsSettings() {
  return (
    <DemoSettingsForm settings="claim-backend-settings">
      <Select
        name="state"
        label="State"
        value={claimBackendDemo.state.value}
        choices={Object.entries(STATES).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings page; in Several Backends its menus and dialogs work as in the app. */
function ClaimBackendSettingsDemo() {
  const state: { list?: ClaimBackendList; error?: string } = STATES[claimBackendDemo.state.value];
  const live = claimBackendDemo.state.value === 'several',
    view = live
      ? controller.view('demo')
      : {
          ...(state.list ? { list: state.list } : {}),
          ...(state.error ? { error: state.error, failed: 'read' as const } : {}),
        };
  return (
    <>
      <CatalogExample label="Claim Backends" viewport={{ width: 'full' }}>
        <Button action={CLAIM_BACKEND_ACTIONS.addClaimBackend.value}>Add Backend…</Button>
        <ClaimBackendSettings {...view} />
        {live && <ClaimBackendDialog state={controller.dialog.value} list={controller.view('demo').list} />}
      </CatalogExample>
      <DemoEvent>{claimBackendDemo.event.value}</DemoEvent>
    </>
  );
}

function wireClaimBackendSettingsDemo(root: HTMLElement): () => void {
  const scope = createScope();
  const fixed = () => fixedClaimBackendDialog.value !== undefined;
  void controller.refresh();
  scope.add(
    wireClaimBackendSettings(root, {
      open: controller.open,
      test: (id) => void controller.test(id),
      generateKey: (id) => void controller.generateKey(id),
      remove: (scopeName, id) => void controller.remove(scopeName, id),
      unbindNamespace: (scopeName, namespace) => void controller.unbindNamespace(scopeName, namespace),
      unbindSource: (scopeName, source) => void controller.unbindSource(scopeName, source),
      changeDraft: (form) => {
        const open = fixedClaimBackendDialog.value;
        if (open) {
          const kind = form.get('claim-backend-kind');
          const draftScope = form.get('claim-backend-scope') === 'machine' ? 'machine' : 'project';
          fixedClaimBackendDialog.value = {
            ...open,
            draft: {
              ...open.draft,
              scope: draftScope,
              ...(typeof kind === 'string' && kind ? { kind: kind as typeof open.draft.kind } : {}),
            },
          };
        } else controller.changeDraft(form);
      },
      submit: (form) => {
        if (fixed()) {
          fixedClaimBackendDialog.value = undefined;
          claimBackendDemo.event.value = 'Submit: writes through the same workflow as hotsheet-cli resource.';
        } else void controller.submit(form);
      },
      cancel: () => {
        if (fixed()) fixedClaimBackendDialog.value = undefined;
        else controller.cancel();
      },
      retry: () => {
        claimBackendDemo.event.value = 'Retry: reads the backends again.';
      },
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="claim-backend-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(STATES, value)) claimBackendDemo.state.value = value as DemoState;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Claim backends (HS2-VXGJTD); its dialog entry is claim-backend-dialog-demo.tsx. */
export const demoModule: DemoModule = {
  entries: {
    'claim-backend-settings': {
      catalogExamples: true,
      Demo: ClaimBackendSettingsDemo,
      Settings: ClaimBackendSettingsSettings,
      reset: resetClaimBackendSettingsDemo,
    },
  },
  wire: wireClaimBackendSettingsDemo,
};
