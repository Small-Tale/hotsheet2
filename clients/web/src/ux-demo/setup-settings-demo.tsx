import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { openPopupMenuAt } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { attr, delegate, delegateCapture, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { AccountsSettings } from '../components/accounts-settings';
import { draftFromDevelopmentReport } from '../components/development-strategy-settings-interactions';
import { KeyboardSettings } from '../components/keyboard-settings';
import {
  PERMISSION_RULE_BATCH_SIZE,
  type PermissionRuleEditorState,
  type PermissionRuleFilters,
  permissionRulesList,
  PermissionRulesSettings,
} from '../components/permission-rules-settings';
import { ProviderSetupForm } from '../components/provider-setup-form';
import { type SettingsCategory } from '../components/settings-navigation';
import { SettingsWorkspace } from '../components/settings-workspace';
import { TerminalMemorySettings } from '../components/terminal-memory-settings';
import { TicketSourceSetupDialog } from '../components/ticket-source-setup-dialog';
import { TicketSourcesSettings } from '../components/ticket-sources-settings';
import {
  trashDraftIsDirty,
  type TrashRetentionDraft,
  type TrashRetentionFeedback,
  TrashSettings,
} from '../components/trash-settings';
import { wireTrashSettings } from '../components/trash-settings-interactions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { type PermissionAutomationAction, type PermissionRule, permissionRuleKey } from '../permission-notifications';
import { createPermissionRuleEditorFocus } from '../permission-rule-editor-focus';
import { remoteProjectId } from '../remote-projects/identity';
import { parseThemePreference } from '../theme-preference';
import { automationSettingsWorkspaceFixture } from './automation-settings-demo';
import { type DemoDevice, DeviceSetting } from './components/device-setting';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { DEMO_DEVELOPMENT_REPORT, DevelopmentStrategySettingsDemo } from './development-strategy-settings-demo';
import { featureSettingsWorkspaceFixture } from './feature-settings-demo';
import { DEMO_ACCOUNTS, DEMO_PROJECT_SOURCES, DEMO_TERMINAL_LIMITS, DEMO_TERMINAL_LIMITS_CONFIGURED } from './fixtures';
import { milestoneSettingsWorkspaceFixture } from './milestone-settings-demo';
import { notificationSettingsWorkspaceFixture } from './notification-settings-demo';
import { orchestrationSettingsWorkspaceFixture } from './orchestration-settings-demo';
import { registeredProjectsSettingsWorkspaceFixture } from './registered-projects-settings-demo';
import { remoteDevicesSettingsWorkspaceFixture } from './remote-devices-settings-demo';
import { syncSettingsControls } from './settings-controls';
import {
  changeDemoSwitchScenario,
  demoAutoGrouping,
  demoTerminalHistory,
  resetSettingsWorkspaceDemo,
  SettingsWorkspaceSettings,
  settingsWorkspaceSettings,
} from './settings-workspace-demo';
import { ticketGroupSettingsWorkspaceFixture } from './ticket-group-settings-demo';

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

export function KeyboardSettingsDemo() {
  return (
    <CatalogExample label="Apple Keyboard">
      <KeyboardSettings overrides={{}} apple={true} />
    </CatalogExample>
  );
}

export function TicketSourceSetupDialogDemo() {
  const scenario = ticketSourceScenario.value,
    editing = ['editing', 'editing-shared', 'removing', 'busy'].includes(scenario),
    // HS2-8QJ6W3: a Git source's editor, with its ticket prefix.
    gitSource =
      scenario === 'editing-git'
        ? {
            connectionId: 'git-demo',
            name: 'HS2 git tickets',
            provider: 'git',
            locator: '/work/demo.hs2',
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
            scenario === 'root' || scenario === 'remote' || scenario === 'editing-git'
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

export function ProviderSetupFormDemo() {
  return (
    <CatalogExample label="GitHub, Authorized">
      <ProviderSetupForm
        kind="github"
        defaultChoice
        auth={{
          session: 'demo',
          userCode: 'ABCD-EFGH',
          verificationUri: 'https://github.com/login/device',
          state: 'authorized',
          repositories: ['small-tale/hotsheet2'],
        }}
      />
    </CatalogExample>
  );
}

export function TicketSourcesSettingsDemo() {
  return (
    <CatalogExample label="Connected Sources">
      <TicketSourcesSettings sources={DEMO_PROJECT_SOURCES} />
    </CatalogExample>
  );
}

export function AccountsSettingsDemo() {
  return (
    <>
      <CatalogExample label="Signed-In Accounts">
        <AccountsSettings accounts={DEMO_ACCOUNTS} signingOut={undefined} />
      </CatalogExample>
      <CatalogExample label="Server Unreachable">
        <AccountsSettings accounts={[]} error="Could not reach the Hot Sheet server." />
      </CatalogExample>
    </>
  );
}

export function SettingsWorkspaceDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'full' }}>
      <SettingsWorkspace
        category={settingsWorkspaceSettings.category.value}
        sources={{ sources: DEMO_PROJECT_SOURCES.slice(0, 1) }}
        accounts={{ accounts: DEMO_ACCOUNTS }}
        ai={{ tools: [], selection: { tool: 'codex' }, loading: false, message: '' }}
        guidance={{
          loading: false,
          message: '',
          query: '',
          repository: 'https://github.com/Small-Tale/ai-playbook.git',
          sourceRef: 'v1.2.0',
          sourceId: 'ai-playbook',
          ownerFilter: '',
          tagFilter: '',
          overview: {
            owner: 'builtin',
            explicit_selection: settingsWorkspaceSettings.guidanceSource.value === 'registered',
            default_repository: 'https://github.com/Small-Tale/ai-playbook.git',
            sources:
              settingsWorkspaceSettings.guidanceSource.value === 'registered'
                ? [
                    {
                      id: 'ai-playbook',
                      repository: 'https://github.com/Small-Tale/ai-playbook.git',
                      requested_ref: 'v1.2.0',
                      commit: '7cb9499a655a15213666d684a6659db43f840acf',
                      rules: [
                        {
                          name: 'hotsheet-visual-qa',
                          version: 2,
                          installed_version: 1,
                          description: 'Visual review of rendered changes',
                          owner: 'hotsheet',
                          tags: ['ui', 'testing'],
                          selected: true,
                        },
                      ],
                      skills: [{ name: 'example-skill', selected: false }],
                    },
                  ]
                : [],
          },
        }}
        commands={{ commands: [] }}
        lifecycle={{ days: 30 }}
        terminals={demoTerminalHistory.view()}
        terminalMemory={{ limits: DEMO_TERMINAL_LIMITS }}
        permissions={{
          automation: { action: settingsWorkspaceSettings.permissionAction.value, delayMs: 60_000 },
          delays: [0, 15_000, 60_000, 120_000],
        }}
        columns={{ hideVerified: false, autoGroup: demoAutoGrouping.view() }}
        developmentStrategy={{
          report: DEMO_DEVELOPMENT_REPORT,
          draft: draftFromDevelopmentReport(DEMO_DEVELOPMENT_REPORT),
        }}
        general={{
          showLoadingActivity: settingsWorkspaceSettings.showLoadingActivity.value,
          theme: settingsWorkspaceSettings.theme.value,
        }}
        keyboard={{ overrides: {}, apple: true }}
        // HS2-ECXFFG: each remaining category shows its own catalog entry's synthetic fixture.
        orchestration={orchestrationSettingsWorkspaceFixture()}
        milestones={milestoneSettingsWorkspaceFixture()}
        automation={automationSettingsWorkspaceFixture()}
        groups={ticketGroupSettingsWorkspaceFixture()}
        notifications={notificationSettingsWorkspaceFixture()}
        devices={remoteDevicesSettingsWorkspaceFixture()}
        projects={registeredProjectsSettingsWorkspaceFixture()}
        features={featureSettingsWorkspaceFixture()}
      />
    </CatalogExample>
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
const trashDemo = signal<Record<TrashDemoExample, TrashDemoState>>(TRASH_DEMO_INITIAL);
const TRASH_DEMO_EXAMPLE = attr<'data-demo-trash', TrashDemoExample>('data-demo-trash');
const TRASH_DEMO_LEAVE = attr('data-action', 'demo-leave-trash-settings');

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

const PERMISSION_RULES_DEMO_ORCHESTRATOR: PermissionRule = {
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
const PERMISSION_RULES_DEMO = [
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

const permissionRulesDemoDialog = signal<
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
const permissionRulesDemoRules = signal<PermissionRule[]>([...PERMISSION_RULES_DEMO]);
const legacyPermissionDemoOpen = signal(false);
const permissionRulesDemoEditor = signal<PermissionRuleEditorState | undefined>(undefined);
const permissionRulesDemoPreview = signal<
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

/** Remembered permission answers: Kerf ListHeader with empty, listed, and revoke-error states. */
export function PermissionRulesSettingsDemo() {
  const remote = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'demo');
  return (
    <>
      <CatalogExample label="No Remembered Answers">
        <PermissionRulesSettings rules={[]} />
      </CatalogExample>
      <CatalogExample label="Loading Remembered Answers">
        <PermissionRulesSettings rules={[]} loading />
      </CatalogExample>
      <CatalogExample label="Failed Initial Read and Retry">
        <PermissionRulesSettings rules={[]} message="Could not load remembered answers." refreshFailed />
      </CatalogExample>
      <CatalogExample label="Command Titles, Flowing Badges, and a Dedicated Reviewed-Match Dialog">
        <div data-demo-permission-rules>
          <PermissionRulesSettings
            rules={permissionRulesDemoRules.value}
            owner={{ id: remote, name: 'Studio · Demo Code Project', root: remote }}
            editor={permissionRulesDemoEditor.value}
            preview={permissionRulesDemoPreview.value}
            dialog={permissionRulesDemoDialog.value}
          />
        </div>
      </CatalogExample>
      <CatalogExample label="Revoking, with a Failure Message">
        <PermissionRulesSettings
          rules={PERMISSION_RULES_DEMO}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          revoking={[JSON.stringify(['/work/demo.hs2', '', 'Bash', 'rm -rf build'])]}
          message="Could not revoke the rule. The server is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Saved Match with a Failed List Refresh and Retry">
        <PermissionRulesSettings
          rules={PERMISSION_RULES_DEMO}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          message="The list could not be refreshed. The server is unavailable."
          refreshFailed
        />
      </CatalogExample>
      {/* HS2-4K43DK: the orchestrator's rules are stored outside the locked vault. */}
      <CatalogExample label="Locked, with Orchestrator Answers">
        <PermissionRulesSettings
          rules={[PERMISSION_RULES_DEMO_ORCHESTRATOR]}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          message="Remembered answers are locked. Restore the host credential store and encrypted rule file, then reload this page to retry."
          locked
        />
      </CatalogExample>
      <CatalogExample label="Discard Legacy Permission Answers">
        <div data-demo-permission-migration>
          <PermissionRulesSettings
            rules={[]}
            legacy={{
              sources: [{ id: 'git-legacy', name: 'Legacy Git', locator: '/work/demo.hs2' }],
              review: legacyPermissionDemoOpen.value
                ? {
                    projectId: 'demo',
                    sourceId: 'git-legacy',
                    busy: false,
                    preview: {
                      checkout: 'checkout:demo',
                      project_name: 'Demo',
                      source: 'git-legacy',
                      count: 1,
                    },
                  }
                : undefined,
            }}
          />
        </div>
      </CatalogExample>
    </>
  );
}

/** App Settings → Terminal memory (HS2-Y5DYC0): every state the settings page renders. */
export function TerminalMemorySettingsDemo() {
  return (
    <>
      <CatalogExample label="Memory-Derived Defaults">
        <TerminalMemorySettings limits={DEMO_TERMINAL_LIMITS} />
      </CatalogExample>
      {/* A value set from the CLI outside the presets is still listed and selected. */}
      <CatalogExample label="Explicit Limits">
        <TerminalMemorySettings limits={DEMO_TERMINAL_LIMITS_CONFIGURED} />
      </CatalogExample>
      <CatalogExample label="Another Device">
        <TerminalMemorySettings
          limits={DEMO_TERMINAL_LIMITS}
          deviceDefaults={{ historyLines: 5_000, warmTerminals: 12 }}
        />
      </CatalogExample>
      <CatalogExample label="Unknown Memory">
        <TerminalMemorySettings limits={{ ...DEMO_TERMINAL_LIMITS, physical_memory_bytes: null }} />
      </CatalogExample>
      <CatalogExample label="Loading">
        <TerminalMemorySettings />
      </CatalogExample>
      <CatalogExample label="Save Failed">
        <TerminalMemorySettings
          limits={DEMO_TERMINAL_LIMITS}
          saveError="Could not save terminal memory settings. The changes could not be written."
        />
      </CatalogExample>
      <CatalogExample label="Read Unavailable">
        <TerminalMemorySettings readError="Terminal memory settings are unavailable on this server." />
      </CatalogExample>
    </>
  );
}

export function resetTrashSettingsDemo() {
  trashDemo.value = TRASH_DEMO_INITIAL;
}

export function TrashSettingsDemo() {
  const state = trashDemo.value;
  return (
    <>
      <CatalogExample label="Default" rootAttributes={TRASH_DEMO_EXAMPLE('default')}>
        <TrashSettings {...state.default} />
      </CatalogExample>
      {/* An unapplied shorter window enables "Apply now" and previews the purge (HS2-KPD942). */}
      <CatalogExample label="Unapplied Change" rootAttributes={TRASH_DEMO_EXAMPLE('unapplied')}>
        <TrashSettings {...state.unapplied} />
      </CatalogExample>
      <CatalogExample label="Refused Apply" rootAttributes={TRASH_DEMO_EXAMPLE('refused')}>
        <TrashSettings {...state.refused} />
      </CatalogExample>
      {/* Leaving Lifecycle with an unapplied value asks to apply or revert it (HS2-F55956, HS2-WFFDAA). */}
      <CatalogExample
        label="Leaving with an Unapplied Change"
        note="Leave Lifecycle stands in for choosing another settings category or project tab."
        rootAttributes={TRASH_DEMO_EXAMPLE('leaving')}
      >
        <List gap="m">
          <TrashSettings {...state.leaving} />
          <Row gap="xs">
            <Button emphasis="secondary" type="button" action={TRASH_DEMO_LEAVE.value}>
              Leave Lifecycle
            </Button>
          </Row>
        </List>
      </CatalogExample>
    </>
  );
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
  demoListeners.add(
    delegate(
      root,
      'keydown',
      `[data-demo-permission-rules] ${NOTIFICATIONS_AND_LINKS_ACTIONS.selectPermissionRuleRow.selector}`,
      (event, target) => {
        const keyboard = event as KeyboardEvent;
        if (keyboard.key !== 'ContextMenu' && !(keyboard.shiftKey && keyboard.key === 'F10')) return;
        const row = target.closest<HTMLElement>('[data-permission-rule]');
        const key = row?.getAttribute('data-permission-rule');
        if (!row || !key) return;
        event.preventDefault();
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

/** The catalog entries this file renders: ticket-source setup and settings surfaces over the demo connection fixtures (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'keyboard-settings': { catalogExamples: true, Demo: KeyboardSettingsDemo },
    'ticket-source-setup-dialog': {
      catalogExamples: true,
      Demo: TicketSourceSetupDialogDemo,
      Settings: TicketSourceSetupDialogSettings,
      reset: resetTicketSourceSetupDemo,
    },
    'provider-setup-form': { catalogExamples: true, Demo: ProviderSetupFormDemo },
    'ticket-sources-settings': { catalogExamples: true, Demo: TicketSourcesSettingsDemo },
    'accounts-settings': { catalogExamples: true, Demo: AccountsSettingsDemo },
    'settings-workspace': {
      catalogExamples: true,
      Demo: SettingsWorkspaceDemo,
      Settings: SettingsWorkspaceSettings,
      reset: resetSettingsWorkspaceDemo,
    },
    'development-strategy-settings': { catalogExamples: true, Demo: DevelopmentStrategySettingsDemo },
    'trash-settings': { catalogExamples: true, Demo: TrashSettingsDemo, reset: resetTrashSettingsDemo },
    'terminal-memory-settings': { catalogExamples: true, Demo: TerminalMemorySettingsDemo },
    'permission-rules-settings': {
      catalogExamples: true,
      Demo: PermissionRulesSettingsDemo,
      reset: () => {
        permissionRulesDemoDialog.value = undefined;
      },
    },
  },
  wire: wireSetupSettingsDemo,
};
