import type { ProviderConnection } from '../api';
import { AI_BACKUP_SETTINGS_PAGE } from '../components/ai-backup-providers-menu';
import { COMMAND_SETTINGS_PAGE } from '../components/command-settings-menu';
import { permissionRulesPage, type PermissionRulesSurface } from '../components/permission-rules-menu';
import type { SettingsCategory } from '../components/settings-navigation';
import { SettingsWorkspace, type SettingsWorkspaceProps } from '../components/settings-workspace';
import { TICKET_SOURCES_SETTINGS_PAGE } from '../components/ticket-sources-settings-menu';
import type { TrashRetentionDraft, TrashRetentionFeedback } from '../components/trash-settings';
import type { Project } from '../interactions/types';
import { isNativeStoreSource, type ProjectTicketSources } from '../new-ticket-source';
import { PERMISSION_DELAYS } from '../permission-notifications';
import { settingsSelectionMenu, settingsSelectionMenuOf, settingsSelectionOf } from '../settings-selection-state';
import type { ThemePreference } from '../theme-preference';
import { ticketGroupBusyReason, ticketGroupOperation, ticketGroupSettingsByProject } from '../ticket-group-state';

/** A signal as the settings projection reads it. */
interface Readable<T> {
  readonly value: T;
}
type Props = SettingsWorkspaceProps;

/** Live application bindings the Settings workspace projection reads (HS2-BSSWGV). */
export interface SettingsSurfaceDependencies {
  settingsCategory: () => SettingsCategory;
  milestoneSettings?: (current: Project) => Props['milestones'];
  /** Project Settings › Automation (HS2-Q60S9A). */
  automation?: (current: Project) => Props['automation'];
  /** Project Settings › Ticket guidance (HS2-6HNKGA). */
  ticketGuidance?: (current: Project) => Props['ticketGuidance'];
  /** Project Settings › Claim backends (HS2-VXGJTD). */
  claimBackends?: (current: Project) => Props['claimBackends'];
  /** Project Settings › Remote changes (HS2-9DHKTF). */
  remoteChange?: (current: Project) => Props['remoteChange'];
  defaultProviders: Readable<Record<string, ProjectTicketSources | undefined>>;
  providerConnections: Readable<readonly ProviderConnection[]>;
  providerSettingsError: Readable<Props['sources']['error']>;
  ticketSourceSetupProject: Readable<unknown>;
  providerAccounts: Readable<Props['accounts']['accounts']>;
  providerAccountsError: Readable<Props['accounts']['error']>;
  signingOutAccount: Readable<Props['accounts']['signingOut']>;
  unusedAccountSourceChoice: Readable<Props['accounts']['sourceRemovalChoice']>;
  removingUnusedAccountSource: Readable<Props['accounts']['removingSource']>;
  aiTools: Readable<Props['ai']['tools']>;
  aiDefaults: Readable<Props['ai']['selection']>;
  aiSettingsLoading: Readable<boolean>;
  aiSettingsMessage: Readable<string>;
  aiSettingsSaveError: (projectId: string) => string;
  addBackupDialog?: Readable<Props['ai']['addBackupDialog']>;
  guidance: () => Props['guidance'];
  commandSettingsDefinitions: (projectId: string) => Props['commands']['commands'];
  commandSettingsExtraGroups: (projectId: string) => Props['commands']['extraGroups'];
  commandSettingsEditingId: Readable<Props['commands']['editingId']>;
  commandSelection: (projectId: string) => Props['commands']['selectedIds'];
  commandIconSearch: Readable<Props['commands']['iconSearch']>;
  commandSettingsMessage: (projectId: string) => Props['commands']['message'];
  /** The editor's first-load state and failure reason (HS2-BZKTDC). */
  commandSettingsLoadState: (projectId: string) => Props['commands']['loadState'];
  commandSchedules?: (projectId: string) => Props['commands']['schedules'];
  commandScheduleDialog?: () => Props['commands']['scheduleDialog'];
  commandSettingsLoadError: (projectId: string) => Props['commands']['loadError'];
  trashCleanupDaysByProject: Readable<Record<string, number>>;
  trashSettingsFeedbackByProject: Readable<Record<string, TrashRetentionFeedback>>;
  /** Project Settings › General: automatic grouping of new tickets (HS2-FN018Q). */
  autoGroupSetting: (projectId: string) => Props['columns']['autoGroup'];
  trashRetentionDraftsByProject: Readable<Record<string, TrashRetentionDraft>>;
  terminalHistorySetting: (projectId: string) => Props['terminals'];
  /** Machine-wide terminal limits (HS2-Y5DYC0). */
  terminalMemorySettings?: () => Props['terminalMemory'];
  /** App Settings → Notifications (HS2-DPBJJA). */
  notificationSettings?: () => Props['notifications'];
  /** App Settings → Devices (HS2-DXM0YN). */
  remoteDevices?: () => Props['devices'];
  /** App Settings → Projects (HS2-R806FZ). */
  registeredProjects?: () => Props['projects'];
  developmentStrategy?: (projectId: string) => Props['developmentStrategy'];
  /** Project Settings → General: Project Type (HS2-W27N1D). */
  projectGeneral?: (projectId: string) => Props['projectGeneral'];
  /** Project Settings › General › Time Zone (HS2-SZF152). */
  projectTimeZone?: (projectId: string) => Props['projectTimeZone'];
  /** The scope chips for the open project's registered settings (HS2-KGAA88). */
  settingScopes?: (projectId: string) => Props['scopes'];
  /** Project Settings → Orchestration (HS2-W27N1D). */
  orchestration?: (current: Project) => Props['orchestration'];
  permissionAutomation: (projectId: string) => Props['permissions']['automation'];
  permissionRules: (projectId: string) => Props['permissions']['rules'];
  permissionRulesLoading: (projectId: string) => boolean;
  permissionRuleEditorFor: (projectId: string, visible: boolean) => Props['permissions']['editor'];
  permissionRulesDialogFor: (projectId: string, visible: boolean) => Props['permissions']['dialog'];
  permissionRulesPreviewFor: (projectId: string, visible: boolean) => Props['permissions']['preview'];
  permissionRulesMessage: Readable<string>;
  lockedPermissionRules: Readable<ReadonlySet<string>>;
  unrefreshedPermissionRules: Readable<ReadonlySet<string>>;
  permissionLegacyDiscardFor: (projectId: string) => NonNullable<Props['permissions']['legacy']>['review'];
  /** The pending request's in-flow popup while Settings → Permissions hosts it (HS2-84XE8Q). */
  pendingPermissionRequest?: () => Props['permissions']['pendingRequest'];
  revokingPermissionRules: Readable<readonly string[]>;
  hideVerifiedColumn: () => boolean;
  showLoadingActivity: Readable<boolean>;
  /** App Settings → General → Theme (HS2-EFTHS6). */
  themePreference: Readable<ThemePreference>;
  /** App Settings → General → Standby (HS2-EQVZTZ). */
  standbySettings?: () => NonNullable<Props['general']['standby']>;
  /** App Settings → General → Host health disks (HS2-KBVZV1). */
  hostDiskSettings?: () => NonNullable<Props['general']['hostDisks']>;
  /** App Settings › Features (HS2-3GJZGG). */
  featureSettings?: () => NonNullable<Props['features']>;
  keyboardShortcutOverrides: Readable<Props['keyboard']['overrides']>;
  capturingShortcutId: Readable<Props['keyboard']['capturingId']>;
  appleShortcutPlatform: boolean;
}

/**
 * Projects the selected project's Settings workspace: ticket sources (with each shared connection's
 * other projects), accounts, AI defaults, commands, lifecycle, terminals, permissions, columns,
 * general, and keyboard settings. Extracted from the application runtime without behavior changes
 * (HS2-BSSWGV).
 */
export function createSettingsSurface(dependencies: SettingsSurfaceDependencies) {
  const {
    settingsCategory,
    milestoneSettings,
    automation,
    ticketGuidance,
    claimBackends,
    remoteChange,
    defaultProviders,
    providerConnections,
    providerSettingsError,
    ticketSourceSetupProject,
    providerAccounts,
    providerAccountsError,
    signingOutAccount,
    unusedAccountSourceChoice,
    removingUnusedAccountSource,
    aiTools,
    aiDefaults,
    aiSettingsLoading,
    aiSettingsMessage,
    aiSettingsSaveError,
    addBackupDialog,
    guidance,
    commandSettingsDefinitions,
    commandSettingsExtraGroups,
    commandSettingsEditingId,
    commandSelection,
    commandIconSearch,
    commandSettingsMessage,
    commandSettingsLoadState,
    commandSchedules,
    commandScheduleDialog,
    commandSettingsLoadError,
    trashCleanupDaysByProject,
    trashSettingsFeedbackByProject,
    autoGroupSetting,
    trashRetentionDraftsByProject,
    terminalHistorySetting,
    terminalMemorySettings,
    notificationSettings,
    remoteDevices,
    registeredProjects,
    developmentStrategy,
    projectGeneral,
    projectTimeZone,
    settingScopes,
    orchestration,
    permissionAutomation,
    permissionRules,
    permissionRulesLoading,
    permissionRulesDialogFor,
    permissionRuleEditorFor,
    permissionRulesPreviewFor,
    permissionRulesMessage,
    lockedPermissionRules,
    unrefreshedPermissionRules,
    permissionLegacyDiscardFor,
    pendingPermissionRequest,
    revokingPermissionRules,
    hideVerifiedColumn,
    showLoadingActivity,
    themePreference,
    standbySettings,
    featureSettings,
    hostDiskSettings,
    keyboardShortcutOverrides,
    capturingShortcutId,
    appleShortcutPlatform,
  } = dependencies;
  function projectSourcesSettings(current: Project) {
    const sources = defaultProviders.value[current.id]?.sources ?? [];
    return {
      sources: sources.map((source) => {
        const connection = providerConnections.value.find((item) => item.id === source.connectionId);
        return {
          connectionId: source.connectionId,
          name: source.name,
          provider: source.provider,
          capabilities: { native_store: source.capabilities.native_store },
          locator: source.locator,
          default: source.default,
          color: source.color,
          disabled: Boolean(connection?.disabled),
          unverifiedRecovery: source.unverifiedRecovery,
          identityReviewRequired: source.identityReviewRequired,
          identityMismatch: source.identityMismatch,
          storeUnavailable: source.storeUnavailable,
          ticketPrefix: source.ticketPrefix,
          sharedWith: (connection?.projects ?? [])
            .filter((project) => project.id !== current.id)
            .map((project) => project.alias),
        };
      }),
      error: providerSettingsError.value,
      setupOpen: Boolean(ticketSourceSetupProject.value),
      // HS2-PWVG2Q: the Ticket sources selection and its open menu.
      selectedIds: settingsSelectionOf(current.id, TICKET_SOURCES_SETTINGS_PAGE).ids,
      menu: settingsSelectionMenuOf(current.id, TICKET_SOURCES_SETTINGS_PAGE),
    };
  }
  /** HS2-KEMJYW: a remembered answers surface's shared selection and open menu. */
  function permissionAnswersSelection(projectId: string, surface: PermissionRulesSurface) {
    const page = permissionRulesPage(surface);
    return { selected: settingsSelectionOf(projectId, page).ids, menu: settingsSelectionMenuOf(projectId, page) };
  }
  function permissionAnswersDialog(projectId: string) {
    const dialog = permissionRulesDialogFor(projectId, settingsCategory() === 'permissions');
    return dialog && { ...dialog, ...permissionAnswersSelection(projectId, 'dialog') };
  }
  function permissionAnswersPreview(projectId: string) {
    const preview = permissionRulesPreviewFor(projectId, settingsCategory() === 'permissions');
    return { ...preview, ...permissionAnswersSelection(projectId, 'preview') };
  }
  function settingsWorkspace(current: Project) {
    return (
      <SettingsWorkspace
        category={settingsCategory()}
        scopes={settingScopes?.(current.id)}
        developmentStrategy={developmentStrategy?.(current.id)}
        projectGeneral={projectGeneral?.(current.id)}
        projectTimeZone={projectTimeZone?.(current.id)}
        orchestration={settingsCategory() === 'orchestration' ? orchestration?.(current) : undefined}
        sources={projectSourcesSettings(current)}
        milestones={settingsCategory() === 'milestones' ? milestoneSettings?.(current) : undefined}
        automation={settingsCategory() === 'automation' ? automation?.(current) : undefined}
        ticketGuidance={settingsCategory() === 'ticket-guidance' ? ticketGuidance?.(current) : undefined}
        claimBackends={settingsCategory() === 'claim-backends' ? claimBackends?.(current) : undefined}
        remoteChange={settingsCategory() === 'remote-change' ? remoteChange?.(current) : undefined}
        accounts={{
          accounts: providerAccounts.value,
          error: providerAccountsError.value,
          signingOut: signingOutAccount.value,
          sourceRemovalChoice: unusedAccountSourceChoice.value,
          removingSource: removingUnusedAccountSource.value,
        }}
        ai={{
          tools: aiTools.value,
          selection: aiDefaults.value,
          loading: aiSettingsLoading.value,
          message: aiSettingsMessage.value,
          saveError: aiSettingsSaveError(current.id),
          addBackupDialog: addBackupDialog?.value,
          // HS2-ZXPBRX: the Backup AI Providers selection and its open menu.
          selectedIds: settingsSelectionOf(current.id, AI_BACKUP_SETTINGS_PAGE).ids,
          menu: settingsSelectionMenuOf(current.id, AI_BACKUP_SETTINGS_PAGE),
        }}
        guidance={guidance()}
        groups={{
          groups: ticketGroupSettingsByProject.value[current.id]?.groups,
          error: ticketGroupSettingsByProject.value[current.id]?.error,
          migrationError: ticketGroupSettingsByProject.value[current.id]?.migrationError,
          busyGroups:
            ticketGroupOperation.value?.projectId === current.id ? ticketGroupOperation.value.groupIds : undefined,
          busyReason: ticketGroupBusyReason(ticketGroupOperation.value, current.id),
          selectedIds: settingsSelectionOf(current.id, 'groups').ids,
          menu:
            settingsSelectionMenu.value?.projectId === current.id && settingsSelectionMenu.value.page === 'groups'
              ? settingsSelectionMenu.value
              : undefined,
        }}
        commands={{
          commands: commandSettingsDefinitions(current.id),
          extraGroups: commandSettingsExtraGroups(current.id),
          editingId: commandSettingsEditingId.value,
          selectedIds: commandSelection(current.id),
          // HS2-8VAEM7: the Commands selection menu, while it is open for this project.
          menu: settingsSelectionMenuOf(current.id, COMMAND_SETTINGS_PAGE),
          iconSearch: commandIconSearch.value,
          message: commandSettingsMessage(current.id),
          loadState: commandSettingsLoadState(current.id),
          schedules: commandSchedules?.(current.id),
          scheduleDialog: commandScheduleDialog?.(),
          loadError: commandSettingsLoadError(current.id),
          aiTools: aiTools.value,
          aiDefaults: aiDefaults.value,
        }}
        lifecycle={{
          days: trashCleanupDaysByProject.value[current.id] ?? 30,
          feedback: trashSettingsFeedbackByProject.value[current.id],
          draft: trashRetentionDraftsByProject.value[current.id],
        }}
        terminals={terminalHistorySetting(current.id)}
        notifications={notificationSettings?.()}
        devices={remoteDevices?.()}
        projects={registeredProjects?.()}
        terminalMemory={terminalMemorySettings?.()}
        permissions={{
          automation: permissionAutomation(current.id),
          delays: PERMISSION_DELAYS,
          owner: { id: current.id, name: current.name, root: current.root },
          // Loaded only while the Permissions category shows (HS2-JNHAYB).
          rules: settingsCategory() === 'permissions' ? permissionRules(current.id) : [],
          rulesLoading: settingsCategory() === 'permissions' && permissionRulesLoading(current.id),
          editor: permissionRuleEditorFor(current.id, settingsCategory() === 'permissions'),
          dialog: permissionAnswersDialog(current.id),
          preview: permissionAnswersPreview(current.id),
          revoking: revokingPermissionRules.value,
          rulesMessage: permissionRulesMessage.value,
          locked: lockedPermissionRules.value.has(current.id),
          rulesRefreshFailed: unrefreshedPermissionRules.value.has(current.id),
          pendingRequest: settingsCategory() === 'permissions' ? pendingPermissionRequest?.() : undefined,
          legacy: {
            sources: projectSourcesSettings(current)
              .sources.filter(
                (source) => isNativeStoreSource(source) && !source.unverifiedRecovery && !source.identityMismatch,
              )
              .map((source) => ({ id: source.connectionId, name: source.name, locator: source.locator })),
            review: permissionLegacyDiscardFor(current.id),
          },
        }}
        columns={{
          hideVerified: hideVerifiedColumn(),
          autoGroup: autoGroupSetting(current.id),
        }}
        general={{
          showLoadingActivity: showLoadingActivity.value,
          theme: themePreference.value,
          standby: standbySettings?.(),
          hostDisks: hostDiskSettings?.(),
        }}
        features={featureSettings?.()}
        keyboard={{
          overrides: keyboardShortcutOverrides.value,
          capturingId: capturingShortcutId.value,
          apple: appleShortcutPlatform,
        }}
      />
    );
  }
  return { projectSourcesSettings, settingsWorkspace };
}
