import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { SettingProvenance, SettingScope } from '../api';
import { DEFAULT_TICKET_CATEGORIES } from '../components/category-presentation';
import { TicketGuidanceDialog } from '../components/ticket-guidance-dialog';
import { TicketGuidanceSettings } from '../components/ticket-guidance-settings';
import { wireTicketGuidanceSettings } from '../components/ticket-guidance-settings-interactions';
import { createTicketGuidanceSettings, type TicketGuidanceDialogState } from '../features/ticket-guidance-settings';
import { TICKET_GUIDANCE_ACTIONS } from '../interaction-attrs/ticket-guidance';
import { AUTO_CONTEXT_KEY, type TicketGuidanceEntry, ticketGuidanceRows } from '../ticket-guidance';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

const BUILT_IN_BUG: TicketGuidanceEntry = {
  type: 'category',
  key: 'bug',
  text: 'Reproduce the bug first, then fix the root cause.',
};
/** Synthetic built-in guidance, shortened from the server's `auto_context::defaults()` (HS2-6HNKGA). */
const BUILT_IN: TicketGuidanceEntry[] = [
  { type: 'category', key: 'task', text: 'Make sure you understand the surrounding context before starting.' },
  { type: 'category', key: 'feature', text: 'Understand the existing architecture before implementing.' },
  BUILT_IN_BUG,
  { type: 'category', key: 'investigation', text: 'Investigate and write up your findings.' },
  { type: 'category', key: 'requirement_change', text: 'Update the requirements docs in the same change.' },
  { type: 'category', key: 'issue', text: 'Clarify the problem and its impact before acting.' },
  { type: 'category', key: 'concept', text: 'Explore multiple directions before converging.' },
];
const SHARED_BUG: TicketGuidanceEntry = {
  type: 'category',
  key: 'bug',
  text: 'Reproduce with synthetic data first. Add a regression test at the layer where the defect lives.',
};
/** Synthetic layers: a shared Bug override, a local Task, Investigation off, and two tags. */
const LAYERS: Record<SettingScope, TicketGuidanceEntry[] | null> = {
  global: [{ type: 'tag', key: 'migration', text: 'Keep old files readable and make the migration idempotent.' }],
  shared: [
    SHARED_BUG,
    { type: 'category', key: 'investigation', text: '' },
    { type: 'tag', key: 'security', text: 'Name the trust boundary the change touches.' },
  ],
  local: [{ type: 'category', key: 'task', text: 'Keep the change small and file a follow-up for the rest.' }],
};
export const TICKET_GUIDANCE_DEMO_MACHINE = 'studio-mac';

function provenanceOf(layers: Record<SettingScope, TicketGuidanceEntry[] | null>): SettingProvenance {
  const source = (['local', 'shared', 'global'] as const).find((scope) => layers[scope] !== null) ?? null;
  return {
    key: AUTO_CONTEXT_KEY,
    scopes: ['global', 'shared', 'local'],
    default_scope: 'shared',
    effective: source ? layers[source] : null,
    source,
    layers: { global: layers.global, shared: layers.shared, local: layers.local },
    built_in: BUILT_IN,
  };
}
const EMPTY = { global: null, shared: null, local: null };

/** A configured project, static, for other demos that show the page (HS2-6HNKGA). */
export function ticketGuidanceDemoProvenance(): SettingProvenance {
  return provenanceOf(LAYERS);
}

const STATES = {
  configured: { label: 'Configured', layers: LAYERS },
  builtIn: { label: 'Built-In Only', layers: EMPTY },
  loading: { label: 'Loading', layers: undefined },
  failed: { label: 'Read Failed', layers: LAYERS, error: 'The server is unreachable.' },
} as const satisfies Record<
  string,
  { label: string; layers?: Record<SettingScope, TicketGuidanceEntry[] | null>; error?: string }
>;
type DemoState = keyof typeof STATES;

/** The production controller over an in-memory server, so the demo's actions behave as shipped. */
let server: Record<SettingScope, TicketGuidanceEntry[] | null> = structuredClone(LAYERS);
const demoClient = {
  settingsProvenance: () => Promise.resolve([provenanceOf(server)]),
  saveSettingScope: (_project: string, _key: string, scope: SettingScope, value: unknown) => {
    server = { ...server, [scope]: value as TicketGuidanceEntry[] };
    return Promise.resolve(provenanceOf(server));
  },
  resetSettingScope: (_project: string, _key: string, scope: SettingScope) => {
    server = { ...server, [scope]: null };
    return Promise.resolve(provenanceOf(server));
  },
};
export const ticketGuidanceDemo = {
  state: signal<DemoState>('configured'),
  dialog: signal<TicketGuidanceDemoDialog>('edit'),
  event: signal(''),
};
const controller = createTicketGuidanceSettings({
  client: () => demoClient,
  categories: () => DEFAULT_TICKET_CATEGORIES,
  machine: () => TICKET_GUIDANCE_DEMO_MACHINE,
  confirm: () => Promise.resolve(true),
  sharedWrite: () => {
    ticketGuidanceDemo.event.value = 'Saved to Shared with project; the app toasts that teammates get it after a push.';
  },
});

let session = 0;
function dialogState(state: Omit<TicketGuidanceDialogState, 'projectId' | 'session' | 'scopes'>) {
  return { projectId: 'demo', session: ++session, scopes: ['global', 'shared', 'local'] as const, ...state };
}
/** The Edit Guidance / Add Tag Guidance entry's fixed states (ticket-guidance-dialog-demo.tsx). */
export const TICKET_GUIDANCE_DEMO_DIALOGS = {
  edit: {
    label: 'Edit Bug Guidance',
    state: () =>
      dialogState({
        kind: 'category',
        key: 'bug',
        label: 'Bug',
        draft: { tag: 'bug', text: SHARED_BUG.text, scope: 'shared' },
        builtIn: BUILT_IN_BUG.text,
        resetTo: 'Built-in',
      }),
  },
  add: {
    label: 'Add Tag Guidance',
    state: () => dialogState({ kind: 'tag', draft: { tag: '', text: '', scope: 'shared' } }),
  },
  duplicate: {
    label: 'Duplicate Tag',
    state: () =>
      dialogState({
        kind: 'tag',
        draft: { tag: 'Security', text: '', scope: 'shared' },
        problem: 'security already has guidance, shared with the project. Edit that entry instead.',
      }),
  },
  error: {
    label: 'Server Error',
    state: () => ({
      ...TICKET_GUIDANCE_DEMO_DIALOGS.edit.state(),
      error: 'auto_context: tag "security" has more than one entry',
    }),
  },
} as const;
export type TicketGuidanceDemoDialog = keyof typeof TICKET_GUIDANCE_DEMO_DIALOGS;
/** The dialog entry's fixed dialog; the page's dialog controls close it. */
export const fixedTicketGuidanceDialog = signal<TicketGuidanceDialogState | undefined>(undefined);

export function resetTicketGuidanceSettingsDemo(root?: ParentNode): void {
  ticketGuidanceDemo.state.value = 'configured';
  ticketGuidanceDemo.event.value = '';
  server = structuredClone(LAYERS);
  controller.clear();
  void controller.refresh('demo');
  if (root) syncSettingsControls(root, 'ticket-guidance-settings', { values: { state: 'configured' } });
}

export function TicketGuidanceSettingsSettings() {
  return (
    <DemoSettingsForm settings="ticket-guidance-settings">
      <Select
        name="state"
        label="State"
        value={ticketGuidanceDemo.state.value}
        choices={Object.entries(STATES).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings page; in Configured its rows, menus and Add Tag Guidance… dialog work as in the app. */
export function TicketGuidanceSettingsDemo() {
  const state: { layers?: Record<SettingScope, TicketGuidanceEntry[] | null>; error?: string } =
      STATES[ticketGuidanceDemo.state.value],
    live = ticketGuidanceDemo.state.value === 'configured',
    view = live
      ? { ...controller.view('demo'), rows: controller.rows('demo') }
      : {
          rows: state.layers ? ticketGuidanceRows(provenanceOf(state.layers), DEFAULT_TICKET_CATEGORIES) : undefined,
          ...(state.error ? { error: state.error, failed: 'read' as const } : {}),
        };
  return (
    <>
      <CatalogExample label="Ticket Guidance" viewport={{ width: 'full' }}>
        <Button action={TICKET_GUIDANCE_ACTIONS.addTagGuidance.value}>Add Tag Guidance…</Button>
        <TicketGuidanceSettings {...view} machine={TICKET_GUIDANCE_DEMO_MACHINE} />
        {live && <TicketGuidanceDialog state={controller.dialog.value} machine={TICKET_GUIDANCE_DEMO_MACHINE} />}
      </CatalogExample>
      <DemoEvent>{ticketGuidanceDemo.event.value}</DemoEvent>
    </>
  );
}

function wireTicketGuidanceSettingsDemo(root: HTMLElement): () => void {
  const scope = createScope();
  const report = (message: string) => {
    ticketGuidanceDemo.event.value = message;
  };
  const inFixed = () => fixedTicketGuidanceDialog.value !== undefined;
  void controller.refresh('demo');
  scope.add(
    wireTicketGuidanceSettings(root, {
      addTag: () => {
        controller.addTag('demo');
      },
      edit: (kind, key) => {
        controller.edit('demo', kind, key);
      },
      turnOff: (kind, key) => {
        void controller.turnOff('demo', kind, key).then(() => {
          report(`Turned off ${key} guidance.`);
        });
      },
      reset: (kind, key) => {
        void controller.reset('demo', kind, key).then(() => {
          report(`Reset ${key} guidance.`);
        });
      },
      remove: (key) => {
        void controller.remove('demo', key).then(() => {
          report(`Deleted ${key} tag guidance.`);
        });
      },
      changeDraft: (form) => {
        if (inFixed()) return;
        controller.changeDraft(form);
      },
      submit: (form) => {
        if (inFixed()) {
          fixedTicketGuidanceDialog.value = undefined;
          report('Save Guidance: writes the chosen scope’s guidance list.');
        } else void controller.submit(form);
      },
      cancel: () => {
        if (inFixed()) fixedTicketGuidanceDialog.value = undefined;
        else controller.cancel();
      },
      resetFromDialog: () => {
        if (inFixed()) {
          fixedTicketGuidanceDialog.value = undefined;
          report('Reset to Built-in: removes this entry from its scope.');
        } else void controller.resetFromDialog();
      },
      retry: () => {
        report('Retry: reads the guidance again.');
      },
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="ticket-guidance-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(STATES, value)) ticketGuidanceDemo.state.value = value as DemoState;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Ticket guidance (HS2-6HNKGA); its dialog entry is ticket-guidance-dialog-demo.tsx. */
export const demoModule: DemoModule = {
  entries: {
    'ticket-guidance-settings': {
      catalogExamples: true,
      Demo: TicketGuidanceSettingsDemo,
      Settings: TicketGuidanceSettingsSettings,
      reset: resetTicketGuidanceSettingsDemo,
    },
  },
  wire: wireTicketGuidanceSettingsDemo,
};
