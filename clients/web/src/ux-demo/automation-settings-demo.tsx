import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { AutomationBuiltInRule, AutomationRule } from '../api';
import { automationDraftFromBuiltIn, automationDraftFromRule, emptyAutomationDraft } from '../automation-rules';
import {
  AUTOMATION_SETTINGS_PAGE,
  automationIdsByKind,
  automationSelectionIds,
  automationSelectionItem,
} from '../automation-selection';
import { AutomationRuleDialog } from '../components/automation-rule-dialog';
import { AutomationSettings, type AutomationSettingsProps } from '../components/automation-settings';
import { wireAutomationSettings } from '../components/automation-settings-interactions';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { createAutomationBuiltInsSettings } from '../features/automation-built-ins-settings';
import { type AutomationRuleDialogState, createAutomationRulesSettings } from '../features/automation-rules-settings';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { EMPTY_SETTINGS_SELECTION, pruneSettingsSelection, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

/** Synthetic rules and commands for Project Settings › Automation (HS2-Q60S9A). */
const RULES: [AutomationRule, AutomationRule, ...AutomationRule[]] = [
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
/** Hot Sheet's built-in rules as the server lists them (HS2-FK6PBA), with shortened synthetic instructions. */
export const AUTOMATION_DEMO_BUILT_INS: readonly AutomationBuiltInRule[] = [
  {
    id: 'built-in-ux-review-intake',
    name: 'UX review intake',
    then: 'turn each finding into its own ticket',
    when: 'tag:ux-review AND created-by:ux-review',
    instructions: 'Create one ticket per finding, then complete the intake.',
    enabled: false,
  },
  {
    id: 'built-in-choose-milestone',
    name: 'Choose a milestone',
    then: 'choose an open milestone whose goals fit',
    when: 'NOT has:milestone',
    instructions: 'Set the open milestone whose goals fit.',
    enabled: true,
  },
  {
    id: 'built-in-choose-priority',
    name: 'Choose a priority',
    then: 'pick a priority from what it asks and affects',
    when: 'priority:default',
    instructions: 'Pick the priority that fits, only when confident.',
    enabled: false,
  },
  {
    id: 'built-in-check-category',
    name: 'Check the category',
    then: 'correct a clearly wrong category',
    when: '',
    instructions: 'Correct a clearly wrong category.',
    enabled: false,
  },
  {
    id: 'built-in-find-related',
    name: 'Find duplicates and related tickets',
    then: 'list likely duplicates and related tickets in a note',
    when: '',
    instructions: 'List likely duplicates and related tickets in a note.',
    enabled: true,
  },
  {
    id: 'built-in-investigate',
    name: 'Investigate right away',
    then: 'do the investigation and file follow-up tickets',
    caution: 'This does the actual work, so it costs more than the other rules.',
    when: 'category:investigation',
    instructions: 'Do the investigation and file follow-up tickets.',
    enabled: false,
  },
];
const ALL_OFF = AUTOMATION_DEMO_BUILT_INS.map((rule) => ({ ...rule, enabled: false }));
export const AUTOMATION_DEMO_COMMANDS = [
  { id: 'cmd-ux', title: 'Process UX review intake' },
  { id: 'cmd-queue', title: 'Work the Up Next queue' },
];
export const AUTOMATION_DEMO_TOOLS = [
  { id: 'claude', display_name: 'Claude Code' },
  { id: 'codex', display_name: 'Codex' },
];
const STATES = {
  several: { label: 'Several Rules', rules: RULES, builtIn: true, builtIns: AUTOMATION_DEMO_BUILT_INS },
  builtIn: { label: 'Built-In Rules Only (All Off)', rules: [], builtIn: true, builtIns: ALL_OFF },
  saving: {
    label: 'Built-In Rule Saving',
    rules: RULES,
    builtIn: true,
    builtIns: AUTOMATION_DEMO_BUILT_INS,
    builtInsSaving: true,
  },
  empty: { label: 'No Rules (Grouping Off)', rules: [], builtIn: false, builtIns: [] },
  loading: { label: 'Loading', rules: undefined, builtIn: true },
  failed: {
    label: 'Read Failed',
    rules: RULES,
    builtIn: true,
    builtIns: AUTOMATION_DEMO_BUILT_INS,
    error: 'The server is unreachable.',
  },
} as const satisfies Record<
  string,
  {
    label: string;
    rules?: readonly AutomationRule[];
    builtIn: boolean;
    builtIns?: readonly AutomationBuiltInRule[];
    builtInsSaving?: boolean;
    error?: string;
  }
>;
type DemoState = keyof typeof STATES;

/** Several rules, static, for the SettingsWorkspace demo's Automation category (HS2-ECXFFG). */
export function automationSettingsWorkspaceFixture(): AutomationSettingsProps {
  return { rules: RULES, commands: AUTOMATION_DEMO_COMMANDS, builtInRules: AUTOMATION_DEMO_BUILT_INS };
}

export const AUTOMATION_DEMO_DIALOGS = {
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
export type AutomationDemoDialog = keyof typeof AUTOMATION_DEMO_DIALOGS;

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
let builtInServer: readonly AutomationBuiltInRule[] = AUTOMATION_DEMO_BUILT_INS;
const builtIns = createAutomationBuiltInsSettings({
  project: () => ({ id: 'demo' }),
  read: () => Promise.resolve(builtInServer),
  write: (_project, enabled) => {
    builtInServer = builtInServer.map((rule) => ({ ...rule, enabled: enabled.includes(rule.id) }));
    return Promise.resolve(builtInServer);
  },
});

export const automationSettingsDemo = {
  state: signal<DemoState>('several'),
  dialog: signal<AutomationDemoDialog>('instructions'),
  builtIn: signal(true),
  event: signal(''),
  /** The Several Rules example's selection and open menu (HS2-549969), over the production wiring. */
  selection: signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu: signal<TriggeredMenuState | undefined>(undefined),
};

/** The live example's selectable ids, in display order. */
const listedIds = () => automationSelectionIds(builtIns.view('demo').rules, controller.view('demo').rules);

/** The Edit Automation Rule entry's fixed dialog; the page's dialog controls close it (HS2-3QQK5Q). */
export const fixedAutomationRuleDialog = signal<AutomationRuleDialogState | undefined>(undefined);

export function resetAutomationSettingsDemo(root?: ParentNode): void {
  automationSettingsDemo.state.value = 'several';
  automationSettingsDemo.dialog.value = 'instructions';
  automationSettingsDemo.builtIn.value = true;
  automationSettingsDemo.event.value = '';
  automationSettingsDemo.selection.value = EMPTY_SETTINGS_SELECTION;
  automationSettingsDemo.menu.value = undefined;
  server = [...RULES];
  controller.reset();
  void controller.refresh();
  builtInServer = AUTOMATION_DEMO_BUILT_INS;
  builtIns.reset();
  void builtIns.refresh();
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

/**
 * The settings page; in Several Rules its selection, selection menu (Turn On, Turn Off, Edit…,
 * Customize…, Delete…), drag reorder and New Rule… dialog work as in the app (HS2-549969).
 */
export function AutomationSettingsDemo() {
  const state: {
    rules?: readonly AutomationRule[];
    builtIn: boolean;
    builtIns?: readonly AutomationBuiltInRule[];
    builtInsSaving?: boolean;
    error?: string;
  } = STATES[automationSettingsDemo.state.value];
  const live = automationSettingsDemo.state.value === 'several',
    view = live ? controller.view('demo') : { rules: state.rules, ...(state.error ? { error: state.error } : {}) },
    builtInView = live ? builtIns.view('demo') : { rules: state.builtIns, saving: state.builtInsSaving };
  return (
    <>
      <CatalogExample label="Automation" viewport={{ width: 'full' }}>
        <Button action={AUTOMATION_ACTIONS.newAutomationRule.value}>New Rule…</Button>
        <AutomationSettings
          {...view}
          {...(state.error ? { failed: 'read' as const } : {})}
          commands={AUTOMATION_DEMO_COMMANDS}
          {...(builtInView.rules ? { builtInRules: builtInView.rules } : {})}
          builtInsSaving={builtInView.saving ?? false}
          {...(live
            ? {
                selectedIds: pruneSettingsSelection(automationSettingsDemo.selection.value, listedIds()).ids,
                ...(automationSettingsDemo.menu.value ? { menu: automationSettingsDemo.menu.value } : {}),
              }
            : {})}
          {...(state.builtIn
            ? { builtIn: { checked: automationSettingsDemo.builtIn.value, readError: '', saveError: '' } }
            : {})}
        />
        {live && (
          <AutomationRuleDialog
            state={controller.dialog.value}
            commands={AUTOMATION_DEMO_COMMANDS}
            aiTools={AUTOMATION_DEMO_TOOLS}
          />
        )}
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
  const inFixed = () => fixedAutomationRuleDialog.value !== undefined;
  void controller.refresh();
  void builtIns.refresh();
  scope.add(
    wireAutomationSettings(root, {
      newRule: () => {
        controller.openNew();
      },
      setEnabled: (selectionIds, enabled) => {
        automationSettingsDemo.menu.value = undefined;
        const { builtIns: builtInIds, rules } = automationIdsByKind(selectionIds);
        void Promise.all([
          rules.length > 0 ? controller.setEnabled(rules, enabled) : undefined,
          builtInIds.length > 0 ? builtIns.setEnabled(builtInIds, enabled) : undefined,
        ]).then(() => {
          report(`Turned ${enabled ? 'on' : 'off'} ${selectionIds.join(', ')}.`);
        });
      },
      edit: (rule) => {
        automationSettingsDemo.menu.value = undefined;
        controller.edit(rule);
      },
      reorder: (sourceIds, target) => {
        void controller.reorder(sourceIds, target);
      },
      remove: (rule) => {
        automationSettingsDemo.menu.value = undefined;
        void controller.remove(rule);
      },
      changeDraft: (form) => {
        if (inFixed()) {
          const open = fixedAutomationRuleDialog.value;
          const kind = form.get('automation-then') === 'session' ? 'session' : 'instructions';
          if (open) fixedAutomationRuleDialog.value = { ...open, draft: { ...open.draft, kind } };
        } else controller.changeDraft(form);
      },
      submit: (form) => {
        if (inFixed()) {
          fixedAutomationRuleDialog.value = undefined;
          report('Save Changes: writes the whole rule list.');
        } else void controller.submit(form);
      },
      cancel: () => {
        if (inFixed()) fixedAutomationRuleDialog.value = undefined;
        else controller.cancel();
      },
      removeFromDialog: () => {
        if (inFixed()) {
          fixedAutomationRuleDialog.value = undefined;
          report('Delete Rule…: asks to confirm, then removes the rule.');
        } else void controller.removeFromDialog();
      },
      retry: () => {
        report('Retry: reads the rules again.');
      },
      customize: (rule) => {
        automationSettingsDemo.menu.value = undefined;
        const builtIn = builtIns.rule(rule);
        if (builtIn) controller.openNew(automationDraftFromBuiltIn(builtIn));
      },
    }),
  );
  // The production selection wiring over the demo's own selection and menu signals (HS2-549969).
  scope.add(
    wireSettingsSelection(root, {
      items: listedIds,
      selection: () => automationSettingsDemo.selection.value,
      select: (_page, next) => {
        automationSettingsDemo.selection.value = next;
      },
      openMenu: (_page, at) => {
        automationSettingsDemo.menu.value = at;
        revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
      },
      currentPage: () => AUTOMATION_SETTINGS_PAGE,
      open: (_page, id) => {
        const item = automationSelectionItem(id);
        if (item?.kind === 'rule') controller.edit(item.id);
      },
    }),
  );
  scope.add(
    wireContextMenuDismissal(root, [
      {
        surface: SETTINGS_SELECTION_MENU_SURFACE,
        isOpen: () => Boolean(automationSettingsDemo.menu.value),
        stateToken: () => automationSettingsDemo.menu.value,
        close: () => {
          automationSettingsDemo.menu.value = undefined;
        },
        hide: true,
      },
    ]),
  );
  scope.add(
    delegate(root, 'change', NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets.selector, (_event, target) => {
      automationSettingsDemo.builtIn.value = (target as HTMLInputElement).checked;
      report(`Group new tickets ${automationSettingsDemo.builtIn.value ? 'on' : 'off'}.`);
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="automation-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(STATES, value)) automationSettingsDemo.state.value = value as DemoState;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Automation (HS2-Q60S9A); its dialog entry is automation-rule-dialog-demo.tsx. */
export const demoModule: DemoModule = {
  entries: {
    'automation-settings': {
      catalogExamples: true,
      Demo: AutomationSettingsDemo,
      Settings: AutomationSettingsSettings,
      reset: resetAutomationSettingsDemo,
    },
  },
  wire: wireAutomationSettingsDemo,
};
