import { createScope } from 'kerfjs/scope';

import { wireAppComboboxes } from '../components/app-combobox-wiring';
import { demoModule as accountsSettings } from './accounts-settings-demo';
import { demoModule as addHostDiskDialog } from './add-host-disk-dialog-demo';
import { demoModule as advisoryClaimNotice } from './advisory-claim-notice-demo';
import { demoModule as aiAllowanceSummary } from './ai-allowance-summary-demo';
import { demoModule as aiContentLabel } from './ai-content-label-demo';
import { demoModule as aiConversation } from './ai-conversation-demo';
import { demoModule as aiFeedbackDialog } from './ai-feedback-dialog-demo';
import { demoModule as aiToolSettings } from './ai-tool-settings-demo';
import { demoModule as announcerOverlay } from './announcer-overlay-demo';
import { demoModule as appChrome } from './app-chrome-demo';
import { demoModule as appDialogs } from './app-dialogs-demo';
import { demoModule as appEmptyState } from './app-empty-state-demo';
import { demoModule as appLoadingIndicator } from './app-loading-indicator-demo';
import { demoModule as appShell } from './app-shell-demo';
import { demoModule as attachmentFilenameEditor } from './attachment-filename-editor-demo';
import { demoModule as attachmentGallery } from './attachment-gallery-demo';
import { demoModule as attachmentRepairDialog } from './attachment-repair-dialog-demo';
import { demoModule as automationRuleDialog } from './automation-rule-dialog-demo';
import { demoModule as automationSettings } from './automation-settings-demo';
import { demoModule as awayDigest } from './away-digest-demo';
import { demoModule as bootFailureScreen } from './boot-failure-screen-demo';
import { demoModule as bulkTicketDialog } from './bulk-ticket-dialog-demo';
import { demoModule as certificatePackageDialog } from './certificate-package-dialog-demo';
import { demoModule as changeEvidenceDialog } from './change-evidence-dialog-demo';
import { demoModule as choiceCard } from './choice-card-demo';
import { demoModule as claimBackendDialog } from './claim-backend-dialog-demo';
import { demoModule as claimBackendSettings } from './claim-backend-settings-demo';
import { demoModule as clientUpdateNoticeBanner } from './client-update-notice-banner-demo';
import { demoModule as codexHooksNoticeBanner } from './codex-hooks-notice-banner-demo';
import { demoModule as codexInstructionBudgetBanner } from './codex-instruction-budget-banner-demo';
import { demoModule as commandGroupDialog } from './command-group-dialog-demo';
import { demoModule as commandNavigation } from './command-navigation-demo';
import { demoModule as commandRunDialog } from './command-run-dialog-demo';
import { demoModule as commandScheduleDialog } from './command-schedule-dialog-demo';
import { demoModule as commandSettingsEditor } from './command-settings-editor-demo';
import { demoModule as confidenceBadge } from './confidence-badge-demo';
import { demoModule as confidenceCalibration } from './confidence-calibration-demo';
import { demoModule as confirmationDialog } from './confirmation-dialog-demo';
import { demoModule as connectionDetails } from './connection-details-demo';
import { demoModule as connectionStateBanner } from './connection-state-banner-demo';
import { demoModule as contentComponents } from './content-components-demo';
import { demoModule as contentTransition } from './content-transition-demo';
import { demoModule as conversationExportDialog } from './conversation-export-dialog-demo';
import { demoModule as corruptTicketInspector } from './corrupt-ticket-inspector-demo';
import { demoModule as cpuCoreMeter } from './cpu-core-meter-demo';
import type { DemoEntry, DemoModule } from './demo-module';
import { demoModule as desktopRemoteDialog } from './desktop-remote-dialog-demo';
import { demoModule as developmentStrategySettings } from './development-strategy-settings-demo';
import { demoModule as deviceCertificateBanner } from './device-certificate-banner-demo';
import { demoModule as deviceCertificateDialog } from './device-certificate-dialog-demo';
import { demoModule as deviceEnrollmentDialog } from './device-enrollment-dialog-demo';
import { demoModule as dialogLayout } from './dialog-layout-demo';
import { demoModule as driveControl } from './drive-control-demo';
import { demoModule as driveOptionsMenu } from './drive-options-menu-demo';
import { demoModule as featureSettings } from './feature-settings-demo';
import { demoModule as fixedAspectTerminalCard } from './fixed-aspect-terminal-card-demo';
import { demoModule as floatingToolbar } from './floating-toolbar-demo';
import { demoModule as glanceGauge } from './glance-gauge-demo';
import { demoModule as glanceSparkline } from './glance-sparkline-demo';
import { demoModule as gridSidebar } from './grid-sidebar-demo';
import { demoModule as gridSidebarGauges } from './grid-sidebar-gauges-demo';
import { demoModule as groupRegistrySyncBanner } from './group-registry-sync-banner-demo';
import { demoModule as guidanceSettings } from './guidance-settings-demo';
import { demoModule as haltedSession } from './halted-session-demo';
import { demoModule as hostCallouts } from './host-callouts-demo';
import { demoModule as hostDiskSettings } from './host-disk-settings-demo';
import { demoModule as hostResourceDial } from './host-resource-dial-demo';
import { demoModule as hostResourceSummary } from './host-resource-summary-demo';
import { demoModule as hostStatsPage } from './host-stats-page-demo';
import { demoModule as hs1MigrationBanner } from './hs1-migration-banner-demo';
import { demoModule as inputDialogs } from './input-dialogs-demo';
import { demoModule as integrationPolicySettings } from './integration-policy-settings-demo';
import { demoModule as jobInspector } from './job-inspector-demo';
import { demoModule as jobSummary } from './job-summary-demo';
import { demoModule as jobs } from './jobs-demo';
import { demoModule as keyboardSettings } from './keyboard-settings-demo';
import { demoModule as list } from './list-demo';
import { demoModule as listHeader } from './list-header-demo';
import { demoModule as listItem } from './list-item-demo';
import { demoModule as manualModelDialog } from './manual-model-dialog-demo';
import { demoModule as markdownEditor } from './markdown-editor-demo';
import { demoModule as markdownPreview } from './markdown-preview-demo';
import { demoModule as mcpLaunchNoticeBanner } from './mcp-launch-notice-banner-demo';
import { demoModule as milestoneDialog } from './milestone-dialog-demo';
import { demoModule as milestoneFocusStrip } from './milestone-focus-strip-demo';
import { demoModule as milestoneInspector } from './milestone-inspector-demo';
import { demoModule as milestoneSettings } from './milestone-settings-demo';
import { demoModule as milestones } from './milestones-demo';
import { demoModule as minimizedTicketsControl } from './minimized-tickets-control-demo';
import { demoModule as notWorkingDialog } from './not-working-dialog-demo';
import { demoModule as noteCard } from './note-card-demo';
import { demoModule as noteComposer } from './note-composer-demo';
import { demoModule as noteDelivery } from './note-delivery-demo';
import { demoModule as noteMetadataDialog } from './note-metadata-dialog-demo';
import { demoModule as noteRepairProblemDialog } from './note-repair-problem-dialog-demo';
import { demoModule as noteRepairReview } from './note-repair-review-demo';
import { demoModule as notificationCard } from './notification-card-demo';
import { demoModule as notificationCenter } from './notification-center-demo';
import { demoModule as notificationChannelDialog } from './notification-channel-dialog-demo';
import { demoModule as notificationNavigation } from './notification-navigation-demo';
import { demoModule as notificationRuleDialog } from './notification-rule-dialog-demo';
import { demoModule as notificationSettings } from './notification-settings-demo';
import { demoModule as notificationsPausedBanner } from './notifications-paused-banner-demo';
import { demoModule as orchestration } from './orchestration-demo';
import { demoModule as orchestrationInspector } from './orchestration-inspector-demo';
import { demoModule as orchestrationLimitsHelp } from './orchestration-limits-help-demo';
import { demoModule as orchestrationPatternField } from './orchestration-pattern-field-demo';
import { demoModule as orchestrationPolicySettings } from './orchestration-policy-settings-demo';
import { demoModule as orchestrationProjectDetail } from './orchestration-project-detail-demo';
import { demoModule as orchestrationSettings } from './orchestration-settings-demo';
import { demoModule as orchestrationToolbar } from './orchestration-toolbar-demo';
import { demoModule as pendingAttachmentPicker } from './pending-attachment-picker-demo';
import { demoModule as permissionComponents } from './permission-components-demo';
import { demoModule as permissionRulesSettings } from './permission-rules-settings-demo';
import { demoModule as phaseReport } from './phase-report-demo';
import { demoModule as projectDialog } from './project-dialog-demo';
import { demoModule as projectGeneralSettings } from './project-general-settings-demo';
import { demoModule as projectLiveSection } from './project-live-section-demo';
import { demoModule as projectSetupWarningBanner } from './project-setup-warning-banner-demo';
import { demoModule as projectSidebar } from './project-sidebar-demo';
import { demoModule as projectSourceChoiceDialog } from './project-source-choice-dialog-demo';
import { demoModule as projectSummary } from './project-summary-demo';
import { demoModule as projectTab } from './project-tab-demo';
import { demoModule as projectTabs } from './project-tabs-demo';
import { demoModule as projectTimeZoneSetting } from './project-time-zone-setting-demo';
import { demoModule as providerIcon } from './provider-icon-demo';
import { demoModule as providerQueuePreview } from './provider-queue-preview-catalog-demo';
import { demoModule as providerSetupForm } from './provider-setup-form-demo';
import { demoModule as quickTicketComposer } from './quick-ticket-composer-demo';
import { demoModule as registeredProjectsSettings } from './registered-projects-settings-demo';
import { demoModule as remoteApprovalReminderBanner } from './remote-approval-reminder-banner-demo';
import { demoModule as remoteAuthScreen } from './remote-auth-screen-demo';
import { demoModule as remoteChangeDialog } from './remote-change-dialog-demo';
import { demoModule as remoteChangeSettings } from './remote-change-settings-demo';
import { demoModule as remoteDevicesSettings } from './remote-devices-settings-demo';
import { demoModule as remoteProjectPlaceholder } from './remote-project-placeholder-demo';
import { demoModule as remoteReconnectingBanner } from './remote-reconnecting-banner-demo';
import { demoModule as repositorySizeBanner } from './repository-size-banner-demo';
import { demoModule as repositorySize } from './repository-size-demo';
import { demoModule as repositoryStatus } from './repository-status-demo';
import { demoModule as repositorySummary } from './repository-summary-demo';
import { demoModule as resizableRegion } from './resizable-region-demo';
import { demoModule as savedViewDialog } from './saved-view-dialog-demo';
import { demoModule as searchScopeToolbar } from './search-scope-toolbar-demo';
import { demoModule as select } from './select-demo';
import { demoModule as serverBuildNoticeBanner } from './server-build-notice-banner-demo';
import { demoModule as settingScopeControl } from './setting-scope-control-demo';
import { demoModule as settingsNavigation } from './settings-navigation-demo';
import { demoModule as settingsWorkspace } from './settings-workspace-catalog-demo';
import { demoModule as setupSettings } from './setup-settings-demo';
import { demoModule as shellBanner } from './shell-banner-demo';
import { demoModule as sourceStaleNoticeBanner } from './source-stale-notice-banner-demo';
import { demoModule as stableValue } from './stable-value-demo';
import { demoModule as standby } from './standby-demo';
import { demoModule as standbySettings } from './standby-settings-demo';
import { demoModule as statsDashboard } from './stats-dashboard-demo';
import { demoModule as statsOvernight } from './stats-overnight-demo';
import { demoModule as statsProjectsTable } from './stats-projects-table-demo';
import { demoModule as statsRightNow } from './stats-right-now-demo';
import { demoModule as statsThisMac } from './stats-this-mac-demo';
import { demoModule as statusBadge } from './status-badge-demo';
import { demoModule as systems } from './systems-demo';
import { demoModule as systemsInspector } from './systems-inspector-demo';
import { demoModule as systemsSidebar } from './systems-sidebar-demo';
import { demoModule as tabBarItem } from './tab-bar-item-demo';
import { demoModule as tagChip } from './tag-chip-demo';
import { demoModule as terminalBulkInputDialog } from './terminal-bulk-input-dialog-demo';
import { demoModule as terminalComponents } from './terminal-components-demo';
import { demoModule as terminalCopyDialog } from './terminal-copy-dialog-demo';
import { demoModule as terminalDashboard } from './terminal-dashboard-demo';
import { demoModule as terminalEditMenu } from './terminal-edit-menu-demo';
import { demoModule as terminalFocusSearch } from './terminal-focus-search-demo';
import { demoModule as terminalKeyBar } from './terminal-key-bar-demo';
import { demoModule as terminalMemorySettings } from './terminal-memory-settings-demo';
import { demoModule as terminalPasteDialog } from './terminal-paste-dialog-demo';
import { demoModule as terminalRenameDialog } from './terminal-rename-dialog-demo';
import { demoModule as terminalTicketRail } from './terminal-ticket-rail-demo';
import { demoModule as terminalVisibility } from './terminal-visibility-demo';
import { demoModule as themePicker } from './theme-picker-demo';
import { demoModule as ticketBlockerDialog } from './ticket-blocker-dialog-demo';
import { demoModule as ticketBlockers } from './ticket-blockers-demo';
import { demoModule as ticketBoardColumn } from './ticket-board-column-demo';
import { demoModule as ticketBoard } from './ticket-board-demo';
import { demoModule as ticketCategorySelect } from './ticket-category-select-demo';
import { demoModule as ticketCloseDialog } from './ticket-close-dialog-demo';
import { demoModule as ticketCodeReview } from './ticket-code-review-demo';
import { demoModule as ticketCollections } from './ticket-collections-demo';
import { demoModule as ticketFollowUpLinkDialog } from './ticket-follow-up-link-dialog-demo';
import { demoModule as ticketGroup } from './ticket-group-demo';
import { demoModule as ticketGroupDialog } from './ticket-group-dialog-demo';
import { demoModule as ticketGroupMergeDialog } from './ticket-group-merge-dialog-demo';
import { demoModule as ticketGroupOperationBanner } from './ticket-group-operation-banner-demo';
import { demoModule as ticketGroupSettings } from './ticket-group-settings-demo';
import { demoModule as ticketGuidanceDialog } from './ticket-guidance-dialog-demo';
import { demoModule as ticketGuidanceSettings } from './ticket-guidance-settings-demo';
import { demoModule as ticketInfoPanel } from './ticket-info-panel-demo';
import { demoModule as ticketInspectorSkeleton } from './ticket-inspector-skeleton-demo';
import { demoModule as ticketJobIndicator } from './ticket-job-indicator-demo';
import { demoModule as ticketLinkChoiceDialog } from './ticket-link-choice-dialog-demo';
import { demoModule as ticketMetadata } from './ticket-metadata-demo';
import { demoModule as ticketPageMore } from './ticket-page-more-demo';
import { demoModule as ticketPrioritySelect } from './ticket-priority-select-demo';
import { demoModule as ticketReaderLoading } from './ticket-reader-loading-demo';
import { demoModule as ticketReferencePicker } from './ticket-reference-picker-demo';
import { demoModule as ticketRow } from './ticket-row-demo';
import { demoModule as ticketSearchField } from './ticket-search-field-demo';
import { demoModule as ticketSourcesSettings } from './ticket-sources-settings-demo';
import { demoModule as ticketStatusMenu } from './ticket-status-menu-demo';
import { demoModule as ticketStoreSyncBanner } from './ticket-store-sync-banner-demo';
import { demoModule as ticketTimeline } from './ticket-timeline-demo';
import { demoModule as toolbarControlGroup } from './toolbar-control-group-demo';
import { demoModule as toolbar } from './toolbar-demo';
import { demoModule as toolbarText } from './toolbar-text-demo';
import { demoModule as trashSettings } from './trash-settings-demo';
import { demoModule as valueTable } from './value-table-demo';
import { demoModule as viewNavigation } from './view-navigation-demo';
import { demoModule as workerColumns } from './worker-columns-catalog-demo';
import { demoModule as workspaceComponents } from './workspace-components-demo';
import { demoModule as workspaceHeader } from './workspace-header-demo';

/**
 * Every demo source file's catalog contribution. `wireDemoModules` installs their interactions in this
 * order, which follows the delegated listeners' original registration order, so capture/bubble and
 * stopPropagation interplay between modules is unchanged (HS2-HMVBZW).
 */
export const demoModules: readonly DemoModule[] = [
  jobs,
  ticketJobIndicator,
  jobSummary,
  jobInspector,
  projectDialog,
  desktopRemoteDialog,
  projectSourceChoiceDialog,
  appShell,
  projectTab,
  projectTabs,
  resizableRegion,
  connectionStateBanner,
  announcerOverlay,
  workspaceComponents,
  workerColumns,
  providerQueuePreview,
  workspaceHeader,
  quickTicketComposer,
  advisoryClaimNotice,
  ticketInspectorSkeleton,
  ticketReaderLoading,
  terminalTicketRail,
  ticketSearchField,
  notificationCard,
  corruptTicketInspector,
  haltedSession,
  noteDelivery,
  permissionComponents,
  notificationCenter,
  appChrome,
  floatingToolbar,
  tabBarItem,
  codexHooksNoticeBanner,
  codexInstructionBudgetBanner,
  mcpLaunchNoticeBanner,
  shellBanner,
  projectSetupWarningBanner,
  remoteProjectPlaceholder,
  remoteApprovalReminderBanner,
  deviceCertificateBanner,
  remoteReconnectingBanner,
  serverBuildNoticeBanner,
  sourceStaleNoticeBanner,
  clientUpdateNoticeBanner,
  ticketPageMore,
  appEmptyState,
  projectSidebar,
  projectSummary,
  hostResourceDial,
  stableValue,
  hostResourceSummary,
  hostStatsPage,
  aiAllowanceSummary,
  hostCallouts,
  repositorySummary,
  settingsNavigation,
  notificationNavigation,
  viewNavigation,
  commandNavigation,
  commandSettingsEditor,
  driveControl,
  driveOptionsMenu,
  aiToolSettings,
  guidanceSettings,
  commandScheduleDialog,
  dialogLayout,
  valueTable,
  hs1MigrationBanner,
  notificationsPausedBanner,
  terminalComponents,
  terminalDashboard,
  terminalKeyBar,
  terminalFocusSearch,
  fixedAspectTerminalCard,
  terminalEditMenu,
  terminalBulkInputDialog,
  terminalCopyDialog,
  terminalPasteDialog,
  terminalRenameDialog,
  appDialogs,
  ticketCloseDialog,
  ticketFollowUpLinkDialog,
  ticketBlockerDialog,
  ticketReferencePicker,
  conversationExportDialog,
  savedViewDialog,
  ticketLinkChoiceDialog,
  aiFeedbackDialog,
  manualModelDialog,
  inputDialogs,
  commandGroupDialog,
  attachmentFilenameEditor,
  terminalVisibility,
  contentTransition,
  repositoryStatus,
  changeEvidenceDialog,
  appLoadingIndicator,
  remoteAuthScreen,
  bootFailureScreen,
  aiConversation,
  connectionDetails,
  setupSettings,
  keyboardSettings,
  providerSetupForm,
  ticketSourcesSettings,
  accountsSettings,
  settingsWorkspace,
  developmentStrategySettings,
  integrationPolicySettings,
  trashSettings,
  terminalMemorySettings,
  permissionRulesSettings,
  notificationSettings,
  notificationChannelDialog,
  notificationRuleDialog,
  remoteDevicesSettings,
  deviceEnrollmentDialog,
  certificatePackageDialog,
  deviceCertificateDialog,
  projectGeneralSettings,
  projectTimeZoneSetting,
  settingScopeControl,
  orchestrationSettings,
  orchestrationPolicySettings,
  orchestrationLimitsHelp,
  orchestrationPatternField,
  orchestrationProjectDetail,
  registeredProjectsSettings,
  tagChip,
  statusBadge,
  confidenceCalibration,
  phaseReport,
  statsDashboard,
  repositorySize,
  repositorySizeBanner,
  ticketStoreSyncBanner,
  attachmentRepairDialog,
  groupRegistrySyncBanner,
  milestones,
  milestoneInspector,
  milestoneDialog,
  milestoneSettings,
  milestoneFocusStrip,
  ticketGroupSettings,
  ticketGroupMergeDialog,
  ticketGroupOperationBanner,
  automationSettings,
  automationRuleDialog,
  claimBackendSettings,
  claimBackendDialog,
  remoteChangeSettings,
  remoteChangeDialog,
  ticketGuidanceSettings,
  ticketGuidanceDialog,
  confidenceBadge,
  toolbarControlGroup,
  contentComponents,
  noteCard,
  noteRepairReview,
  noteRepairProblemDialog,
  noteMetadataDialog,
  noteComposer,
  markdownEditor,
  markdownPreview,
  aiContentLabel,
  bulkTicketDialog,
  ticketGroup,
  ticketGroupDialog,
  ticketMetadata,
  ticketCategorySelect,
  ticketPrioritySelect,
  ticketStatusMenu,
  ticketInfoPanel,
  ticketTimeline,
  ticketCodeReview,
  ticketBlockers,
  attachmentGallery,
  ticketRow,
  ticketCollections,
  ticketBoard,
  ticketBoardColumn,
  notWorkingDialog,
  pendingAttachmentPicker,
  commandRunDialog,
  confirmationDialog,
  toolbar,
  toolbarText,
  themePicker,
  providerIcon,
  select,
  searchScopeToolbar,
  minimizedTicketsControl,
  list,
  listItem,
  listHeader,
  choiceCard,
  glanceGauge,
  glanceSparkline,
  cpuCoreMeter,
  hostDiskSettings,
  addHostDiskDialog,
  featureSettings,
  statsRightNow,
  statsProjectsTable,
  statsThisMac,
  systems,
  systemsSidebar,
  systemsInspector,
  statsOvernight,
  projectLiveSection,
  gridSidebar,
  gridSidebarGauges,
  standby,
  standbySettings,
  awayDigest,
  orchestration,
  orchestrationToolbar,
  orchestrationInspector,
];

const entries = new Map<string, DemoEntry>();
for (const module of demoModules)
  for (const [id, entry] of Object.entries(module.entries)) {
    if (entries.has(id)) throw new Error(`Duplicate UX demo entry ${id}.`);
    entries.set(id, entry);
  }

/** The demo registered for a catalog entry, if its component demo exists yet. */
export function demoEntry(id: string): DemoEntry | undefined {
  return entries.get(id);
}

/** Every registered entry id, for catalog consistency checks. */
export function registeredDemoIds(): string[] {
  return [...entries.keys()];
}

/** Install every module's delegated interactions on the catalog root and return one disposer. */
export function wireDemoModules(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(wireAppComboboxes(document.body));
  for (const module of demoModules) if (module.wire) scope.add(module.wire(root));
  return () => {
    scope.dispose();
  };
}
