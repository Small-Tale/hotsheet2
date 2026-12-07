import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import type { AutomationRule } from '../api';
import { automationDraftFromRule, emptyAutomationDraft } from '../automation-rules';
import { AutomationRuleDialog } from '../components/automation-rule-dialog';
import { AutomationSettings, type AutomationSettingsProps } from '../components/automation-settings';
import { wireAutomationSettings } from '../components/automation-settings-interactions';
import { type AutomationRuleDialogState, createAutomationRulesSettings } from '../features/automation-rules-settings';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

/** Synthetic rules and commands for Project Settings › Automation (HS2-Q60S9A). */
const RULES: AutomationRule[] = [
  {
    id: 'split-ux-review-a1b2',
    name: 'Split UX review captures',
    enabled: true,
    when: 'tag:ux-review',
    action: { kind: 'session', command_id: 'cmd-ux', mode: 'background' },
  },
  {
    id: 'triage-bugs-c3d4',
    name: 'Triage incoming bugs',
    enabled: true,
    when: 'type:bug AND NOT has:group',
    action: {
      kind: 'instructions',
      instructions: 'Set priority from the impact described. Add needs-repro when there are no steps.',
      mode: 'background',
    },
    ai_tool: 'claude',
  },
  {
    id: 'backlog-features-e5f6',
    name: 'Backlog feature requests',
    enabled: false,
    when: 'type:feature',
    action: { kind: 'instructions', instructions: 'Move to Backlog unless it is a regression.', mode: 'terminal' },
  },
];
const COMMANDS = [
  { id: 'cmd-ux', title: 'Process UX review intake' },
  { id: 'cmd-queue', title: 'Work the Up Next queue' },
];
const TOOLS = [
  { id: 'claude', display_name: 'Claude Code' },
  { id: 'codex', display_name: 'Codex' },
];
const STATES = {
  several: { label: 'Several Rules', rules: RULES, builtIn: true },
  builtIn: { label: 'Built-In Rule Only', rules: [], builtIn: true },
  empty: { label: 'No Rules (Grouping Off)', rules: [], builtIn: false },
  loading: { label: 'Loading', rules: undefined, builtIn: true },
  failed: { label: 'Read Failed', rules: RULES, builtIn: true, error: 'The server is unreachable.' },
} as const satisfies Record<
  string,
  { label: string; rules?: readonly AutomationRule[]; builtIn: boolean; error?: string }
>;
type DemoState = keyof typeof STATES;

/** Several rules, static, for the SettingsWorkspace demo's Automation category (HS2-ECXFFG). */
export function automationSettingsWorkspaceFixture(): AutomationSettingsProps {
  return { rules: RULES, commands: COMMANDS };
}

const DIALOGS = {
  instructions: {
    label: 'Instructions Rule',
    state: () => dialogState(RULES[1].id, automationDraftFromRule(RULES[1])),
  },
  session: { label: 'Session Rule', state: () => dialogState(RULES[0].id, automationDraftFromRule(RULES[0])) },
  new: { label: 'New Rule', state: () => dialogState(undefined, emptyAutomationDraft()) },
  error: {
    label: 'Server Error',
    state: () => ({
      ...dialogState(RULES[1].id, automationDraftFromRule(RULES[1])),
      error: 'rule `triage-bugs-c3d4` instructions exceed 4000 characters',
    }),
  },
} as const;
type DemoDialog = keyof typeof DIALOGS;

const openDialog = action('demo-open-automation-rule-dialog');
let session = 0;
function dialogState(ruleId: string | undefined, draft: AutomationRuleDialogState['draft']): AutomationRuleDialogState {
  return { projectId: 'demo', session: ++session, ...(ruleId ? { ruleId } : {}), draft };
}

/** The production controller over an in-memory server, so the demo's commands behave as shipped. */
let server: AutomationRule[] = [...RULES];
const controller = createAutomationRulesSettings({
  project: () => ({ id: 'demo' }),
  read: () => Promise.resolve(server),
  write: (_project, rules) => {
    server = [...rules];
    return Promise.resolve(server);
  },
  confirm: () => Promise.resolve(true),
});

export const automationSettingsDemo = {
  state: signal<DemoState>('several'),
  dialog: signal<DemoDialog>('instructions'),
  builtIn: signal(true),
  event: signal(''),
};

export function resetAutomationSettingsDemo(root?: ParentNode): void {
  automationSettingsDemo.state.value = 'several';
  automationSettingsDemo.dialog.value = 'instructions';
  automationSettingsDemo.builtIn.value = true;
  automationSettingsDemo.event.value = '';
  server = [...RULES];
  controller.reset();
  void controller.refresh();
  if (root) syncSettingsControls(root, 'automation-settings', { values: { state: 'several' } });
}

export function AutomationSettingsSettings() {
  return (
    <DemoSettingsForm settings="automation-settings">
      <Select
        name="state"
        label="State"
        value={automationSettingsDemo.state.value}
        choices={Object.entries(STATES).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings page; in Several Rules its switches, menus and New Rule… dialog work as in the app. */
export function AutomationSettingsDemo() {
  const state: { rules?: readonly AutomationRule[]; builtIn: boolean; error?: string } =
    STATES[automationSettingsDemo.state.value];
  const live = automationSettingsDemo.state.value === 'several',
    view = live ? controller.view('demo') : { rules: state.rules, ...(state.error ? { error: state.error } : {}) };
  return (
    <>
      <CatalogExample label="Automation" viewport={{ width: 'full' }}>
        <Button action={AUTOMATION_ACTIONS.newAutomationRule.value}>New Rule…</Button>
        <AutomationSettings
          {...view}
          {...(state.error ? { failed: 'read' as const } : {})}
          commands={COMMANDS}
          {...(state.builtIn
            ? { builtIn: { checked: automationSettingsDemo.builtIn.value, readError: '', saveError: '' } }
            : {})}
        />
        {live && <AutomationRuleDialog state={controller.dialog.value} commands={COMMANDS} aiTools={TOOLS} />}
      </CatalogExample>
      <DemoEvent>{automationSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

export function AutomationRuleDialogSettings() {
  return (
    <DemoSettingsForm settings="automation-rule-dialog">
      <Select
        name="dialog"
        label="Dialog"
        value={automationSettingsDemo.dialog.value}
        choices={Object.entries(DIALOGS).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

const fixedDialog = signal<AutomationRuleDialogState | undefined>(undefined);

/** Each dialog state, opened from a visible trigger; Cancel, Escape and Save Changes close it. */
export function AutomationRuleDialogDemo() {
  return (
    <>
      <CatalogExample label="Edit Automation Rule">
        <Button action={openDialog.value}>{`Open ${DIALOGS[automationSettingsDemo.dialog.value].label}…`}</Button>
        <div data-demo-automation-fixed="">
          <AutomationRuleDialog state={fixedDialog.value} commands={COMMANDS} aiTools={TOOLS} />
        </div>
      </CatalogExample>
      <DemoEvent>{automationSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

function wireAutomationSettingsDemo(root: HTMLElement): () => void {
  const scope = createScope();
  const report = (message: string) => {
    automationSettingsDemo.event.value = message;
  };
  const inFixed = () => fixedDialog.value !== undefined;
  void controller.refresh();
  scope.add(
    wireAutomationSettings(root, {
      newRule: () => {
        controller.openNew();
      },
      toggle: (rule, enabled) => {
        void controller.toggle(rule, enabled).then(() => {
          report(`${enabled ? 'Enabled' : 'Disabled'} ${rule}; the whole list was saved.`);
        });
      },
      edit: controller.edit,
      move: (rule, delta) => {
        void controller.move(rule, delta);
      },
      remove: (rule) => {
        void controller.remove(rule);
      },
      changeDraft: (form) => {
        if (inFixed()) {
          const open = fixedDialog.value;
          const kind = form.get('automation-then') === 'session' ? 'session' : 'instructions';
          if (open) fixedDialog.value = { ...open, draft: { ...open.draft, kind } };
        } else controller.changeDraft(form);
      },
      submit: (form) => {
        if (inFixed()) {
          fixedDialog.value = undefined;
          report('Save Changes: writes the whole rule list.');
        } else void controller.submit(form);
      },
      cancel: () => {
        if (inFixed()) fixedDialog.value = undefined;
        else controller.cancel();
      },
      removeFromDialog: () => {
        if (inFixed()) {
          fixedDialog.value = undefined;
          report('Delete Rule…: asks to confirm, then removes the rule.');
        } else void controller.removeFromDialog();
      },
      retry: () => {
        report('Retry: reads the rules again.');
      },
    }),
  );
  scope.add(
    delegate(root, 'change', NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets.selector, (_event, target) => {
      automationSettingsDemo.builtIn.value = (target as HTMLInputElement).checked;
      report(`Group new tickets ${automationSettingsDemo.builtIn.value ? 'on' : 'off'}.`);
    }),
  );
  scope.add(
    delegate(root, 'click', openDialog.selector, () => {
      fixedDialog.value = DIALOGS[automationSettingsDemo.dialog.value].state();
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="automation-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(STATES, value)) automationSettingsDemo.state.value = value as DemoState;
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="automation-rule-dialog"] [name="dialog"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(DIALOGS, value)) automationSettingsDemo.dialog.value = value as DemoDialog;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Automation and its Edit Automation Rule dialog (HS2-Q60S9A). */
export const demoModule: DemoModule = {
  entries: {
    'automation-settings': {
      catalogExamples: true,
      Demo: AutomationSettingsDemo,
      Settings: AutomationSettingsSettings,
      reset: resetAutomationSettingsDemo,
    },
    'automation-rule-dialog': {
      catalogExamples: true,
      Demo: AutomationRuleDialogDemo,
      Settings: AutomationRuleDialogSettings,
      reset: () => {
        fixedDialog.value = undefined;
        automationSettingsDemo.dialog.value = 'instructions';
      },
    },
  },
  wire: wireAutomationSettingsDemo,
};
