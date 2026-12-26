import './settings-workspace.css';

import { rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { Select } from '@kerfjs/ui/select';
import { Switch } from '@kerfjs/ui/switch';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs';

import type { AiToolDefaults, AiToolDescriptor, SettingProvenance } from '../api';
import type { ContextMenuPosition } from '../context-menu-position';
import { featureOn } from '../feature-areas';
import type { ProjectSwitchFeedback } from '../features/project-switch-setting';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import {
  formatPermissionDelay,
  type PermissionAutomation,
  permissionDelaysFor,
  type PermissionRule,
} from '../permission-notifications';
import {
  PERMISSION_AUTOMATION_KEY,
  REFRESH_ON_OPEN_KEY,
  refreshOnOpenMode,
  TERMINAL_SHELL_HISTORY_KEY,
} from '../setting-scopes';
import type { ThemePreference } from '../theme-preference';
import { AccountsSettings, type AccountsSettingsProps } from './accounts-settings';
import { type AiBackupDialogState, AiToolSettings } from './ai-tool-settings';
import { AutomationRuleDialog, type AutomationRuleDialogProps } from './automation-rule-dialog';
import { AutomationSettings, type AutomationSettingsProps } from './automation-settings';
import { ClaimBackendDialog, type ClaimBackendDialogProps } from './claim-backend-dialog';
import { ClaimBackendSettings, type ClaimBackendSettingsProps } from './claim-backend-settings';
import type { CommandSettingsEditorProps } from './command-settings-editor';
import { CommandSettingsEditor } from './command-settings-editor';
import { DevelopmentStrategySettings, type DevelopmentStrategySettingsProps } from './development-strategy-settings';
import { FeatureSettings, type FeatureSettingsProps } from './feature-settings';
import { GuidanceSettings, type GuidanceSettingsProps } from './guidance-settings';
import { HostDiskSettings, type HostDiskSettingsProps } from './host-disk-settings';
import { KeyboardSettings, type KeyboardSettingsProps } from './keyboard-settings';
import { MilestoneSettings, type MilestoneSettingsProps } from './milestone-settings';
import { NotificationSettings, type NotificationSettingsProps } from './notification-settings';
import { OrchestrationSettings, type OrchestrationSettingsProps } from './orchestration-settings';
import { PermissionRulesSettings, type PermissionRulesSettingsProps } from './permission-rules-settings';
import { ProjectGeneralSettings, type ProjectGeneralSettingsProps } from './project-general-settings';
import { ProjectTimeZoneSetting, type ProjectTimeZoneSettingProps } from './project-time-zone-setting';
import { RegisteredProjectsSettings, type RegisteredProjectsSettingsProps } from './registered-projects-settings';
import { RemoteChangeDialog, type RemoteChangeDialogProps } from './remote-change-dialog';
import { RemoteChangeSettings, type RemoteChangeSettingsProps } from './remote-change-settings';
import { RemoteDevicesSettings, type RemoteDevicesSettingsProps } from './remote-devices-settings';
import { SettingScopeControl } from './setting-scope-control';
import { type SettingsCategory, settingsCategoryTitle } from './settings-navigation';
import { StandbySettings, type StandbySettingsProps } from './standby-settings';
import { TerminalMemorySettings, type TerminalMemorySettingsProps } from './terminal-memory-settings';
import { ThemePicker } from './theme-picker';
import { TicketGroupSettings, type TicketGroupSettingsProps } from './ticket-group-settings';
import { TicketGuidanceDialog, type TicketGuidanceDialogProps } from './ticket-guidance-dialog';
import { TicketGuidanceSettings, type TicketGuidanceSettingsProps } from './ticket-guidance-settings';
import { TicketSourcesSettings, type TicketSourcesSettingsProps } from './ticket-sources-settings';
import { type TrashRetentionDraft, type TrashRetentionFeedback, TrashSettings } from './trash-settings';

function switchFeedback(setting?: ProjectSwitchFeedback) {
  return (
    <>
      {setting?.saveError && (
        <Text tone="danger" size="compact" flush>
          {setting.saveError}
        </Text>
      )}
      {setting?.readError && setting.readError !== setting.saveError && (
        <Text tone="danger" size="compact" role="alert" flush>
          {setting.readError}
        </Text>
      )}
    </>
  );
}

/** The effective-first scope chips (HS2-KGAA88): each registered setting's provenance, by key. */
export interface SettingsScopeProps {
  provenance: (key: string) => SettingProvenance | undefined;
  busy?: (key: string) => boolean;
  /** This machine's name for `Only on …` and `All projects on …`. */
  machine?: string;
}

export interface SettingsWorkspaceProps {
  category: SettingsCategory;
  /** The scope chip for each registered setting the open view shows (HS2-KGAA88). */
  scopes?: SettingsScopeProps;
  /** Project Settings → General: Project Type (HS2-W27N1D). */
  projectGeneral?: ProjectGeneralSettingsProps;
  /** Project Settings → General → Time Zone (HS2-SZF152). */
  projectTimeZone?: ProjectTimeZoneSettingProps;
  /** Project Settings → Orchestration, for an Orchestration project (HS2-W27N1D). */
  orchestration?: OrchestrationSettingsProps;
  sources: TicketSourcesSettingsProps;
  milestones?: MilestoneSettingsProps;
  /** Project Settings › Ticket groups (HS2-GXKX1Q). */
  groups?: TicketGroupSettingsProps;
  /** Project Settings › Automation (HS2-Q60S9A): the rule list and its Edit Automation Rule dialog. */
  automation?: Omit<AutomationSettingsProps, 'builtIn' | 'builtInScope'> & { dialog?: AutomationRuleDialogProps };
  accounts: AccountsSettingsProps;
  ai: {
    tools: readonly AiToolDescriptor[];
    selection: AiToolDefaults;
    loading: boolean;
    message: string;
    saveError?: string;
    /** The open Add Backup Provider dialog (HS2-CKEHAW). */
    addBackupDialog?: AiBackupDialogState;
    /** The selected backups and the open selection menu (HS2-ZXPBRX). */
    selectedIds?: readonly string[];
    menu?: ContextMenuPosition;
  };
  guidance?: GuidanceSettingsProps;
  /** Project Settings › Ticket guidance (HS2-6HNKGA): the rows and the Edit/Add Guidance dialog. */
  ticketGuidance?: TicketGuidanceSettingsProps & { dialog?: TicketGuidanceDialogProps };
  commands: CommandSettingsEditorProps;
  /** Project Settings › Claim backends (HS2-VXGJTD): both scopes' backends, bindings and the dialog. */
  claimBackends?: ClaimBackendSettingsProps & { dialog?: ClaimBackendDialogProps };
  /** Project Settings › Remote changes (HS2-9DHKTF): connections, this project's bindings and the dialog. */
  remoteChange?: RemoteChangeSettingsProps & { dialog?: RemoteChangeDialogProps };
  lifecycle: { days: number; feedback?: TrashRetentionFeedback; draft?: TrashRetentionDraft };
  terminals: ProjectSwitchFeedback;
  /** App Settings → Terminal memory (HS2-Y5DYC0). */
  terminalMemory?: TerminalMemorySettingsProps;
  /** App Settings → Notifications (HS2-DPBJJA). */
  notifications?: NotificationSettingsProps;
  /** App Settings → Devices (HS2-DXM0YN). */
  devices?: RemoteDevicesSettingsProps;
  /** App Settings → Projects (HS2-R806FZ). */
  projects?: RegisteredProjectsSettingsProps;
  permissions: {
    automation: PermissionAutomation;
    delays: readonly number[];
    owner?: PermissionRulesSettingsProps['owner'];
    /** Remembered answers for this project (HS2-JNHAYB). */
    rules?: readonly PermissionRule[];
    editor?: PermissionRulesSettingsProps['editor'];
    dialog?: PermissionRulesSettingsProps['dialog'];
    preview?: PermissionRulesSettingsProps['preview'];
    revoking?: readonly string[];
    rulesMessage?: string;
    locked?: boolean;
    rulesRefreshFailed?: boolean;
    rulesLoading?: boolean;
    legacy?: PermissionRulesSettingsProps['legacy'];
    /**
     * The pending permission request's popup, laid out in flow above the automation controls while this
     * category shows, instead of floating over them (HS2-84XE8Q).
     */
    pendingRequest?: SafeHtml;
  };
  /** Project Settings › General (HS2-FN018Q): the board's Verified column; `autoGroup` is the built-in
   *  Group new tickets rule that Project Settings › Automation lists first (HS2-Q60S9A). */
  columns: { hideVerified: boolean; autoGroup?: ProjectSwitchFeedback };
  developmentStrategy?: DevelopmentStrategySettingsProps;
  /** App Settings → General: the browser's theme (HS2-EFTHS6); `standby` is the machine-wide standby
   *  section (HS2-EQVZTZ); `hostDisks` the server host's monitored disks (HS2-KBVZV1). */
  general: {
    showLoadingActivity: boolean;
    theme: ThemePreference;
    standby?: StandbySettingsProps;
    hostDisks?: HostDiskSettingsProps;
  };
  keyboard: KeyboardSettingsProps;
  /** App Settings › Features (HS2-3GJZGG). */
  features?: FeatureSettingsProps;
}

/** A setting's scope chip when its provenance is known (HS2-KGAA88, HS2-8D5S9E); nothing otherwise. */
function scopeLine(scopes: SettingsScopeProps | undefined, key: string, label: string) {
  const provenance = scopes?.provenance(key);
  return provenance ? (
    <SettingScopeControl
      label={label}
      provenance={provenance}
      disabled={scopes?.busy?.(key) ?? false}
      {...(scopes?.machine ? { machine: scopes.machine } : {})}
    />
  ) : undefined;
}

export function SettingsWorkspace({
  category,
  scopes,
  projectGeneral = {},
  projectTimeZone = {},
  orchestration = {},
  sources,
  milestones = {},
  groups = {},
  automation = {},
  accounts,
  ai,
  guidance,
  ticketGuidance = {},
  claimBackends = {},
  remoteChange = {},
  commands,
  lifecycle,
  terminals,
  terminalMemory = {},
  notifications = {},
  devices = {},
  projects = {},
  permissions,
  columns,
  developmentStrategy = {},
  general,
  keyboard,
  features = {},
}: SettingsWorkspaceProps) {
  return (
    <section
      class="settings-workspace"
      data-component="settings-workspace"
      aria-label={`${settingsCategoryTitle(category)} Settings`}
      data-settings-category={category}
    >
      {category === 'guidance' && guidance ? (
        <GuidanceSettings
          {...guidance}
          {...(scopes?.provenance(REFRESH_ON_OPEN_KEY)
            ? {
                // HS2-K99RB5: the app setting with this project's override, from the registry provenance.
                refreshOnOpen: {
                  value: refreshOnOpenMode(scopes.provenance(REFRESH_ON_OPEN_KEY)),
                  scope: scopeLine(scopes, REFRESH_ON_OPEN_KEY, 'Update AI Tool Files on Open'),
                  disabled: scopes.busy?.(REFRESH_ON_OPEN_KEY) ?? false,
                },
              }
            : {})}
        />
      ) : (
        <List contentWidth="wide" inset="document">
          {category === 'orchestration' && <OrchestrationSettings {...orchestration} />}
          {category === 'sources' && <TicketSourcesSettings {...sources} />}
          {category === 'milestones' && <MilestoneSettings {...milestones} />}
          {category === 'automation' && (
            <>
              <AutomationSettings
                {...automation}
                {...(featureOn('auto-grouping')
                  ? {
                      builtIn: columns.autoGroup ?? { checked: true, readError: '', saveError: '' },
                      builtInScope: scopeLine(scopes, 'auto_group_new_tickets', 'Group new tickets'),
                    }
                  : {})}
              />
              <AutomationRuleDialog {...automation.dialog} />
            </>
          )}
          {category === 'groups' && <TicketGroupSettings {...groups} />}
          {category === 'ticket-guidance' && (
            <>
              <TicketGuidanceSettings {...ticketGuidance} />
              <TicketGuidanceDialog {...ticketGuidance.dialog} />
            </>
          )}
          {category === 'claim-backends' && (
            <>
              <ClaimBackendSettings {...claimBackends} />
              <ClaimBackendDialog {...claimBackends.dialog} />
            </>
          )}
          {category === 'remote-change' && (
            <>
              <RemoteChangeSettings {...remoteChange} />
              <RemoteChangeDialog {...remoteChange.dialog} />
            </>
          )}
          {category === 'accounts' && <AccountsSettings {...accounts} />}
          {category === 'terminal-memory' && <TerminalMemorySettings {...terminalMemory} />}
          {category === 'notifications' && <NotificationSettings {...notifications} />}
          {category === 'devices' && <RemoteDevicesSettings {...devices} />}
          {category === 'projects' && <RegisteredProjectsSettings {...projects} />}
          {category === 'ai' && (
            <AiToolSettings
              tools={ai.tools}
              selection={ai.selection}
              loading={ai.loading}
              readError={ai.message}
              saveError={ai.saveError}
              addBackupDialog={ai.addBackupDialog}
              selectedIds={ai.selectedIds}
              menu={ai.menu}
            />
          )}
          {category === 'commands' && <CommandSettingsEditor {...commands} />}
          {category === 'development-strategy' && <DevelopmentStrategySettings {...developmentStrategy} />}
          {category === 'lifecycle' && (
            <List gap="xs">
              <TrashSettings days={lifecycle.days} feedback={lifecycle.feedback} draft={lifecycle.draft} />
              {scopeLine(scopes, 'trash_cleanup_days', 'Trash retention')}
            </List>
          )}
          {category === 'terminals' && (
            // The 8px control inset lines the switch track up with the page's text (HS2-9DY7Q8).
            <List gap="xs" controlInsets="l">
              <Switch
                labelPlacement="start"
                action={COMMANDS_AND_AI_ACTIONS.toggleGlobalShellHistory.value}
                checked={terminals.checked}
                hint="By default, each terminal keeps private, machine-local command recall for this project and terminal. This opt-out applies only on this machine and affects newly created terminals."
                label="Use my global shell history"
              />
              {switchFeedback(terminals)}
              {/* HS2-BDW1BN: this machine, or every project on it; never committed for the team. */}
              {scopeLine(scopes, TERMINAL_SHELL_HISTORY_KEY, 'Use my global shell history')}
            </List>
          )}
          {category === 'permissions' && (
            // A pending request sits above the form as its own region (24px), keyed so its arrival or
            // dismissal never re-creates the form's controls (HS2-84XE8Q).
            <List gap="l">
              {permissions.pendingRequest && (
                <div data-key="permission-pending-request">{permissions.pendingRequest}</div>
              )}
              <List gap="xs" rootAttributes={{ 'data-key': 'permission-automation' }}>
                <Grid minColumnWidth={rem(15)} gap="m">
                  <Select
                    name="permission-automation-action"
                    label="Automatic Decision"
                    value={permissions.automation.action}
                    choices={[
                      { value: 'off', label: 'Off' },
                      { value: 'allow', label: 'Auto-Allow' },
                      { value: 'deny', label: 'Auto-Deny' },
                    ]}
                  />
                  <Select
                    name="permission-automation-delay"
                    label="After Visible For"
                    value={String(permissions.automation.delayMs)}
                    disabled={permissions.automation.action === 'off'}
                    choices={permissions.delays
                      .filter((value) => permissionDelaysFor(permissions.automation.action).includes(value))
                      .map((value) => ({ value: String(value), label: formatPermissionDelay(value) }))}
                  />
                </Grid>
                <Text tone="quiet" size="compact" data-permission-note="true">
                  Runs only while this project's permission popup is visible. Ignore pauses the timer; Stop auto-allow
                  or Stop auto-deny disables that automatic decision for this request. Auto-allow after 0 seconds allows
                  each request without showing the popup; it is still recorded in Notifications.
                </Text>
                {/* HS2-BDW1BN: stored only on this machine; Reset returns to the built-in Off. */}
                {scopeLine(scopes, PERMISSION_AUTOMATION_KEY, 'Automatic Decision')}
                <PermissionRulesSettings
                  rules={permissions.rules ?? []}
                  owner={permissions.owner}
                  editor={permissions.editor}
                  dialog={permissions.dialog}
                  preview={permissions.preview}
                  revoking={permissions.revoking}
                  message={permissions.rulesMessage}
                  legacy={permissions.legacy}
                  locked={permissions.locked}
                  refreshFailed={permissions.rulesRefreshFailed}
                  loading={permissions.rulesLoading}
                />
              </List>
            </List>
          )}
          {category === 'project-general' && (
            // Project Type is its own section. The remaining groups keep their 16px gap (HS2-72DW74).
            <List gap="l">
              <ProjectGeneralSettings {...projectGeneral} />
              <List gap="m">
                {/* Each scope chip sits just under its control's hint (HS2-KGAA88). */}
                <List gap="xs">
                  <ProjectTimeZoneSetting {...projectTimeZone} />
                  {scopeLine(scopes, 'time_zone', 'Time Zone')}
                </List>
                {/* Group new tickets moved to Automation as its built-in rule (HS2-Q60S9A). */}
                {/* The switch takes the 8px control inset so its track lines up with the text (HS2-9DY7Q8). */}
                <List controlInsets="l" gap="xs">
                  <Switch
                    labelPlacement="start"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.toggleVerifiedColumn.value}
                    checked={columns.hideVerified}
                    hint="Verified tickets appear in Completed."
                    label="Hide Verified column"
                  />
                  {scopes && <SettingScopeControl label="Hide Verified column" browser />}
                </List>
              </List>
            </List>
          )}
          {category === 'general' && (
            <>
              <List gap="m">
                <List gap="xs">
                  <ThemePicker value={general.theme} />
                  <SettingScopeControl label="Theme" browser />
                </List>
                {/* The 8px control inset lines the switch track up with the theme hint and headings (HS2-9DY7Q8). */}
                <List controlInsets="l" gap="xs">
                  <Switch
                    labelPlacement="start"
                    action={COMMANDS_AND_AI_ACTIONS.toggleLoadingActivity.value}
                    checked={general.showLoadingActivity}
                    hint="Shows a small label at the top of the app describing what the server is doing (for example “Loading tickets”). This applies only in this browser."
                    label="Show loading activity"
                  />
                  <SettingScopeControl label="Show loading activity" browser />
                </List>
              </List>
              {general.standby && featureOn('standby') && <StandbySettings {...general.standby} />}
              {general.hostDisks && <HostDiskSettings {...general.hostDisks} />}
            </>
          )}
          {category === 'keyboard' && <KeyboardSettings {...keyboard} />}
          {category === 'features' && <FeatureSettings {...features} />}
        </List>
      )}
    </section>
  );
}
