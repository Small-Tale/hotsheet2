import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { openPopupMenuAt } from '@kerfjs/ui/popup-menu';
import { attr, delegate, delegateCapture, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { wireKeyboardSettings } from '../components/keyboard-settings-interactions';
import {
  PERMISSION_RULE_BATCH_SIZE,
  type PermissionRuleEditorState,
  type PermissionRuleFilters,
  permissionRulesList,
} from '../components/permission-rules-settings';
import { type SettingsCategory } from '../components/settings-navigation';
import { TicketSourceSetupDialog } from '../components/ticket-source-setup-dialog';
import { trashDraftIsDirty, type TrashRetentionDraft, type TrashRetentionFeedback } from '../components/trash-settings';
import { wireTrashSettings } from '../components/trash-settings-interactions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { wireKeyboardContextMenu } from '../keyboard-context-menu';
import { type PermissionAutomationAction, type PermissionRule, permissionRuleKey } from '../permission-notifications';
import { createPermissionRuleEditorFocus } from '../permission-rule-editor-focus';
import { parseThemePreference } from '../theme-preference';
import { type DemoDevice, DeviceSetting } from './components/device-setting';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { DEMO_ACCOUNTS } from './fixtures';
import { syncSettingsControls } from './settings-controls';
import {
  changeDemoSwitchScenario,
  demoAutoGrouping,
  demoTerminalHistory,
  settingsWorkspaceKeyboard,
  settingsWorkspaceSettings,
} from './settings-workspace-demo';

export type TicketSourceScenario =
  | 'root'
  | 'signed-out'
  | 'accounts'
  | 'jira-account'
  | 'waiting'
  | 'authorized'
  | 'authorized-existing-default'
  | 'editing'
  | 'editing-shared'
  | 'editing-git'
  | 'editing-designated'
  | 'removing'
  | 'busy'
  | 'remote';
export const ticketSourceScenario = signal<TicketSourceScenario>('root');
/** Remote clients disable the host-only folder chooser (HS2-NWWF1Z). */
export const ticketSourceDevice = signal<DemoDevice>('host');

export function TicketSourceSetupDialogSettings() {
  return (
    <DemoSettingsForm settings="ticket-source-setup-dialog">
      <DeviceSetting value={ticketSourceDevice.value} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Restore the setup dialog's device setting (HS2-NWWF1Z). */
export function resetTicketSourceSetupDemo(root?: ParentNode): void {
  ticketSourceDevice.value = 'host';
  if (root) syncSettingsControls(root, 'ticket-source-setup-dialog', { values: { device: 'host' } });
}

export function TicketSourceSetupDialogDemo() {
  const scenario = ticketSourceScenario.value,
    editing = ['editing', 'editing-shared', 'removing', 'busy'].includes(scenario),
    // HS2-8QJ6W3, HS2-X76TFB: standalone and designated Git source locations.
    editingGit = scenario === 'editing-git' || scenario === 'editing-designated',
    gitSource = editingGit
      ? {
          connectionId: 'git-demo',
          name: 'HS2 git tickets',
          provider: 'git',
          capabilities: { native_store: true },
          locator: scenario === 'editing-designated' ? '/work/demo/tickets' : '/work/demo.hs2',
          default: true,
          color: '#3b82f6',
          ticketPrefix: 'HS2',
        }
      : undefined,
    connection = {
      id: 'github-main',
      provider: 'github',
      locator: 'small-tale/hotsheet2',
      name: 'Product issues',
      default: true,
      settings: {
        attachment_repo: 'small-tale/hotsheet-assets',
        attachment_folder: 'hotsheet-attachments',
        attachment_branch: 'main',
      },
      projects:
        scenario === 'editing-shared'
          ? [
              { id: 'demo', alias: 'Demo project' },
              { id: 'marketing', alias: 'marketing-site' },
            ]
          : [{ id: 'demo', alias: 'Demo project' }],
    };
  return (
    <>
      <CatalogExample label="Interactive">
        <TicketSourceSetupDialog
          project={{ id: 'demo', root: '/work/demo', name: 'Demo project', stores: [], needsTicketSetup: true }}
          providerKind={
            scenario === 'root' || scenario === 'remote' || editingGit
              ? undefined
              : scenario === 'jira-account'
                ? 'jira'
                : 'github'
          }
          providerConnections={editing ? [connection] : []}
          editingProviderId={editing ? connection.id : gitSource?.connectionId}
          editingGitSource={gitSource}
          removingProviderId={scenario === 'removing' ? connection.id : undefined}
          accounts={scenario === 'accounts' || scenario === 'jira-account' ? DEMO_ACCOUNTS : []}
          chosenAccount={scenario === 'jira-account' ? 'jira-token' : undefined}
          projectDefault
          hasProjectDefault={scenario === 'authorized-existing-default'}
          providerBusy={scenario === 'busy'}
          githubAuth={
            scenario === 'waiting'
              ? {
                  session: 'demo',
                  userCode: 'ABCD-EFGH',
                  verificationUri: 'https://github.com/login/device',
                  state: 'waiting',
                  copied: true,
                }
              : scenario === 'authorized' || scenario === 'authorized-existing-default' || editing
                ? {
                    session: 'demo',
                    userCode: 'ABCD-EFGH',
                    verificationUri: 'https://github.com/login/device',
                    state: 'authorized',
                    repositories: ['small-tale/hotsheet2', 'small-tale/hotsheet-assets'],
                    installations: [{ account: 'small-tale', selection: 'all' }],
                  }
                : undefined
          }
          createdGitTicketStore={scenario === 'remote' ? '/work/demo.hs2' : undefined}
          previewScenario={scenario}
          hostActionsAvailable={ticketSourceDevice.value === 'host'}
          navigation="none"
        />
      </CatalogExample>
    </>
  );
}

type TrashDemoExample = 'default' | 'unapplied' | 'refused' | 'leaving';
interface TrashDemoState {
  days: number;
  draft?: TrashRetentionDraft;
  feedback?: TrashRetentionFeedback;
}
const TRASH_DEMO_INITIAL: Record<TrashDemoExample, TrashDemoState> = {
  default: { days: 14 },
  unapplied: { days: 14, draft: { value: '7', purgeCount: 3 } },
  refused: {
    days: 14,
    draft: { value: '7', purgeCount: 3 },
    feedback: { saveError: 'Retention settings could not be saved. Try Apply Now again.' },
  },
  leaving: { days: 14, draft: { value: '7', purgeCount: 3 } },
};
/** Per-example fixture retention state, driven through production's wireTrashSettings helper (HS2-WFFDAA). */
export const trashDemo = signal<Record<TrashDemoExample, TrashDemoState>>(TRASH_DEMO_INITIAL);
export const TRASH_DEMO_EXAMPLE = attr<'data-demo-trash', TrashDemoExample>('data-demo-trash');
export const TRASH_DEMO_LEAVE = attr('data-action', 'demo-leave-trash-settings');

function trashDemoExample(element: Element): TrashDemoExample | undefined {
  return element.closest<HTMLElement>('[data-demo-trash]')?.dataset.demoTrash as TrashDemoExample | undefined;
}
function updateTrashDemo(element: Element, update: (state: TrashDemoState) => TrashDemoState) {
  const example = trashDemoExample(element);
  if (example) trashDemo.value = { ...trashDemo.value, [example]: update(trashDemo.value[example]) };
}
/** Fixture purge preview: the demo Trash holds 3 tickets older than 7 days and 5 older than 3. */
function trashDemoPurgeCount(value: string): number {
  const days = Number(value.trim());
  return !Number.isInteger(days) || days <= 0 ? 0 : days <= 3 ? 5 : days <= 7 ? 3 : 0;
}
function applyTrashDemo(state: TrashDemoState, value: string): TrashDemoState {
  const days = Number(value.trim());
  return Number.isInteger(days) && days > 0
    ? { days }
    : { ...state, feedback: { saveError: 'Enter a positive whole number of days.' } };
}

export const PERMISSION_RULES_DEMO_ORCHESTRATOR: PermissionRule = {
  project: 'checkout:demo',
  tool: 'Orchestrator',
  action: 'orchestrator:01ARZ3NDEKTSV4RRFFQ69G5FB0',
  exact_action: 'Create or change tickets in API',
  match_type: 'exact',
  description: 'Create or change tickets in API',
  decision: 'allow',
  scope: 'always',
  orchestrator: {
    rule_id: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
    owner_checkout_id: 'demo',
    owner_label: 'Demo Code Project',
    target_id: '01ARZ3NDEKTSV4RRFFQ69G5FAZ',
    target_label: 'API',
    action: 'tickets_write',
  },
};
export const PERMISSION_RULES_DEMO = [
  {
    project: 'checkout:demo',
    connection: 'hotsheet-drawer-chat-1',
    tool: 'Bash',
    action: `hmac-sha256:v2:${'a'.repeat(16)}:${'a'.repeat(56)}12345678`,
    description: 'Run npm unit tests',
    exact_action: 'npm run test:unit',
    decision: 'allow',
    scope: 'chat',
  },
  {
    project: 'checkout:demo',
    tool: 'WebFetch',
    action: `hmac-sha256:v2:${'b'.repeat(16)}:${'b'.repeat(56)}87654321`,
    exact_action: 'https://example.test/api/status',
    decision: 'allow',
    scope: 'session',
  },
  {
    project: 'checkout:demo',
    tool: 'Bash',
    action: `hmac-sha256:v2:${'c'.repeat(16)}:${'c'.repeat(56)}feedcafe`,
    description: 'Review Git changes',
    exact_action: 'git diff --stat',
    decision: 'deny',
    scope: 'always',
  },
  {
    project: 'checkout:demo',
    tool: 'Bash',
    action: `hmac-sha256:v2:${'d'.repeat(16)}:${'d'.repeat(56)}00000004`,
    exact_action:
      "zsh -ic 'npm run lint && npm run typecheck && npx playwright test tests/providers.spec.ts --workers=2 --reporter=line'",
    decision: 'allow',
    scope: 'always',
  },
  {
    project: 'checkout:demo',
    tool: 'WebFetch',
    action: `hmac-sha256:v2:${'e'.repeat(16)}:${'e'.repeat(56)}00000005`,
    exact_action: 'https://example.test/changelog',
    decision: 'deny',
    scope: 'session',
  },
  {
    project: '/work/demo.hs2',
    tool: 'Bash',
    action: `hmac-sha256:v2:${'f'.repeat(16)}:${'f'.repeat(56)}00000006`,
    exact_action: 'npm run build',
    decision: 'allow',
    scope: 'chat',
  },
] as const;

export const permissionRulesDemoDialog = signal<
  | {
      query: string;
      visibleCount: number;
      lifetime: PermissionRuleFilters['lifetime'];
      decision: PermissionRuleFilters['decision'];
      selected?: readonly string[];
      expandedActions?: readonly string[];
      selectionAnchor?: string;
      confirmingDelete?: boolean;
    }
  | undefined
>(undefined);
export const permissionRulesDemoRules = signal<PermissionRule[]>([...PERMISSION_RULES_DEMO]);
export const legacyPermissionDemoOpen = signal(false);
export const permissionRulesDemoEditor = signal<PermissionRuleEditorState | undefined>(undefined);
export const permissionRulesDemoPreview = signal<
  | {
      selected: readonly string[];
      expandedActions?: readonly string[];
      selectionAnchor?: string;
      confirmingDelete?: boolean;
    }
  | undefined
>(undefined);
const demoSelectionIsPreview = (target: Element) =>
  target.closest<HTMLElement>('[data-permission-selection-surface]')?.dataset.permissionSelectionSurface === 'preview';
function updateDemoSelection(
  target: Element,
  update: (state: {
    selected: readonly string[];
    expandedActions?: readonly string[];
    selectionAnchor?: string;
    confirmingDelete?: boolean;
  }) => {
    selected: readonly string[];
    expandedActions?: readonly string[];
    selectionAnchor?: string;
    confirmingDelete?: boolean;
  },
) {
  if (demoSelectionIsPreview(target)) {
    permissionRulesDemoPreview.value = update(permissionRulesDemoPreview.value ?? { selected: [] });
    return;
  }
  const dialog = permissionRulesDemoDialog.value;
  if (dialog)
    permissionRulesDemoDialog.value = { ...dialog, ...update({ ...dialog, selected: dialog.selected ?? [] }) };
}

export function resetTrashSettingsDemo() {
  trashDemo.value = TRASH_DEMO_INITIAL;
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireSetupSettingsDemo(root: HTMLElement): () => void {
  const editorFocus = createPermissionRuleEditorFocus(root);
  const demoListeners = createScope();
  let pendingEditorSave: ReturnType<typeof setTimeout> | undefined;
  demoListeners.add(editorFocus.dispose);
  demoListeners.add(() => {
    clearTimeout(pendingEditorSave);
    permissionRulesDemoEditor.value = undefined;
  });
  demoListeners.add(
    wireTrashSettings(root, {
      input: (value, field) => {
        updateTrashDemo(field, (state) => ({
          ...state,
          draft: { value, purgeCount: trashDemoPurgeCount(value) },
          feedback: undefined,
        }));
      },
      submit: (form) => {
        updateTrashDemo(form, (state) => applyTrashDemo(state, state.draft?.value ?? String(state.days)));
      },
      applyLeaving: (control) => {
        updateTrashDemo(control, (state) => applyTrashDemo(state, state.draft?.value ?? String(state.days)));
      },
      revert: (control) => {
        updateTrashDemo(control, (state) => ({ days: state.days }));
      },
      dismissLeaving: (dialog) => {
        updateTrashDemo(dialog, (state) =>
          state.draft ? { ...state, draft: { ...state.draft, leaving: false } } : state,
        );
      },
    }),
  );
  // The stand-in for production's held navigation: leaving with a dirty draft raises the warning.
  demoListeners.add(
    delegate(root, 'click', TRASH_DEMO_LEAVE.selector, (_event, target) => {
      updateTrashDemo(target, (state) =>
        trashDraftIsDirty(state.days, state.draft) && state.draft
          ? { ...state, draft: { ...state.draft, leaving: true } }
          : state,
      );
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ticket-source-setup-dialog"] [name="device"]', (_event, target) => {
      ticketSourceDevice.value = (target as FormControl).value as DemoDevice;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-demo-ticket-source-scenario] [name="scenario"]', (_event, target) => {
      ticketSourceScenario.value = (target as FormControl).value as TicketSourceScenario;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="settings-workspace"] [name="workspace-category"]', (_event, target) => {
      settingsWorkspaceSettings.category.value = (target as FormControl).value as SettingsCategory;
    }),
  );
  // HS2-0DST65: the Keyboard category runs production's shortcut editor on its own in-memory state.
  demoListeners.add(
    wireKeyboardSettings(root, {
      overrides: settingsWorkspaceKeyboard.overrides,
      capturingId: settingsWorkspaceKeyboard.capturingId,
      apple: () => true,
      within: '[data-settings-workspace-demo]',
      persist: () => {
        // Demo rebindings stay in memory; nothing reaches device storage (HS2-0DST65).
      },
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="settings-workspace"] [name="workspace-switch-scenario"]',
      (_event, target) => {
        const value = (target as FormControl).value;
        if (value === 'available' || value === 'read-refused' || value === 'save-refused')
          changeDemoSwitchScenario(value);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      `[data-component="settings-workspace"] ${COMMANDS_AND_AI_ACTIONS.toggleGlobalShellHistory.selector}`,
      (_event, target) => {
        void demoTerminalHistory.save((target as HTMLInputElement).checked);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      `[data-component="settings-workspace"] ${COMMANDS_AND_AI_ACTIONS.chooseTheme.selector}`,
      (_event, target) => {
        settingsWorkspaceSettings.theme.value = parseThemePreference((target as HTMLInputElement).value);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      `[data-component="settings-workspace"] ${COMMANDS_AND_AI_ACTIONS.toggleLoadingActivity.selector}`,
      (_event, target) => {
        settingsWorkspaceSettings.showLoadingActivity.value = (target as HTMLInputElement).checked;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      `[data-component="settings-workspace"] ${NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets.selector}`,
      (_event, target) => {
        void demoAutoGrouping.save((target as HTMLInputElement).checked);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="settings-workspace"] [name="workspace-guidance-source"]',
      (_event, target) => {
        settingsWorkspaceSettings.guidanceSource.value = (target as FormControl).value as 'empty' | 'registered';
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="settings-workspace"] [name="workspace-permission-action"]',
      (_event, target) => {
        settingsWorkspaceSettings.permissionAction.value = (target as FormControl).value as PermissionAutomationAction;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRules.selector}`,
      () => {
        permissionRulesDemoDialog.value = {
          query: '',
          visibleCount: PERMISSION_RULE_BATCH_SIZE,
          lifetime: 'permanent',
          decision: 'allow',
          selected: permissionRulesDemoPreview.value?.selected ?? [],
          expandedActions: permissionRulesDemoPreview.value?.expandedActions,
        };
        permissionRulesDemoPreview.value = undefined;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-migration] ${NOTIFICATIONS_AND_LINKS_ACTIONS.openLegacyPermissionDiscard.selector}`,
      () => {
        legacyPermissionDemoOpen.value = true;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-migration] ${NOTIFICATIONS_AND_LINKS_ACTIONS.closeLegacyPermissionDiscard.selector}`,
      () => {
        legacyPermissionDemoOpen.value = false;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-migration] ${NOTIFICATIONS_AND_LINKS_ACTIONS.applyLegacyPermissionDiscard.selector}`,
      () => {
        legacyPermissionDemoOpen.value = false;
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'input', '[data-demo-permission-rules] [name="permission-rule-search"]', (_event, target) => {
      const state = permissionRulesDemoDialog.value;
      if (!state) return;
      permissionRulesDemoDialog.value = {
        ...state,
        query: (target as FormControl).value,
        visibleCount: PERMISSION_RULE_BATCH_SIZE,
        selectionAnchor: undefined,
        confirmingDelete: false,
      };
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.filterPermissionRuleLifetime.selector}`,
      (_event, target) => {
        const state = permissionRulesDemoDialog.value,
          lifetime = (target as HTMLElement).dataset.segmentValue;
        if (state && (lifetime === 'permanent' || lifetime === 'session'))
          permissionRulesDemoDialog.value = {
            ...state,
            lifetime,
            visibleCount: PERMISSION_RULE_BATCH_SIZE,
            selectionAnchor: undefined,
            confirmingDelete: false,
          };
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.filterPermissionRuleDecision.selector}`,
      (_event, target) => {
        const state = permissionRulesDemoDialog.value,
          decision = (target as HTMLElement).dataset.segmentValue;
        if (state && (decision === 'allow' || decision === 'deny'))
          permissionRulesDemoDialog.value = {
            ...state,
            decision,
            visibleCount: PERMISSION_RULE_BATCH_SIZE,
            selectionAnchor: undefined,
            confirmingDelete: false,
          };
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.loadMorePermissionRules.selector}`,
      () => {
        const state = permissionRulesDemoDialog.value;
        if (state)
          permissionRulesDemoDialog.value = {
            ...state,
            visibleCount: permissionRulesList(
              permissionRulesDemoRules.value,
              state.query,
              state.visibleCount + PERMISSION_RULE_BATCH_SIZE,
              state,
            ).visibleCount,
          };
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRuleEditor.selector}`,
      (_event, target) => {
        const key = (target as HTMLElement).getAttribute('data-rule-key');
        const rule = permissionRulesDemoRules.value.find((rule) => permissionRuleKey(rule) === key);
        if (rule?.exact_action) {
          editorFocus.remember(target as HTMLElement);
          permissionRulesDemoEditor.value = {
            ruleKey: key!,
            kind: rule.pattern?.kind ?? 'exact',
            expression: rule.pattern?.expression ?? rule.exact_action,
            busy: false,
          };
        }
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'dblclick',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.selectPermissionRuleRow.selector}`,
      (_event, target) => {
        const key = (target as HTMLElement).getAttribute('data-rule-key');
        const rule = permissionRulesDemoRules.value.find((item) => permissionRuleKey(item) === key);
        if (!rule?.exact_action || !key) return;
        editorFocus.remember(target as HTMLElement);
        permissionRulesDemoEditor.value = {
          ruleKey: key,
          kind: rule.pattern?.kind ?? 'exact',
          expression: rule.pattern?.expression ?? rule.exact_action,
          busy: false,
        };
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'contextmenu', '[data-demo-permission-rules] [data-permission-rule]', (event, target) => {
      if (target.getAttribute('data-rule-disabled') === 'true') return;
      const key = target.getAttribute('data-permission-rule');
      if (!key) return;
      event.preventDefault();
      if (target.getAttribute('data-rule-selected') !== 'true')
        updateDemoSelection(target, (state) => ({ ...state, selected: [key], selectionAnchor: key }));
      const { clientX, clientY } = event as MouseEvent;
      queueMicrotask(() => {
        const row = [...root.querySelectorAll<HTMLElement>('[data-demo-permission-rules] [data-permission-rule]')].find(
          (item) =>
            item.getAttribute('data-permission-rule') === key &&
            demoSelectionIsPreview(item) === demoSelectionIsPreview(target),
        );
        const menu = row?.querySelector<HTMLElement>('[data-permission-rule-menu]');
        if (menu) openPopupMenuAt(menu, clientX, clientY);
      });
    }),
  );
  // HS2-XT3BA1: the same shared keyboard menu helper as production's permission rules.
  demoListeners.add(
    wireKeyboardContextMenu(
      root,
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.selectPermissionRuleRow.selector}`,
      (target) => {
        const row = target.closest<HTMLElement>('[data-permission-rule]');
        const key = row?.getAttribute('data-permission-rule');
        if (!row || !key) return false;
        if (row.getAttribute('data-rule-selected') !== 'true')
          updateDemoSelection(row, (state) => ({ ...state, selected: [key], selectionAnchor: key }));
        const rect = target.getBoundingClientRect();
        queueMicrotask(() => {
          const current = [
            ...root.querySelectorAll<HTMLElement>('[data-demo-permission-rules] [data-permission-rule]'),
          ].find(
            (item) =>
              item.getAttribute('data-permission-rule') === key &&
              demoSelectionIsPreview(item) === demoSelectionIsPreview(row),
          );
          const menu = current?.querySelector<HTMLElement>('[data-permission-rule-menu]');
          if (menu) openPopupMenuAt(menu, rect.left + 20, rect.top + 20);
        });
        return true;
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.copyPermissionRuleAction.selector}`,
      (_event, target) => {
        const key = (target as HTMLElement).getAttribute('data-rule-key');
        const action = permissionRulesDemoRules.value.find((item) => permissionRuleKey(item) === key)?.exact_action;
        if (action) void navigator.clipboard.writeText(action);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.copySelectedPermissionRuleActions.selector}`,
      (_event, target) => {
        const state = demoSelectionIsPreview(target)
          ? permissionRulesDemoPreview.value
          : permissionRulesDemoDialog.value;
        const selected = new Set(state?.selected ?? []);
        const actions = permissionRulesList(permissionRulesDemoRules.value, '', PERMISSION_RULE_BATCH_SIZE)
          .matches.filter((item) => selected.has(permissionRuleKey(item)))
          .map((item) => item.exact_action)
          .filter((action): action is string => Boolean(action))
          .join('\n');
        if (actions) void navigator.clipboard.writeText(actions);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.changePermissionRuleEditorKind.selector}`,
      (_event, target) => {
        const kind = (target as HTMLElement).dataset.segmentValue,
          current = permissionRulesDemoEditor.value;
        if (current && !current.busy && (kind === 'exact' || kind === 'template' || kind === 'regex'))
          permissionRulesDemoEditor.value = { ...current, kind, error: undefined };
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'input',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_TARGETS.permissionRuleEditorPattern.selector}`,
      (_event, target) => {
        const current = permissionRulesDemoEditor.value;
        if (current && !current.busy)
          permissionRulesDemoEditor.value = {
            ...current,
            expression: (target as HTMLTextAreaElement).value,
            error: undefined,
          };
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.savePermissionRuleEditor.selector}`,
      () => {
        const current = permissionRulesDemoEditor.value;
        if (!current || current.busy) return;
        if (current.kind !== 'exact' && !current.expression.trim()) {
          permissionRulesDemoEditor.value = { ...current, error: 'Enter a reviewed pattern before saving.' };
          return;
        }
        const saving = { ...current, busy: true, error: undefined };
        permissionRulesDemoEditor.value = saving;
        pendingEditorSave = setTimeout(() => {
          pendingEditorSave = undefined;
          if (permissionRulesDemoEditor.value !== saving) return;
          permissionRulesDemoRules.value = permissionRulesDemoRules.value.map((rule) =>
            permissionRuleKey(rule) === current.ruleKey
              ? {
                  ...rule,
                  pattern:
                    current.kind === 'exact'
                      ? undefined
                      : { version: 1, kind: current.kind, expression: current.expression },
                  match_type: current.kind,
                }
              : rule,
          );
          permissionRulesDemoEditor.value = undefined;
          editorFocus.restore();
        }, 500);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.closePermissionRuleEditor.selector}`,
      () => {
        if (permissionRulesDemoEditor.value?.busy) return;
        permissionRulesDemoEditor.value = undefined;
        editorFocus.restore();
      },
    ),
  );
  demoListeners.add(
    delegateCapture(
      root,
      'kui-request-close',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_TARGETS.permissionRuleEditor.selector}`,
      (event) => {
        if (permissionRulesDemoEditor.value?.busy) {
          event.preventDefault();
          return;
        }
        permissionRulesDemoEditor.value = undefined;
        editorFocus.restore();
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.togglePermissionRuleAction.selector}`,
      (_event, target) => {
        const key = (target as HTMLElement).getAttribute('data-rule-key');
        if (!key) return;
        updateDemoSelection(target, (state) => {
          const expandedActions = new Set(state.expandedActions ?? []);
          if (expandedActions.has(key)) expandedActions.delete(key);
          else expandedActions.add(key);
          return { ...state, expandedActions: [...expandedActions] };
        });
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.selectPermissionRuleRow.selector}`,
      (event, target) => {
        const preview = demoSelectionIsPreview(target),
          state = preview ? (permissionRulesDemoPreview.value ?? { selected: [] }) : permissionRulesDemoDialog.value,
          key = (target as HTMLElement).getAttribute('data-rule-key');
        if (!state || !key) return;
        const dialog = permissionRulesDemoDialog.value,
          rows = (
            preview
              ? permissionRulesList(permissionRulesDemoRules.value, '', PERMISSION_RULE_BATCH_SIZE).rows.slice(0, 3)
              : permissionRulesList(
                  permissionRulesDemoRules.value,
                  dialog?.query ?? '',
                  dialog?.visibleCount ?? PERMISSION_RULE_BATCH_SIZE,
                  dialog,
                ).rows
          ).map(permissionRuleKey),
          index = rows.indexOf(key);
        if (index < 0) return;
        const pointer = event as MouseEvent,
          toggle = pointer.metaKey || pointer.ctrlKey,
          range = pointer.shiftKey,
          selected = new Set(toggle || range ? (state.selected ?? []) : []);
        if (range && state.selectionAnchor && rows.includes(state.selectionAnchor)) {
          const anchorIndex = rows.indexOf(state.selectionAnchor);
          for (const rowKey of rows.slice(Math.min(anchorIndex, index), Math.max(anchorIndex, index) + 1))
            selected.add(rowKey);
        } else if (toggle && selected.has(key)) selected.delete(key);
        else selected.add(key);
        updateDemoSelection(target, () => ({
          ...state,
          selected: [...selected],
          selectionAnchor: range && rows.includes(state.selectionAnchor ?? '') ? state.selectionAnchor : key,
          confirmingDelete: false,
        }));
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'keydown', '[data-demo-permission-rules] .permission-rules-settings__all', (event) => {
      const keyboard = event as KeyboardEvent;
      if (!(keyboard.metaKey || keyboard.ctrlKey) || keyboard.altKey || keyboard.key.toLowerCase() !== 'a') return;
      const state = permissionRulesDemoDialog.value;
      if (!state) return;
      keyboard.preventDefault();
      const selected = new Set(state.selected ?? []),
        rows = permissionRulesList(permissionRulesDemoRules.value, state.query, state.visibleCount, state).rows;
      for (const rule of rows) selected.add(permissionRuleKey(rule));
      permissionRulesDemoDialog.value = { ...state, selected: [...selected], confirmingDelete: false };
    }),
  );
  demoListeners.add(
    delegate(root, 'keydown', '[data-demo-permission-rules] .permission-rules-settings__recent', (event, target) => {
      const keyboard = event as KeyboardEvent;
      if (!(keyboard.metaKey || keyboard.ctrlKey) || keyboard.altKey || keyboard.key.toLowerCase() !== 'a') return;
      keyboard.preventDefault();
      const rows = permissionRulesList(permissionRulesDemoRules.value, '', PERMISSION_RULE_BATCH_SIZE).rows.slice(0, 3);
      updateDemoSelection(target, (state) => ({
        ...state,
        selected: [...new Set([...state.selected, ...rows.map(permissionRuleKey)])],
        confirmingDelete: false,
      }));
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.clearPermissionRuleSelection.selector}`,
      (_event, target) => {
        updateDemoSelection(target, (state) => ({
          ...state,
          selected: [],
          selectionAnchor: undefined,
          confirmingDelete: false,
        }));
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.editSelectedPermissionRules.selector}`,
      (_event, target) => {
        const decision = (target as HTMLElement).getAttribute('data-decision');
        if (decision !== 'allow' && decision !== 'deny') return;
        const state = demoSelectionIsPreview(target)
          ? permissionRulesDemoPreview.value
          : permissionRulesDemoDialog.value;
        if (!state) return;
        const selected = new Set(state.selected ?? []);
        permissionRulesDemoRules.value = permissionRulesDemoRules.value.map((rule) =>
          selected.has(permissionRuleKey(rule)) ? { ...rule, decision } : rule,
        );
        updateDemoSelection(target, (current) => ({ ...current, selected: [], selectionAnchor: undefined }));
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.changeSelectedPermissionRuleScope.selector}`,
      (_event, target) => {
        const scope = (target as HTMLElement).dataset.scope;
        if (scope !== 'session' && scope !== 'always') return;
        const state = demoSelectionIsPreview(target)
          ? permissionRulesDemoPreview.value
          : permissionRulesDemoDialog.value;
        if (!state) return;
        const selected = new Set(state.selected ?? []);
        permissionRulesDemoRules.value = permissionRulesDemoRules.value.map((rule) =>
          selected.has(permissionRuleKey(rule)) && rule.scope !== 'chat' ? { ...rule, scope } : rule,
        );
        updateDemoSelection(target, (current) => ({ ...current, selected: [], selectionAnchor: undefined }));
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.requestDeleteSelectedPermissionRules.selector}`,
      (_event, target) => {
        updateDemoSelection(target, (state) => ({ ...state, confirmingDelete: true }));
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.cancelDeleteSelectedPermissionRules.selector}`,
      (_event, target) => {
        updateDemoSelection(target, (state) => ({ ...state, confirmingDelete: false }));
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.confirmDeleteSelectedPermissionRules.selector}`,
      (_event, target) => {
        const state = demoSelectionIsPreview(target)
          ? permissionRulesDemoPreview.value
          : permissionRulesDemoDialog.value;
        if (!state?.confirmingDelete) return;
        const selected = new Set(state.selected ?? []);
        permissionRulesDemoRules.value = permissionRulesDemoRules.value.filter(
          (rule) => !selected.has(permissionRuleKey(rule)),
        );
        updateDemoSelection(target, (current) => ({ ...current, selected: [], confirmingDelete: false }));
        const dialog = permissionRulesDemoDialog.value;
        if (!demoSelectionIsPreview(target) && dialog)
          permissionRulesDemoDialog.value = {
            ...dialog,
            visibleCount: permissionRulesList(permissionRulesDemoRules.value, dialog.query, dialog.visibleCount, dialog)
              .visibleCount,
          };
      },
    ),
  );
  demoListeners.add(
    delegateCapture(
      root,
      'kui-request-close',
      '[data-demo-permission-rules] [data-dialog-component="permission-rules-dialog"]',
      () => {
        permissionRulesDemoDialog.value = undefined;
      },
    ),
  );
  return () => {
    demoListeners.dispose();
  };
}

/**
 * The ticket-source setup dialog's catalog entry over the demo connection fixtures (HS2-HMVBZW). Its
 * wiring also drives the settings pages split into their own modules (HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-source-setup-dialog': {
      catalogExamples: true,
      Demo: TicketSourceSetupDialogDemo,
      Settings: TicketSourceSetupDialogSettings,
      reset: resetTicketSourceSetupDemo,
    },
  },
  wire: wireSetupSettingsDemo,
};
