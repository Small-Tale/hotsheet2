import { openPopupMenu } from '@kerfjs/ui/popup-menu';
import { type ResizableRegionAxis, type ResizableRegionEdge } from '@kerfjs/ui/resizable-region';
import { placeSearchFieldCaret } from '@kerfjs/ui/search-field';
import { createSearchFieldModel } from '@kerfjs/ui/search-field-model';
import { wireNavStack } from '@kerfjs/ui/wire-nav-stack';
import { wirePagedViews } from '@kerfjs/ui/wire-paged-views';
import { wireWorkbench } from '@kerfjs/ui/wire-workbench';
import { batch, computed, effect, mount, type SafeHtml, signal } from 'kerfjs';

import {
  claimEtaPresentation,
  isTicketActivelyWorkedOn,
  phaseEstimatePresentation,
  projectTabTicketState,
} from '../active-ticket-work';
import { filterAdvancedSearchResults, needsLocalSearchEvaluation } from '../advanced-search';
import {
  activeAdvisoryOperationId,
  advisoryProviderUnreachable,
  advisoryRenewExpiry,
  createAdvisoryClaimResource,
} from '../advisory-claim-resource';
import { conversationError, EMPTY_CONVERSATION } from '../ai-conversation';
import { configuredAiToolOrder, usesDefaultDrive } from '../ai-provider-defaults';
import {
  Api,
  ApiHttpError,
  type Capabilities,
  type CheckoutTicketCounts,
  type CheckoutTicketQuery,
  type CommandDefinition,
  type CommandLaunch,
  type CorruptTicket,
  type CustomView,
  type DevelopmentStrategyReport,
  type DuplicateBacklink,
  type FullTicket,
  type GuidanceAction,
  type GuidanceBatchReview,
  type GuidanceBatchSource,
  type GuidanceInterviewReview,
  type GuidanceOverview,
  type GuidanceRecommendationDecision,
  type GuidanceRecommendationReport,
  type GuidanceRulePreview,
  type GuidanceSourceReview,
  type GuidanceSourceUpdate,
  type IntegrationStrategyPolicy,
  type IntegrationStrategyReport,
  type Note,
  type NoteDoctorReport,
  type PollResponse,
  type ProviderOutboxOperation,
  type RulesyncUpdateReport,
  type TicketRow as WireTicketRow,
  type TicketUsage,
  TurnStreamReplayGuard,
} from '../api';
import {
  type AppRegionId,
  loadAppRegionSize,
  normalizeAppRegionSize,
  saveAppRegionSize,
  terminalDrawerMinimum,
} from '../app-region-resize';
import { type AppToastItem, showAppToast } from '../app-toast';
import type { AttachmentFilenameEditing } from '../attachment-filename-editing';
import { type AttachmentLabelConflict, type AttachmentLabelEditing } from '../attachment-label-editing';
import { automationCommandChoices, automationDraftFromBuiltIn } from '../automation-rules';
import {
  AUTOMATION_SETTINGS_PAGE,
  automationIdsByKind,
  automationSelectionIds,
  automationSelectionItem,
} from '../automation-selection';
import { type BoardColumnPage, isPerColumnBoardView } from '../board-pagination';
import { createBreakpointRailMotion } from '../breakpoint-rail-motion';
import { browserOutboxId, browserRandomId } from '../browser-id';
import {
  READER_LARGE_TEXT_STORAGE_KEY,
  REMEMBERED_OPEN_PROJECTS_KEY,
  SHOW_LOADING_ACTIVITY_STORAGE_KEY,
  TERMINAL_DRAWER_OPEN_STORAGE_KEY,
  TERMINAL_FIT_STORAGE_KEYS,
  TERMINAL_NAMES_STORAGE_KEY,
} from '../browser-storage';
import { type BulkUpdateProgress, createBulkUpdateProgress } from '../bulk-update-progress';
import { DirectPollSlots } from '../change-poll-slots';
import { claimHolderName } from '../claim-holder';
import { createClientNotifications } from '../client-notifications';
import {
  browserSessionLifetime,
  canManageRemoteDevices,
  isRemoteClient,
  stampedBrowserAuthMode,
} from '../client-origin';
import { createServerProtocolNotices, noteHostClientBuild } from '../client-update-notice';
import { createLocalRunStarts, mergeRefreshedCommandRuns } from '../command-run-refresh';
import { commandSettingsDraftJson } from '../command-settings-workflow';
import { AI_BACKUP_SETTINGS_PAGE } from '../components/ai-backup-providers-menu';
import { type AiFeedbackDialogState } from '../components/ai-feedback-dialog';
import { APP_WORKBENCH_ID } from '../components/app-shell';
import { AttachmentRepairDialog } from '../components/attachment-repair-dialog';
import { wireAutomationSettings } from '../components/automation-settings-interactions';
import { type BulkTicketDialogState } from '../components/bulk-ticket-dialog';
import { DEFAULT_TICKET_CATEGORIES } from '../components/category-presentation';
import { wireClaimBackendSettings } from '../components/claim-backend-settings-interactions';
import { COMMAND_SETTINGS_PAGE } from '../components/command-settings-menu';
import type { ConfidenceCalibrationState } from '../components/confidence-calibration';
import {
  allowanceReason,
  allowIntegration,
  changeDevelopmentStrategyField,
  type DevelopmentStrategyDraft,
  draftFromDevelopmentReport,
  INTEGRATION_LABELS,
  integrationAllowed,
  NEW_CUSTOM,
  policyFromDevelopmentDraft,
  requiredIntegration,
  selectDevelopmentStrategy,
} from '../components/development-strategy-settings-interactions';
import { DeviceCertificateBanner } from '../components/device-certificate-banner';
import { DeviceCertificateDialog } from '../components/device-certificate-dialog';
import {
  allowIntegrationWith,
  changeIntegrationAllowField,
  type IntegrationAllowDraft,
  integrationAllowDraft,
  withIntegrationDefault,
  withoutIntegration,
} from '../components/integration-policy-interactions';
import { jobInspectorPanel } from '../components/job-inspector';
import { LiveCiContextMenu, type LiveCiMenuState } from '../components/live-ci-context-menu';
import { wireLiveCiMenu } from '../components/live-ci-menu-interactions';
import type { MarkdownEditorMode } from '../components/markdown-editor';
import { MilestoneDialog } from '../components/milestone-dialog';
import { milestoneInspectorPanel } from '../components/milestone-inspector';
import { type NewTicketDestination } from '../components/new-ticket-destination';
import { NoteDeliveryPopup } from '../components/note-delivery-popup';
import {
  NO_RESPONSE_LINK,
  type NoteMetadataDialogState,
  type NoteMetadataMode,
} from '../components/note-metadata-dialog';
import { NoteRepairReview } from '../components/note-repair-review';
import { type NotificationView } from '../components/notification-navigation';
import { OrchestrationDecisionsDialog } from '../components/orchestration-decisions-dialog';
import { orchestrationInspectorPanel } from '../components/orchestration-inspector';
import { OrchestrationTemplateDialog } from '../components/orchestration-template-dialog';
import { OrchestrationTemplateEditor } from '../components/orchestration-template-editor';
import { templateSettingsRows } from '../components/orchestration-template-settings';
import { ORCHESTRATION_TEMPLATES_SETTINGS_PAGE } from '../components/orchestration-template-settings-menu';
import { OrchestrationToolbar } from '../components/orchestration-toolbar';
import { OrchestrationTriggerDialog } from '../components/orchestration-trigger-dialog';
import { permissionRulesPage, permissionRulesSurfaceOf } from '../components/permission-rules-menu';
import { phaseReportQuery, type PhaseReportRange, type PhaseReportState } from '../components/phase-report';
import { type ProjectCloseDialogState } from '../components/project-close-dialog';
import { projectRestoreTabId } from '../components/project-restore-error';
import { PROJECT_SIDEBAR_PAGED_VIEW_ID } from '../components/project-sidebar';
import { type ProjectTabBarMode } from '../components/project-tab-bar';
import { type AppTabMenuState } from '../components/project-tab-context-menu';
import {
  focusQuickTicketComposerTitle,
  quickTicketComposerHidden,
  quickTicketComposerPanel,
  showQuickTicketComposer,
} from '../components/quick-ticket-composer';
import { REGISTERED_PROJECTS_SETTINGS_PAGE } from '../components/registered-projects-settings';
import { wireRemoteChangeSettings } from '../components/remote-change-settings-interactions';
import type { CompactionPreviewState, RepositorySizeState } from '../components/repository-size';
import { SavedViewContextMenu } from '../components/saved-view-context-menu';
import { ServerBusyBars } from '../components/server-busy-bars';
import { ServerBusyMessage } from '../components/server-busy-message';
import { type SettingsCategory, settingsCategoryShown } from '../components/settings-navigation';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import type { StatsDashboardState } from '../components/stats-dashboard';
import type { TicketStatus } from '../components/status-badge';
import { type TerminalCopyState } from '../components/terminal-copy-dialog';
import { type TerminalDashboardGroup } from '../components/terminal-dashboard';
import { type TerminalEditMenuState } from '../components/terminal-edit-menu';
import { GRID_SIDEBAR_PAGED_VIEW_ID } from '../components/terminal-operations-sidebar';
import { type TerminalPasteState } from '../components/terminal-paste-dialog';
import { type TerminalRenameTarget } from '../components/terminal-rename-dialog';
import { type TerminalVisibilityMenuState } from '../components/terminal-visibility-dialog';
import { type TerminalVisibilityNamePrompt } from '../components/terminal-visibility-name-dialog';
import { type TicketCloseDialogState } from '../components/ticket-close-dialog';
import { wireTicketGroupSettings } from '../components/ticket-group-settings-interactions';
import { wireTicketGuidanceSettings } from '../components/ticket-guidance-settings-interactions';
import { type InspectorTab } from '../components/ticket-inspector';
import { type TicketLinkChoice } from '../components/ticket-link-choice-dialog';
import { type TicketReaderDialogElement } from '../components/ticket-reader';
import type { TicketPriority, TicketRowProps } from '../components/ticket-row';
import { wireTicketSchedule } from '../components/ticket-schedule-interactions';
import { restoreTicketSelection } from '../components/ticket-selection';
import { TICKET_SOURCES_SETTINGS_PAGE } from '../components/ticket-sources-settings-menu';
import { type TrashRetentionDraft, type TrashRetentionFeedback } from '../components/trash-settings';
import { WorkerGitStatusDialog } from '../components/worker-git-status-dialog';
import {
  type WorkspaceSort,
  type WorkspaceSortDirection,
  type WorkspaceViewMode,
} from '../components/workspace-header';
import { createComposerRestoreIntent } from '../composer-restore-intent';
import { createConfirmation } from '../confirmation';
import { type MenuTrigger, viewportSafePointerPosition } from '../context-menu-position';
import {
  chatContinueView,
  type ChatLimitSubject,
  haltContinueTool,
  isLimitHalt,
  trackLimitBlockedChats,
} from '../continue-offer';
import { withControlledOpen } from '../controlled-open';
import { conversationComposers } from '../conversation-composers';
import { openConversationStorage } from '../conversation-persistence';
import { createConversationRowFocusContinuity } from '../conversation-row-focus';
import { createConversationUnreadTracker, trackDocumentVisibility } from '../conversation-unread';
import { copyText } from '../copy-text';
import {
  aiCommandRunMessage,
  customAiCommandSignal,
  customAiCommandTicket,
  HOTSHEET_SKILL_SIGNAL,
  seedAiCommandRun,
} from '../custom-ai-command';
import { listenForDesktopRecovery } from '../desktop-recovery-flush';
import { syncDesktopWindowTheme } from '../desktop-window-theme';
import { developmentStrategyTagSuggestions } from '../development-strategy-tags';
import { deviceCertificateNotice, deviceCertificateReadable } from '../device-certificate-model';
import { draftFiles } from '../draft-file-recovery';
import { flushDraftInputs } from '../draft-input-coalescing';
import { type PendingDrawerTab } from '../drawer-tab-order';
import { createDriveContextReadings } from '../drive-context-reading';
import { featureOn, featureSettings, shellModeEnabled, viewModeHidden } from '../feature-areas';
import { createAiConfigurationController } from '../features/ai-configuration';
import { createAnnouncerController } from '../features/announcer-controller';
import { createAttachmentRepairController } from '../features/attachment-repair';
import { createAutomaticTicketGrouping } from '../features/automatic-ticket-grouping';
import { createAutomationBuiltInsSettings } from '../features/automation-built-ins-settings';
import { createAutomationRulesSettings } from '../features/automation-rules-settings';
import { createBoardColumnPaging } from '../features/board-column-paging';
import { createBrowserGrants } from '../features/browser-grants';
import { createClaimBackendSettings } from '../features/claim-backend-settings';
import { createClaimClockController } from '../features/claim-clock';
import { createCommandSchedulesController } from '../features/command-schedules';
import { createCommandsController } from '../features/commands';
import { createConversationArchiveController } from '../features/conversation-archive';
import { createCorruptTicketRecoveryController } from '../features/corrupt-ticket-recovery';
import { createDeviceCertificateRenewal } from '../features/device-certificate-renewal';
import { createDriveConversationsController } from '../features/drive-conversations';
import { createFeatureAreasController } from '../features/feature-areas';
import { createFollowUpLinkController } from '../features/follow-up-link';
import { createGalleryController } from '../features/gallery';
import { createHaltedSessionsController } from '../features/halted-sessions';
import { createHotSheetApp } from '../features/hot-sheet-app';
import { createHotSheetShell } from '../features/hot-sheet-shell';
import { createInspectorSurface } from '../features/inspector-surface';
import { createLinkedReaderSubjects } from '../features/linked-reader-subject';
import { createMilestoneMemberRows } from '../features/milestone-member-rows';
import { createMilestoneRegistry } from '../features/milestone-registry';
import { createMilestoneSettings, milestoneSettingsKey } from '../features/milestone-settings';
import { createMilestoneWorkFocus } from '../features/milestone-work-focus';
import { createMilestoneWorkspace } from '../features/milestone-workspace';
import { createMinimizedComposer } from '../features/minimized-composer';
import { createMinimizedDialogs, nextFrames } from '../features/minimized-dialogs';
import { createMinimizedPromptsKind } from '../features/minimized-prompts';
import { createMinimizedReaders } from '../features/minimized-readers';
import { createNotificationSettings } from '../features/notification-settings';
import {
  createOrchestrationSettingsSurface,
  type OrchestrationSettingsSurface,
} from '../features/orchestration-settings-surface';
import { createOrchestrationTargetLines, targetLinesHalvesFor } from '../features/orchestration-target-lines';
import {
  createOrchestrationViewController,
  createServerPlanner,
  orchestrationPersonId,
} from '../features/orchestration-view';
import { createPairingRequests, pairingRequestNotice, renewalRequestNotice } from '../features/pairing-requests';
import { createPermissionsController } from '../features/permissions';
import {
  changeStreamSharedWorkerEnabled,
  changeStreamWorkerEnabled,
  createProjectChangeStreamsController,
} from '../features/project-change-streams';
import { createProjectCloseController } from '../features/project-close';
import { createProjectLifecycleController } from '../features/project-lifecycle';
import {
  type CachedProjectProjection,
  createProjectRefresh,
  type ProjectRefreshOptions,
  sameTicketQuery,
} from '../features/project-refresh';
import { leaveProjectTicketEdits } from '../features/project-switch-edits';
import { createProjectSwitchSetting } from '../features/project-switch-setting';
import { createProjectTeardown } from '../features/project-teardown';
import { createProjectTimeZoneSettings } from '../features/project-time-zone-settings';
import { createReaderLayersSurface } from '../features/reader-layers-surface';
import { createRegisteredProjects } from '../features/registered-projects';
import {
  BROWSER_APPROVAL_SCOPE,
  createRemoteApprovalReminders,
  sessionLifetimeOf,
} from '../features/remote-approval-reminders';
import { createRemoteChangeSettings } from '../features/remote-change-settings';
import { createRemoteDevices, DEVICE_ENROLLMENT_ID } from '../features/remote-devices';
import { createRepositoryController } from '../features/repository';
import { createSavedViewsController } from '../features/saved-views';
import { createSettingScopeSettings } from '../features/setting-scope-settings';
import { createSettingsSurface } from '../features/settings-surface';
import { createSidebarSurface } from '../features/sidebar-surface';
import { createStandbyController } from '../features/standby';
import { createStatsGlanceController } from '../features/stats-glance';
import { createSystemsController } from '../features/systems';
import { createTerminalDashboardController } from '../features/terminal-dashboard';
import { createTerminalDrawerController } from '../features/terminal-drawer';
import {
  createTerminalDrawerGeometryController,
  currentMobileViewportGeometry,
} from '../features/terminal-drawer-geometry';
import { createTerminalLimitsSettings } from '../features/terminal-limits-settings';
import { createTerminalNamesController } from '../features/terminal-names';
import { createTerminalOperationsSurface } from '../features/terminal-operations-surface';
import { createTerminalPresentation } from '../features/terminal-presentation';
import { createTerminalRailSurface } from '../features/terminal-rail-surface';
import { createTerminalViewportsController } from '../features/terminal-viewports';
import { createTicketBlockersController } from '../features/ticket-blockers';
import { createTicketGroupSettingsController } from '../features/ticket-group-settings';
import { createTicketGroupsController } from '../features/ticket-groups';
import { createTicketGuidanceSettings } from '../features/ticket-guidance-settings';
import { createTicketScheduleEditor } from '../features/ticket-schedule-editor';
import { createTicketStoreSync } from '../features/ticket-store-sync';
import { createTicketViewSurface } from '../features/ticket-view-surface';
import { createTicketWorkflows } from '../features/ticket-workflows';
import { createWorkerGitStatusController } from '../features/worker-git-status';
import { createWorkspaceSearchController, type SidebarSearchCounts } from '../features/workspace-search';
import { createWorkspaceSurface } from '../features/workspace-surface';
import { feedbackDeliveryNotice } from '../feedback-delivery-summary';
import { type InlineFeedbackReply } from '../feedback-replies';
import { createFeedbackResponseDrafts } from '../feedback-response-drafts';
import { feedbackSessionLabel } from '../feedback-session-labels';
import { syncFocusedDraftControl } from '../focused-draft-sync';
import { createGuidanceSearchModel } from '../guidance-search-model';
import {
  guidanceUpdateBuildIdentity,
  type GuidanceUpdateCacheEntry,
  guidanceUpdateCacheIsFresh,
} from '../guidance-update-cache';
import { projectHaltedSessions } from '../halted-sessions';
import { createChannelHostCpuFeed, createChannelHostHardwareFeed } from '../host-channel-feed';
import { createHostCpuFeed, createHostPollFeed } from '../host-cpu-feed';
import { createHostDiskChoices } from '../host-disk-choices';
import { hostGaugeReadings } from '../host-gauges';
import { createHostHealthResource, createProviderUsageResource } from '../host-health-resource';
import { effectiveSearch, type InlineSearchToken, orderedSearchText } from '../inline-search';
import { beginInteractionTiming } from '../interaction-performance';
import { wireJobs } from '../interactions/jobs';
import { wireMilestoneFocus } from '../interactions/milestone-focus';
import {
  MILESTONE_SETTINGS_PAGE,
  openMilestoneCardMenu,
  wireMilestoneSettings,
} from '../interactions/milestone-settings';
import { wireMilestones } from '../interactions/milestones';
import type { DetailsFinishTask, NotWorkingTarget, PendingEvidence, Project } from '../interactions/types';
import { jobHasStarted } from '../job-presentation';
import { findSelectedJob } from '../job-selection';
import { collectionShowsJobs } from '../jobs-resource';
import { errorText, stringArray, tryParseJson } from '../json-value';
import { isAppleShortcutPlatform, loadShortcutOverrides, type ShortcutChord } from '../keyboard-shortcuts';
import { createLaunchAvailability } from '../launch-availability';
import { LAUNCH_PHASE_THRESHOLD_MS } from '../launch-screen';
import { createLiveStateStore } from '../live-state';
import { localBridge } from '../local-bridge-client';
import { LocalTicketChangeAcknowledgements } from '../local-ticket-changes';
import { machineSettingsKey, machineSettingsProject } from '../machine-settings-source';
import { milestoneMemberLink } from '../milestone-display';
import {
  focusMilestones,
  isMilestoneFocusView,
  loadMilestoneFocus,
  type MilestoneFocus,
  type MilestoneFocusView,
  type RememberedMilestoneFocus,
  saveMilestoneFocus,
  withMilestoneFocus,
} from '../milestone-focus';
import { loadMinimizedComposers, type MinimizedComposer } from '../minimized-composer';
import { minimizedProjectHeadings } from '../minimized-dialogs';
import { loadMinimizedReaders, type MinimizedReader } from '../minimized-readers';
import { isMobileViewport, isSidePanelPortal, MOBILE_BREAKPOINT } from '../mobile-layout';
import { loadMobileTerminalColumns } from '../mobile-terminal-columns';
import { INACTIVE_MOBILE_TERMINAL_FOCUS } from '../mobile-terminal-focus';
import { presentClientNotification, sendSystemNotification } from '../native-notifications';
import {
  isNativeStoreSource,
  type ProjectTicketSources,
  resolveNewTicketSource,
  writeBehindConnectionIds,
} from '../new-ticket-source';
import { noteRepairTurn } from '../note-repair-conversation';
import { noteRepairProblemDescription } from '../note-repair-problem';
import { previewNoteRepair } from '../note-repair-proposal';
import { responseLinkLabel, responseLinkTargets, responseLinkUnavailable } from '../note-response-link';
import {
  NOTIFICATION_SETTINGS_PAGE,
  notificationItemIds,
  notificationItemOf,
} from '../notification-settings-selection';
import { orchestrationToolbarSelection } from '../orchestration-settings-selection';
import { mergeRetainedCreatedRows, PendingCreatedTickets, prependCreatedTicketRow } from '../pending-created-tickets';
import { PHONE_WORKSPACE_READER, phoneNavigationBackTarget, phoneNavigationEntries } from '../phone-navigation';
import { createPhoneNavigationHistory } from '../phone-navigation-history';
import { priorityFromWire } from '../priority-wire';
import { afterBrowserPaint } from '../project-activation';
import { commandJobFor, commandJobKey, isProjectCommandJob } from '../project-command-jobs';
import { type DrawerAIChat } from '../project-drive';
import { createProjectJobs } from '../project-jobs';
import { hostCallouts, liveCiClockRunning, projectLiveSummary, workersLive } from '../project-live-summary';
import {
  loadMinimizedProjects,
  minimizeProject,
  restoreProject,
  saveMinimizedProjects,
  visibleProjectIds,
} from '../project-minimization';
import { createProjectSessionRecovery, reopenProjectSession } from '../project-session-recovery';
import { openProjectFetch, restoreRememberedProjects } from '../project-startup';
import { projectTabActionFit } from '../project-tab-action-fit';
import { reselectReturnsHome } from '../project-tab-home';
import {
  loadProjectTabOrder,
  PENDING_PROJECT_TAB_PREFIX,
  pendingRestoreRoots,
  projectStripOrderKey,
  projectTabRanks,
  reorderProjectStrip,
} from '../project-tab-order';
import { createProjectTabRefreshCoordinator } from '../project-tab-refresh';
import {
  appendUniqueTicketRows,
  BOARD_COLUMN_PAGE_SIZE,
  isStaleTicketCursorError,
  loadProjectTicketRefresh,
  type ProjectTicketRefresh,
} from '../project-ticket-refresh';
import { createProjectWarmCache } from '../project-warm-cache';
import { allowanceSummary } from '../provider-allowances';
import { createProviderQueueObservation, type ProviderQueueState } from '../provider-queue-observation';
import { channelSocketSharingMode, createChannelSocketSharing } from '../realtime-channel-sharing';
import { createRealtimeChannels, type RealtimeChannels } from '../realtime-channels';
import { entryOf } from '../record-entry';
import { createRefreshBarrier } from '../refresh-barrier';
import { formatRelativeTime } from '../relative-time';
import { requestBrowserRenewal } from '../remote-auth-client';
import { deviceTime } from '../remote-devices-model';
import {
  deviceEnrollmentDisabledReason,
  REMOTE_DEVICES_SETTINGS_PAGE,
  remoteDevicesItemIds,
} from '../remote-devices-selection';
import { createRemoteHostHealth, createRemoteProviderUsage, projectHostHealth } from '../remote-host-health';
import { allProjectLiveStates, createRemoteLiveStates, projectLiveStates, projectStoreId } from '../remote-live-states';
import {
  desktopRemoteCredentialAccess,
  desktopRemoteDiscover,
  desktopRemoteForget,
  desktopRemoteOpen,
  desktopRemoteRenew,
  desktopRemoteSelected,
  desktopRemoteServers as listDesktopRemoteServers,
  desktopRemoteSession,
} from '../remote-projects/client';
import { watchCredentialAccess } from '../remote-projects/credential-access';
import { loadRemoteHostNames, rememberRemoteHostNames, saveRemoteHostNames } from '../remote-projects/host-names';
import { isRemoteProjectId, parseRemoteProjectId } from '../remote-projects/identity';
import {
  createRemoteReconnect,
  REMOTE_STREAM_DOWN_GRACE_MS,
  remotePlaceholderProjectId,
  remotePlaceholderTabId,
  remoteTabPlaceholders,
  wireRemoteReconnectWakeups,
} from '../remote-projects/reconnect';
import {
  createRemoteSessionFollower,
  drawerAccessNotice,
  type RemoteSessionAccess,
  remoteSessionAccess,
} from '../remote-session-access';
import { remoteFailureKind, remoteFailureText } from '../remote-session-lifetime';
import { remoteTabToReveal } from '../remote-tab-reveal';
import { createRenderMetrics } from '../render-metrics';
import { computeServerBusyBarCount, serverBusy, serverBusyMessage } from '../server-busy';
import { serverClocks } from '../server-clock';
import { parseGuidanceSourceUpdates } from '../server-response-parsers';
import { restoreSectionTabs, selectionRestorable, type SessionSectionTabs } from '../session-restore-guard';
import {
  AUTO_GROUP_NEW_TICKETS_KEY,
  AUTOMATION_SCOPED_KEYS,
  GUIDANCE_SCOPED_KEYS,
  PERMISSION_AUTOMATION_KEY,
  PERMISSIONS_SCOPED_KEYS,
  PROJECT_GENERAL_SCOPED_KEYS,
  SHARED_SETTING_WRITE_TOAST,
  TERMINAL_SHELL_HISTORY_KEY,
  TERMINALS_SCOPED_KEYS,
  TIME_ZONE_KEY,
  TRASH_CLEANUP_DAYS_KEY,
} from '../setting-scopes';
import { pruneSettingsSelection } from '../settings-selection';
import {
  SELECTABLE_SETTINGS_PAGES,
  setSettingsSelection,
  settingsSelectionMenu,
  settingsSelectionMenuOf,
  settingsSelectionOf,
} from '../settings-selection-state';
import { createSidebarHostCpu, createSidebarHostFeed, sidebarCpuHostKey } from '../sidebar-host-cpu';
import { systemJobColumns } from '../system-jobs';
import { interleaveByRank, type TabDropPosition } from '../tab-order';
import type { TerminalBulkInputState } from '../terminal-bulk-input';
import {
  TERMINAL_GRID_DEFAULT_ACROSS,
  TERMINAL_GRID_DEFAULT_HIGH,
  TERMINAL_GRID_DEFAULT_PHONE,
} from '../terminal-grid-layout';
import { consumeTerminalModifiers, NO_TERMINAL_MODIFIERS, type TerminalModifiers } from '../terminal-keys';
import { onTerminalLimitsChange } from '../terminal-limits';
import { parseTerminalNames } from '../terminal-names';
import { terminalDrawerActivation } from '../terminal-project-scope';
import { type TerminalSearchResults } from '../terminal-search';
import { wireTerminalSearchCountFit } from '../terminal-search-count-fit';
import { parseTerminalVisibilityState, TERMINAL_VISIBILITY_STORAGE_KEY } from '../terminal-visibility';
import { applyThemePreference, readThemePreference } from '../theme-preference';
import { hasUnresolvedBlocker } from '../ticket-blocking';
import { BulkTicketMutationSequencer, ticketUpNextDisabledReason } from '../ticket-bulk-operations';
import { loadLastTicketCategory } from '../ticket-category-preference';
import { type DuplicateTarget } from '../ticket-close';
import { ticketCompletionTrend } from '../ticket-completion-trend';
import { aiCreatorLabel } from '../ticket-creator';
import { parseTicketDeepLink, type TicketDeepLink, ticketDeepLinkRoot } from '../ticket-deep-link';
import {
  loadTicketEditorSizes,
  manuallyResizedTicketEditorHeight,
  type TicketEditorPresentation,
  ticketEditorSizeVariable,
} from '../ticket-editor-size';
import {
  mergedEditNotice,
  reconcileActiveDraft,
  reconcileReaderNoteDraft,
  rederivesOpenConflict,
  type TicketFieldConflict,
} from '../ticket-field-reconciliation';
import { followUpLinkAvailability } from '../ticket-follow-up-link';
import { projectTicketGroupName } from '../ticket-group-state';
import { clusterTicketsByGroup, ticketGroupValue } from '../ticket-groups';
import { linkedTicketJobs, ticketJobIndicator, ticketJobsState } from '../ticket-jobs';
import { resolveTicketLink, type TicketLinkMatch, ticketReferenceInProject } from '../ticket-link-resolution';
import { milestoneAssignmentChoices, ticketMilestoneFields } from '../ticket-milestone-fields';
import { waitForTicketMotionSettled } from '../ticket-motion';
import { TicketNoteWindows } from '../ticket-note-window';
import { type ClipboardTicket, type TicketHistory, type TicketSnapshot } from '../ticket-operations';
import {
  carryTicketReaderEditFocus,
  focusTopTicketReader,
  rememberTicketReaderOpener,
  restoreTicketReaderFocus,
  type TicketReaderFocusOpener,
} from '../ticket-reader-focus';
import { createPendingTicketReader, type PendingTicketReader } from '../ticket-reader-pending';
import {
  activeTicketReaderProject,
  popTicketReaderFrame,
  pushTicketReaderFrame,
  ticketReaderEditState,
  type TicketReaderFrame,
} from '../ticket-reader-stack';
import { defersContainedListScrollRestore } from '../ticket-row-containment';
import { createTicketRowFocusContinuity } from '../ticket-row-focus';
import { browserClampGuardHost, TicketScrollClampGuard, wireTicketScrollClampGuard } from '../ticket-scroll-clamp';
import { TicketScrollMemory } from '../ticket-scroll-state';
import { replaceTicketSearch } from '../ticket-search-model';
import type { TicketTitleEditSurface } from '../ticket-title-editing';
import {
  customTicketViewKey,
  isArchivedTicket,
  isOpenTicket,
  isQueuedTicket,
  isTrashedTicket,
  selectionAfterTicketViewChange,
  type TicketScope,
  ticketsForView,
  type TicketView,
  ticketViewQuery,
} from '../ticket-views';
import { createBrowserToastClearance, findToastObstacle } from '../toast-clearance';
import { createToastLifetime } from '../toast-lifetime';
import { createToastPresentation } from '../toast-presentation';
import { trackReactiveRead } from '../track-reactive-read';
import { createTrackedSizeObserver } from '../tracked-size-observer';
import { createTrailingTask } from '../trailing-task';
import { createTurnClock } from '../turn-clock';
import { createWorkerTicketRefresh } from '../worker-ticket-refresh';
import { departConfirmation } from '../worker-train';
import {
  qualifiedWorkerTicket,
  togglePastWorkersFor,
  type WorkerCoverageSource,
  type WorkerSourceError,
  type WorkerTicketDetails,
  type WorkerView,
} from '../worker-view-model';
import { startWorkerViewStream } from '../worker-view-stream';
import {
  loadWorkspacePreferences,
  saveWorkspacePreferences,
  sortableWorkspaceView,
  type TicketWorkspaceViewMode,
} from '../workspace-preferences';
import {
  activeProjectRoot,
  collectDraftFiles,
  loadProjectWorkspaceSession,
  renewBrowserDraftOwner,
  saveActiveProjectRoot,
  saveProjectWorkspaceSession,
  type StoredPendingAttachment,
} from '../workspace-session';
import { compareWorkspaceTickets } from '../workspace-ticket-sort';
import { wireTicketRailToolbarVisibility, wireWorkspaceToolbarVisibility } from '../workspace-toolbar-visibility';
import type { OrchestrationProjectViewMode } from '../workspace-view-memory';
import { installDevelopmentDiagnostics } from './development-bootstrap';
import { createHotSheetInteractionBindings, type InteractionBindingsPort } from './interaction-bindings';
import { wireHotSheetInteractions } from './wire-interactions';

/**
 * Create and start one Hot Sheet browser application runtime. The returned `disposeInteractions`
 * removes every delegated and native interaction listener the runtime registered.
 */
/** A warm project's list continuation: the cursor and the exact query that issued it (HS2-38MPMC). */
interface TicketCursorPosition {
  cursor?: string;
  query: CheckoutTicketQuery;
}

export async function startHotSheetWebClient(
  options: { desktopStorage?: { reportFailuresTo(reporter: (message: string) => void): void } } = {},
) {
  const deferContainedListScrollRestore = defersContainedListScrollRestore(navigator.userAgent);
  const openingConversationStorage = openConversationStorage();
  await installDevelopmentDiagnostics();
  const turnStreamReplayGuard = new TurnStreamReplayGuard();
  const localTicketChangeAcknowledgements = new LocalTicketChangeAcknowledgements();
  // Retains just-created rows so an eventually-consistent index that hasn't indexed them yet
  // cannot drop them from a background refresh (HS2-Y5PDHW).
  const pendingCreatedTickets = new PendingCreatedTickets();
  const turnStreamEvents = (response: PollResponse) => turnStreamReplayGuard.events(response);

  loadTicketEditorSizes(localStorage, document.documentElement.style);

  const projects = signal<Project[]>([]),
    minimizedProjectIds = signal(loadMinimizedProjects(localStorage)),
    selectedProjectId = signal(''),
    tickets = signal<WireTicketRow[]>([]),
    ticketRowsByProject = signal<Record<string, WireTicketRow[]>>({}),
    providerOutboxOperations = signal<Record<string, ProviderOutboxOperation | undefined>>({}),
    corruptTickets = signal<CorruptTicket[]>([]),
    selectedTicket = signal<FullTicket | null>(null);
  const workerViews = signal<Record<string, WorkerView>>({}),
    workerDetails = signal<WorkerTicketDetails>({}),
    workerErrors = signal<Record<string, WorkerSourceError>>({}),
    // HS2-7WE7CQ: the project's sources for Workers coverage; undefined while not loaded.
    workerSources = signal<WorkerCoverageSource[] | undefined>(undefined),
    workerLoading = signal(false),
    // HS2-CPBSG9: the project whose Workers view shows past workers; another project starts hidden.
    workerShowPast = signal<string | undefined>(undefined);
  // HS2-15VJSS: one Depart Now confirmation or request at a time.
  let trainDeparting = false;
  const developmentReports = signal<Record<string, DevelopmentStrategyReport | undefined>>({}),
    developmentDrafts = signal<Record<string, DevelopmentStrategyDraft | undefined>>({}),
    // HS2-XKRY3K: the draft from before the open custom strategy dialog, restored by its Cancel.
    developmentCustomDialogs = signal<Partial<Record<string, DevelopmentStrategyDraft>>>({}),
    // HS2-NJZ495: the integration policy section's open Allow dialog, write in flight and last refusal.
    integrationAllowDrafts = signal<Partial<Record<string, IntegrationAllowDraft>>>({}),
    integrationBusy = signal<Partial<Record<string, boolean>>>({}),
    integrationMessages = signal<Partial<Record<string, string>>>({}),
    developmentMessages = signal<Record<string, string>>({}),
    developmentLoading = signal<Record<string, boolean>>({}),
    developmentSaving = signal<Record<string, boolean>>({}),
    // HS2-N0KNHK: the integration policy that decides whether a selection needs an allowance first.
    integrationReports = signal<Record<string, IntegrationStrategyReport | undefined>>({});
  const { corruptRecovery, revealCorruptTicket, queueCorruptTicketRepair, repairCorruptAttachmentNames } =
    createCorruptTicketRecoveryController({
      project: () => project(),
      corruptTickets,
      showToast: (message) => {
        showToast(message);
      },
      refreshProject: () => refreshProject({ showLoading: false }),
    });
  const aiFeedbackDialog = signal<AiFeedbackDialogState | undefined>(undefined);
  // The shared in-app confirmation; the desktop webview shows no window.confirm (HS2-6S1346).
  const confirmation = createConfirmation();
  const ticketCountsByProject = signal<Record<string, CheckoutTicketCounts>>({});
  const partialSourcesByProject = signal<Record<string, boolean>>({});
  // The server-authoritative 7-day completion trend and today's completion count, retained per project so a
  // local mutation (which drops the exact counts snapshot) does not force the sidebar graph to be re-derived
  // from the partially-loaded rows — which is wrong until the next authoritative refresh (HS2-BRDMBB).
  const ticketTrendByProject = signal<Record<string, { trend: readonly number[]; completedToday: number }>>({});
  function recordAuthoritativeTicketTrend(projectId: string, counts: CheckoutTicketCounts) {
    ticketTrendByProject.value = {
      ...ticketTrendByProject.value,
      [projectId]: { trend: counts.completion_trend ?? [], completedToday: counts.completed_today },
    };
  }
  const sidebarSearchCounts = signal<SidebarSearchCounts | undefined>(undefined);
  /** The transient All Tickets search mode (HS2-4J6764); never persisted. */
  const searchAllTickets = signal(false);
  const duplicateBacklinkState = signal<{
    key: string;
    backlinks: DuplicateBacklink[];
    inaccessibleProjects: string[];
  }>({
    key: '',
    backlinks: [],
    inaccessibleProjects: [],
  });
  const ticketUsageState = signal<{ key: string; usage?: TicketUsage }>({ key: '' });
  const resolvedDuplicateTargets = signal<Record<string, DuplicateTarget>>({});
  const projectProjectionById = signal<Record<string, CachedProjectProjection>>({});
  // Bounded LRU of projects whose loaded projection stays resident so tab switches paint instantly and
  // revalidate silently; evicted projects fall back to a cold (loading) activation (HS2-AZZ9TF).
  const warmProjects = createProjectWarmCache();
  const projectCloseDialog = signal<ProjectCloseDialogState | undefined>(undefined);
  const ticketLinkChoice = signal<TicketLinkChoice | undefined>(undefined);
  const customViewsByProject = signal<Record<string, CustomView[]>>({});
  const repositoryController = createRepositoryController({
    project: () => project(),
    selectedTicket,
    showToast,
    milestoneListing: (projectId) => milestoneRegistry.listing(projectId),
    refreshMilestoneListing: (current) => milestoneRegistry.refresh(current),
  });
  const {
    repository,
    repositoryError,
    repositoryView,
    repositoryFileMenu,
    repositorySelectedFiles,
    repositorySetupStep,
    repositorySetupError,
    changeEvidenceView,
    changeEvidenceReader,
    repositoryComparison,
    expandedCodeReviewCommits,
    repositoryDetail,
    codeReview,
    codeReviewLoading,
    codeReviewMessage,
    refreshRepositoryStatus,
    initializeRepository,
    connectRepositoryRemote,
    skipRepositoryRemote,
    loadRepositoryDetail,
    selectRepositoryMilestone,
    syncRepositoryPaginationObserver,
    refreshCodeReview,
    repositoryStatusSurface,
    changeEvidenceSurfaceProps,
    changeEvidenceSurface,
  } = repositoryController;
  // HS2-F27PB6: a worker's validated checkout, read on open and on each pushed view of its source.
  const workerGitStatus = createWorkerGitStatusController({
    projectId: () => project()?.id,
    workerViews: () => workerViews.value,
    read: (projectId, sourceId, worker, abort) => {
      const current = project();
      if (!current || current.id !== projectId) return Promise.reject(new Error('The project is no longer open.'));
      return new Api(current.apiPath).workerGitStatus(current.id, sourceId, worker, abort);
    },
    errorText,
  });
  const followUpLinkController = createFollowUpLinkController({
    project: () => project(),
    projects,
    selectedTicket,
    codeReview,
    refreshCodeReview,
    showToast,
    linkedReader: (frameId) => linkedReaderSubject(frameId),
  });
  // A render must not move a list under the person, even when it shrinks a scroller for a frame (HS2-0267SC).
  const ticketScrollClamps = new TicketScrollClampGuard(browserClampGuardHost());
  const ticketScrollMemory = new TicketScrollMemory(ticketScrollClamps);
  // HS2-ZRP82Y: a phone's paged board turns to the lane the person's own move took the focused row
  // to. The start is cleared once the board has applied it, so the next move to the same lane turns
  // the board again (Kerf applies a ColumnTrack start whenever it changes).
  const pagedBoardStart = signal<string | undefined>(undefined);
  const ticketRowFocus = createTicketRowFocusContinuity(document, undefined, (column) => {
    pagedBoardStart.value = column;
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (pagedBoardStart.value === column) pagedBoardStart.value = undefined;
      }),
    );
  });
  const conversationRowFocus = createConversationRowFocusContinuity(document);
  const shellMode = signal<ProjectTabBarMode>('project'),
    statsProjectId = signal<string | undefined>(undefined),
    // Per-project completion-confidence calibration shown in the stats view (HS2-Q1WCCY).
    confidenceReportByProject = signal<Record<string, ConfidenceCalibrationState>>({}),
    // Per-project phase-duration report and its chosen range, shown in the stats view (HS2-QYXMM7).
    phaseReportByProject = signal<Record<string, PhaseReportState>>({}),
    analyticsByProject = signal<Record<string, StatsDashboardState>>({}),
    // Per-project repository size shown in the stats view, measured when it opens (HS2-QF44T7).
    repositorySizeByProject = signal<Record<string, RepositorySizeState>>({}),
    compactionByProject = signal<Record<string, CompactionPreviewState>>({});
  const compactionRequests = new Map<string, number>();
  async function previewRepositoryCompaction(source: string) {
    const target = projects.peek().find((item) => item.id === statsProjectId.peek());
    if (!target) return;
    const previous = compactionByProject.peek()[target.id];
    if (previous?.status === 'ready' && previous.execution?.status === 'running') return;
    const generation = (compactionRequests.get(target.id) ?? 0) + 1;
    compactionRequests.set(target.id, generation);
    compactionByProject.value = {
      ...compactionByProject.peek(),
      [target.id]: { status: 'loading', source },
    };
    let next: CompactionPreviewState;
    try {
      const plan = await new Api(target.apiPath).checkoutRepositoryCompaction(target.id, source);
      next = { status: 'ready', source, plan };
    } catch (error) {
      next = { status: 'error', source, message: errorText(error) };
    }
    if (compactionRequests.get(target.id) === generation)
      compactionByProject.value = { ...compactionByProject.peek(), [target.id]: next };
  }
  async function executeRepositoryCompaction(form: HTMLFormElement) {
    const target = projects.peek().find((item) => item.id === statsProjectId.peek());
    const source = form.dataset.source;
    if (!target || !source) return;
    const current = compactionByProject.peek()[target.id];
    if (current?.status !== 'ready' || current.source !== source || current.execution?.status === 'running') return;
    const fields = new FormData(form);
    const backupValue = fields.get('backup');
    const confirmValue = fields.get('confirm');
    const backup = typeof backupValue === 'string' ? backupValue.trim() : '';
    const confirm = typeof confirmValue === 'string' ? confirmValue : '';
    if (!backup || confirm !== `rewrite ${current.plan.branch} ${current.plan.fingerprint}`) {
      compactionByProject.value = {
        ...compactionByProject.peek(),
        [target.id]: {
          ...current,
          execution: { status: 'error', message: 'Enter a new backup path and the exact confirmation shown above.' },
        },
      };
      return;
    }
    compactionByProject.value = {
      ...compactionByProject.peek(),
      [target.id]: { ...current, execution: { status: 'running' } },
    };
    try {
      const result = await new Api(target.apiPath).executeCheckoutRepositoryCompaction(
        target.id,
        source,
        current.plan,
        backup,
        confirm,
      );
      compactionByProject.value = {
        ...compactionByProject.peek(),
        [target.id]: { ...current, execution: { status: 'success', result } },
      };
    } catch (error) {
      compactionByProject.value = {
        ...compactionByProject.peek(),
        [target.id]: {
          ...current,
          execution: { status: 'error', message: errorText(error) },
        },
      };
    }
  }
  /** Load a project's calibration report, keeping the last report visible while refreshing. */
  async function loadConfidenceReport(target: Project) {
    const previous = confidenceReportByProject.peek()[target.id];
    if (previous?.status !== 'ready')
      confidenceReportByProject.value = { ...confidenceReportByProject.peek(), [target.id]: { status: 'loading' } };
    let next: ConfidenceCalibrationState;
    try {
      next = { status: 'ready', report: await new Api(target.apiPath).checkoutConfidenceReport(target.id) };
    } catch (error) {
      next = { status: 'error', message: errorText(error) };
    }
    confidenceReportByProject.value = { ...confidenceReportByProject.peek(), [target.id]: next };
  }
  const phaseReportGeneration = new Map<string, number>();
  /**
   * Load a project's phase report for `range` (HS2-QYXMM7). The last report stays visible while the
   * same range reloads; a new range shows loading. Only the newest request per project lands.
   */
  async function loadPhaseReport(target: Project, range?: PhaseReportRange) {
    const previous = phaseReportByProject.peek()[target.id],
      wanted = range ?? previous?.range ?? {},
      sameRange = previous?.range.from === wanted.from && previous?.range.to === wanted.to,
      generation = (phaseReportGeneration.get(target.id) ?? 0) + 1;
    phaseReportGeneration.set(target.id, generation);
    if (previous?.status !== 'ready' || !sameRange)
      phaseReportByProject.value = {
        ...phaseReportByProject.peek(),
        [target.id]: { range: wanted, status: 'loading' },
      };
    let next: PhaseReportState;
    try {
      const report = await new Api(target.apiPath).checkoutPhaseReport(target.id, phaseReportQuery(wanted));
      next = { range: wanted, status: 'ready', report };
    } catch (error) {
      next = { range: wanted, status: 'error', message: errorText(error) };
    }
    if (phaseReportGeneration.get(target.id) !== generation) return;
    phaseReportByProject.value = { ...phaseReportByProject.peek(), [target.id]: next };
  }
  async function loadAnalytics(target: Project) {
    const previous = analyticsByProject.peek()[target.id];
    if (previous?.status !== 'ready')
      analyticsByProject.value = { ...analyticsByProject.peek(), [target.id]: { status: 'loading' } };
    try {
      const report = await new Api(target.apiPath).checkoutAnalytics(target.id);
      analyticsByProject.value = { ...analyticsByProject.peek(), [target.id]: { status: 'ready', report } };
    } catch (error) {
      analyticsByProject.value = {
        ...analyticsByProject.peek(),
        [target.id]: { status: 'error', message: errorText(error) },
      };
    }
  }
  /** Measure a project's repositories, keeping the last report visible while it refreshes. */
  async function loadRepositorySize(target: Project) {
    const previous = repositorySizeByProject.peek()[target.id];
    if (previous?.status !== 'ready')
      repositorySizeByProject.value = { ...repositorySizeByProject.peek(), [target.id]: { status: 'loading' } };
    let next: RepositorySizeState;
    try {
      next = { status: 'ready', report: await new Api(target.apiPath).checkoutRepositorySize(target.id) };
    } catch (error) {
      next = { status: 'error', message: errorText(error) };
    }
    repositorySizeByProject.value = { ...repositorySizeByProject.peek(), [target.id]: next };
  }
  effect(() => {
    if (shellMode.value !== 'stats' || !statsProjectId.value) return;
    const target = projects.peek().find((item) => item.id === statsProjectId.value);
    if (!target) return;
    // Start the loads outside this effect's tracking scope: a request's synchronous start reads
    // and writes the server-busy counter, and tracking it re-ran this effect on every response,
    // turning one load into a tight request loop (HS2-QF44T7).
    queueMicrotask(() => {
      void loadConfidenceReport(target);
      void loadPhaseReport(target);
      // Size changes with commits rather than ticket events, so it refreshes on open only.
      void loadRepositorySize(target);
    });
  });
  effect(() => {
    if (shellMode.value !== 'stats') return;
    const targets = statsProjectId.value
      ? projects.peek().filter((item) => item.id === statsProjectId.value)
      : projects.value;
    queueMicrotask(() => {
      targets.forEach((target) => {
        void loadAnalytics(target);
      });
    });
  });
  const terminalRailScreen = signal<'root' | 'ticket'>('root');
  const terminalGridFullscreen = signal(false);
  const terminalGroups = signal<TerminalDashboardGroup[]>([]),
    terminalDashboardLoading = signal(false),
    terminalDashboardMessage = signal('');
  const showLoadingActivity = signal(localStorage.getItem(SHOW_LOADING_ACTIVITY_STORAGE_KEY) === 'true');
  // App Settings → General → Theme (HS2-EFTHS6): pin the stored scheme before the first render.
  const themePreference = signal(readThemePreference(localStorage));
  applyThemePreference(document.documentElement, themePreference.value);
  void syncDesktopWindowTheme(themePreference.value);
  const guidanceOverview = signal<GuidanceOverview | undefined>(undefined);
  const guidanceUpdates = signal<GuidanceSourceUpdate[]>([]);
  const guidanceUpdatesCheckedAt = signal<number | undefined>(undefined);
  const guidanceUpdatesLoading = signal(false);
  const guidanceUpdatesError = signal('');
  const guidanceUpdatesOpen = signal(false);
  const guidanceReview = signal<GuidanceSourceReview | undefined>(undefined);
  const guidanceReviewLoading = signal(false);
  const guidanceReviewError = signal('');
  const guidanceRulePreview = signal<
    | {
        source: string;
        rule: string;
        loading: boolean;
        error: string;
        result?: GuidanceRulePreview;
      }
    | undefined
  >(undefined);
  const guidanceRecommendations = signal<GuidanceRecommendationReport | undefined>(undefined);
  const guidanceRecommendationsLoading = signal(false);
  const guidanceRecommendationsError = signal('');
  const recommendationDecisionBusy = signal('');
  const guidanceRecommendationsOpen = signal(false);
  let guidanceRecommendationsGeneration = 0;
  const guidanceInterview = signal<GuidanceInterviewReview | undefined>(undefined);
  const guidanceInterviewLoading = signal(false);
  const guidanceInterviewError = signal('');
  const guidanceInterviewBusy = signal(false);
  const guidanceInterviewAnswerDraft = signal('');
  let guidanceInterviewGeneration = 0;
  let guidanceUpdateGeneration = 0;
  const rulesyncUpdateReport = signal<RulesyncUpdateReport | null>(null);
  const guidanceLoading = signal(false);
  const guidanceMessage = signal('');
  const guidanceSearchOpen = signal(false);
  // The terminal drawer's collapsible search (HS2-TWZSZF): Kerf owns the text, clear, and open state.
  const terminalSearchModel = createSearchFieldModel(),
    terminalSearchOpen = signal(false),
    // The searched terminal's match count (HS2-M5QPED), published by the terminal interactions.
    terminalSearchResults = signal<TerminalSearchResults | undefined>(undefined),
    // The drawer rail has no room for the match count control (HS2-HPDX81); wireTerminalSearchCountFit measures it.
    terminalSearchCountCompact = signal(false);
  const guidanceSearchModel = createGuidanceSearchModel(() => guidanceOverview.value);
  const guidanceOwnerFilter = signal('');
  const guidanceTagFilter = signal('');
  const guidanceRepository = signal('');
  const guidanceSourceId = signal('ai-playbook');
  const guidanceRef = signal('main');
  const guidanceBatchRows = signal<Array<{ id: string; repository: string; refs: string }>>([]);
  const guidanceBatchReview = signal<GuidanceBatchReview | undefined>(undefined);
  const guidanceBatchLoading = signal(false);
  const guidanceBatchError = signal('');
  let guidanceBatchGeneration = 0;
  const guidanceOlderCommitDrafts = signal<Record<string, string>>({});
  let guidanceProjectId = '';
  let guidanceLoadGeneration = 0;
  const trashCleanupDaysByProject = signal<Record<string, number>>({}),
    trashSettingsFeedbackByProject = signal<Record<string, TrashRetentionFeedback>>({}),
    trashRetentionDraftsByProject = signal<Record<string, TrashRetentionDraft>>({});
  const terminalHistorySetting = createProjectSwitchSetting({
    defaultChecked: false,
    read: async (current, quiet) =>
      (await new Api(current.apiPath, '', { trackBusy: !quiet }).terminalSettings()).inherit_global_shell_history,
    // HS2-BDW1BN: an edit goes to the scope that supplies the value (this machine or all its projects).
    write: async (current, checked) => {
      const scoped = await settingScopes.write(current.id, TERMINAL_SHELL_HISTORY_KEY, checked);
      if (scoped) return scoped.effective === true;
      const saved = (await new Api(current.apiPath).saveTerminalSettings({ inherit_global_shell_history: checked }))
        .inherit_global_shell_history;
      void settingScopes.afterFeatureWrite(current.id, TERMINAL_SHELL_HISTORY_KEY);
      return saved;
    },
    notifyFailure: (reason) => {
      showToast(`Could not save terminal history. ${reason}`);
    },
  });
  // HS2-KGAA88: the effective-first scope chips' provenance, moves and resets for the open project.
  const settingScopes = createSettingScopeSettings({
    client: (projectId, quiet) => {
      const current = project();
      return current?.id === projectId ? new Api(current.apiPath, '', { trackBusy: !quiet }) : undefined;
    },
    refreshView: (projectId, key) => {
      const current = project();
      if (current?.id !== projectId) return;
      if (key === AUTO_GROUP_NEW_TICKETS_KEY) return autoGroupSetting.refresh(current, true);
      if (key === TIME_ZONE_KEY) return projectTimeZoneSettings.refresh(projectId, true);
      if (key === TRASH_CLEANUP_DAYS_KEY) return refreshTrashSettings(current, true);
      if (key === TERMINAL_SHELL_HISTORY_KEY) return terminalHistorySetting.refresh(current, true);
      if (key === PERMISSION_AUTOMATION_KEY) return reloadPermissionAutomation(current);
    },
    sharedWrite: () => {
      showToast(SHARED_SETTING_WRITE_TOAST);
    },
    notifyFailure: (reason) => {
      showToast(`Could not change where this setting is stored. ${reason}`);
    },
  });
  const autoGroupSetting = createProjectSwitchSetting({
    defaultChecked: true,
    read: async (current, quiet) =>
      (await new Api(current.apiPath, '', { trackBusy: !quiet }).ticketCreationSettings(current.id))
        .auto_group_new_tickets,
    // HS2-KGAA88: an edit goes to the scope that supplies the value, so an override stays an override.
    write: async (current, checked) => {
      const scoped = await settingScopes.write(current.id, AUTO_GROUP_NEW_TICKETS_KEY, checked);
      if (scoped) {
        if (scoped.source === 'shared') showToast(SHARED_SETTING_WRITE_TOAST);
        return scoped.effective !== false;
      }
      const saved = (
        await new Api(current.apiPath, '').saveTicketCreationSettings(current.id, { auto_group_new_tickets: checked })
      ).auto_group_new_tickets;
      void settingScopes.afterFeatureWrite(current.id, AUTO_GROUP_NEW_TICKETS_KEY);
      return saved;
    },
    notifyFailure: (reason) => {
      showToast(`Could not save automatic grouping. ${reason}`);
    },
  });
  // Project Settings › General › Time Zone (HS2-SZF152): the open project's shared `time_zone`.
  const projectTimeZoneSettings = createProjectTimeZoneSettings({
    client: (projectId, quiet) => {
      const current = project();
      return current?.id === projectId ? new Api(current.apiPath, '', { trackBusy: !quiet }) : undefined;
    },
    saved: (projectId) => {
      void settingScopes.afterFeatureWrite(projectId, TIME_ZONE_KEY);
    },
  });
  const terminalDashboardSize = signal({ width: 1200, height: 601 }),
    terminalFitAcross = signal(
      Number(localStorage.getItem(TERMINAL_FIT_STORAGE_KEYS.across)) || TERMINAL_GRID_DEFAULT_ACROSS,
    ),
    terminalFitHigh = signal(
      Number(localStorage.getItem(TERMINAL_FIT_STORAGE_KEYS.high)) || TERMINAL_GRID_DEFAULT_HIGH,
    ),
    terminalFitPhone = signal(
      Number(localStorage.getItem(TERMINAL_FIT_STORAGE_KEYS.phone)) || TERMINAL_GRID_DEFAULT_PHONE,
    );
  const rememberedRoots = [
      ...new Set(stringArray(tryParseJson(localStorage.getItem(REMEMBERED_OPEN_PROJECTS_KEY) || '[]'))),
    ],
    initialProjectRestorePending = signal(rememberedRoots.length > 0),
    // Remembered roots still opening in the background after the active project was revealed (HS2-2BEJXD).
    projectRestorePendingRoots = signal<readonly string[]>(rememberedRoots);
  // The combined local-and-remote tab order a drag saved; ranks both kinds of tab on reload (HS2-NRBWGF).
  // A drag in this session replaces it, so still-opening roots keep their new places (HS2-76EZFJ).
  let projectTabRank = projectTabRanks(loadProjectTabOrder(localStorage));
  const pendingRestoreEntries = <T,>(item: (root: string) => T) =>
    pendingRestoreRoots(
      projectRestorePendingRoots.value,
      projects.value.map((project) => project.root),
    ).map((root) => ({
      rank: projectTabRank(root, rememberedRoots.indexOf(root)),
      item: item(root),
    }));
  const initialTerminalDrawerVisible = localStorage.getItem(TERMINAL_DRAWER_OPEN_STORAGE_KEY) === 'true';
  const terminalDrawerVisible = signal(initialTerminalDrawerVisible),
    terminalDrawerMounted = signal(initialTerminalDrawerVisible),
    terminalDrawerTransitioning = signal(false),
    terminalDrawerSize = signal(loadAppRegionSize(localStorage, 'app-bottom-drawer')),
    terminalDrawerMax = signal(520),
    terminalDrawerMin = signal(terminalDrawerMinimum()),
    terminalDrawerMaximized = signal(false),
    terminalDrawerBounds = signal({ width: 900, height: 320 }),
    terminalDrawerFitAcross = signal(Number(localStorage.getItem(TERMINAL_FIT_STORAGE_KEYS.drawerAcross)) || 2),
    terminalDrawerFitHigh = signal(Number(localStorage.getItem(TERMINAL_FIT_STORAGE_KEYS.drawerHigh)) || 2),
    terminalDrawerSelected = signal('grid'),
    mobileTerminalFocus = signal(INACTIVE_MOBILE_TERMINAL_FOCUS),
    mobileTerminalColumns = signal(loadMobileTerminalColumns(localStorage)),
    // Phone key-bar state (HS2-CKS78M): sticky modifiers and whether the Fn row is showing.
    terminalModifiers = signal<TerminalModifiers>(NO_TERMINAL_MODIFIERS),
    terminalFunctionRow = signal(false),
    mobileViewportGeometry = signal(currentMobileViewportGeometry());
  // Drawer geometry and the phone terminal viewport live in their own owner (HS2-T1DX2V). The
  // mobile-layout signal is created further down, so it is read lazily.
  const {
    syncTerminalDrawerMaximum,
    settleTerminalDrawerGeometry,
    toggleTerminalDrawerMaximized,
    enterMobileTerminalFocus,
    syncMobileTerminalViewport,
    exitMobileTerminalFocus,
    setMobileTerminalSearch,
    syncMobileViewportGeometry,
    cycleMobileTerminalColumns,
    mobileMagnifiedTerminal,
  } = createTerminalDrawerGeometryController({
    terminalDrawerMin,
    terminalDrawerMax,
    terminalDrawerSize,
    terminalDrawerMaximized,
    setDrawerSize: (size) => {
      setAppRegionSize('app-bottom-drawer', size);
    },
    mobileTerminalFocus,
    mobileTerminalColumns,
    mobileViewportGeometry,
    terminalModifiers,
    terminalFunctionRow,
    viewportMobile: () => viewportMobile.value,
    updateTerminalDrawerBounds,
    showToast,
  });
  const terminalDrawerChatsByProject = signal<Record<string, DrawerAIChat[]>>({}),
    terminalDrawerPendingByProject = signal<Record<string, PendingDrawerTab[]>>({}),
    // Terminal tabs whose close is still in flight, shown busy until the server confirms (HS2-FGE5TH).
    terminalDrawerClosingByProject = signal<Record<string, readonly string[]>>({}),
    terminalDrawerOrderByProject = signal<Record<string, string[]>>({});
  const magnifiedTerminalKey = signal<string | undefined>(undefined),
    terminalVisibility = signal(parseTerminalVisibilityState(localStorage.getItem(TERMINAL_VISIBILITY_STORAGE_KEY))),
    terminalVisibilityDialogScope = signal<string | undefined>(undefined),
    terminalVisibilityContextMenu = signal<TerminalVisibilityMenuState | undefined>(undefined),
    terminalVisibilityNamePrompt = signal<TerminalVisibilityNamePrompt | undefined>(undefined);
  const terminalNames = signal(parseTerminalNames(localStorage.getItem(TERMINAL_NAMES_STORAGE_KEY))),
    terminalContextMenu = signal<{ key: string; x: number; y: number } | undefined>(undefined),
    terminalRename = signal<TerminalRenameTarget | undefined>(undefined),
    terminalBulkInput = signal<TerminalBulkInputState | undefined>(undefined),
    // Phone terminal Copy and Paste-fallback sheets (HS2-FRB545).
    terminalCopy = signal<TerminalCopyState | undefined>(undefined),
    terminalPaste = signal<TerminalPasteState | undefined>(undefined),
    // Long-press terminal edit menu (HS2-KKP8YJ).
    terminalEditMenu = signal<TerminalEditMenuState | undefined>(undefined);
  const { saveTerminalName, resetTerminalName, reconcileTerminalNames, applyTerminalRenamed } =
    createTerminalNamesController({
      projects,
      terminalNames,
      terminalGroups,
      showToast: (message) => {
        showToast(message);
      },
      terminalGroupLoaded: (projectId) => terminalGroupLoaded(projectId),
      refreshTerminalDashboard: () => refreshTerminalDashboard(),
      supersedeTerminalSnapshots: (projectId) => {
        supersedeTerminalSnapshots(projectId);
      },
    });
  let terminalPreviewClickTimer: number | undefined;
  const { syncTerminalViewportMounts, parkProjectViewports, enforceWarmTerminalLimit } =
    createTerminalViewportsController({
      projects,
      mobileTerminalColumns: () => mobileTerminalColumns.peek(),
      terminalModifiers: {
        current: () => terminalModifiers.peek(),
        consume: () => {
          terminalModifiers.value = consumeTerminalModifiers(terminalModifiers.peek());
        },
      },
      get pendingTerminalFocus() {
        return terminalDrawer.pendingTerminalFocus;
      },
      set pendingTerminalFocus(value) {
        terminalDrawer.pendingTerminalFocus = value;
      },
      openTicketReference(element, slug, projectId, preferredProject) {
        ticketLinkReturnFocus = element;
        void selectLinkedTicket(slug, projectId, preferredProject);
      },
    });
  const selectedCorruptKey = signal<string | undefined>(undefined);
  const selectedTicketKeys = signal<string[]>([]);
  const ticketContextMenu = signal<
    | {
        x: number;
        y: number;
        trigger?: MenuTrigger;
        ticketKey: string;
        hideUpNext?: boolean;
        group?: string;
        groupScope?: string;
        /**
         * HS2-9WXBGF: a menu for this one ticket, opened outside the workspace collection (a milestone
         * inspector card). It acts on that ticket only and never on the workspace selection.
         */
        qualifiedId?: string;
      }
    | undefined
  >(undefined);
  const ticketCloseDialog = signal<TicketCloseDialogState | undefined>(undefined);
  const appTabContextMenu = signal<AppTabMenuState | undefined>(undefined);
  const bulkTicketDialog = signal<BulkTicketDialogState | undefined>(undefined);
  let bulkTicketKeys: string[] = [];

  const CLOSED_NOT_WORKING_TARGET: NotWorkingTarget = {
    projectId: '',
    apiPath: '',
    ticketId: '',
    slug: '',
    connectionId: '',
    mode: 'not-working',
  };
  const notWorkingTarget = signal<NotWorkingTarget>(CLOSED_NOT_WORKING_TARGET),
    notWorkingNote = signal(''),
    notWorkingFiles = signal<PendingEvidence[]>([]),
    // Staged references whose recovery copy could not be read yet; saved again, never dropped (HS2-791W19).
    notWorkingUnrestoredFiles = signal<StoredPendingAttachment[]>([]),
    notWorkingScreening = signal(false),
    notWorkingSubmitting = signal(false),
    notWorkingError = signal('');
  let ticketSelectionAnchor: string | undefined;
  const histories = new Map<string, TicketHistory>();
  const mutationGenerations = new Map<string, number>();
  // Open local ticket writes; every project refresh waits on it before reading tickets (HS2-RE1PS6).
  const localTicketMutationBarrier = createRefreshBarrier();
  // Per-ticket single-edit mutation sequencing (HS2-K9SG2R). Rapid same-ticket field edits used to read
  // the same pre-first concurrency token and self-conflict ("the ticket was modified"). `committedTickets`
  // holds the latest server-committed full ticket per source-qualified id (HS2-1QXSGE) so each queued edit bases off the previous
  // edit's committed token (last-write-wins for the user's own sequential edits), while a genuine external
  // write still fails the token check and surfaces a real conflict. `ticketMutationChains` serializes the
  // network section per ticket; the optimistic UI update stays immediate for responsiveness.
  const committedTickets = new Map<string, FullTicket>();
  // Reuse the same per-key serializer the bulk path uses, keyed by qualified ticket id for single-ticket edits.
  const singleTicketMutationSequencer = new BulkTicketMutationSequencer();
  const bulkTicketMutationSequencer = new BulkTicketMutationSequencer();
  let clipboard: { tickets: ClipboardTicket[]; cut: boolean; source: Project } | undefined;
  const storedWorkspacePreferences = loadWorkspacePreferences(localStorage);
  const loading = signal(false),
    bulkUpdateProgress = signal<BulkUpdateProgress | undefined>(undefined),
    error = signal(''),
    refreshError = signal(''),
    viewMode = signal<WorkspaceViewMode>(storedWorkspacePreferences.viewMode),
    // The list/columns view the user last had open, so Notifications or Settings can hand back to it (HS2-42T028).
    ticketViewMode = signal<TicketWorkspaceViewMode>(storedWorkspacePreferences.ticketViewMode),
    // HS2-BRRSYM: the view orchestration projects last showed, kept apart from the ticket view.
    orchestrationViewMode = signal<OrchestrationProjectViewMode>(storedWorkspacePreferences.orchestrationViewMode),
    selectedView = signal<TicketView>('all'),
    ticketCollectionState = signal<{ projectId: string; view: TicketView; status: 'loading' | 'error' } | undefined>(
      undefined,
    ),
    searchOpen = signal(false),
    searchQuery = signal(''),
    searchTokens = signal<InlineSearchToken[]>([]),
    searchHelpOpen = signal(false),
    searchMatchKeys = signal<Set<string> | undefined>(undefined),
    workspaceSorts = signal(storedWorkspacePreferences.sorts);
  // The running Add to Group › Automatic request's corner-status label (HS2-4C32A0).
  const automaticGroupBusy = signal<string | undefined>(undefined);
  const bulkUpdateActivities = createBulkUpdateProgress((progress) => {
    bulkUpdateProgress.value = progress;
  });
  const ticketNextCursor = signal<string | undefined>(undefined),
    // A cursor is only valid with the exact query that issued it (the server binds it to sort and filters), so a
    // warm project keeps both together and a switch restores them as one unit (HS2-38MPMC).
    ticketCursorsByProject = signal<Record<string, TicketCursorPosition | undefined>>({}),
    ticketPageLoading = signal(false);
  // Per-column board pagination (HS2-8NBGBX): each status column paginates independently. `boardColumnPages`
  // holds the next-page cursor + loaded count per column id; `boardColumnLoading` is the per-column
  // spinner. Both are scoped to the active project+view and cleared when that changes.
  const boardColumnPages = signal<Record<string, BoardColumnPage>>({}),
    boardColumnLoading = signal<Record<string, boolean>>({});
  function boardPagesWithVisibleLimit(
    pages: Record<string, BoardColumnPage>,
    previous: Record<string, BoardColumnPage> = boardColumnPages.value,
  ) {
    return Object.fromEntries(
      Object.entries(pages).map(([id, page]) => {
        const prior = Object.hasOwn(previous, id) ? previous[id] : undefined;
        return [id, { ...page, visible: prior?.visible ?? BOARD_COLUMN_PAGE_SIZE }];
      }),
    );
  }
  function resetBoardColumnPages() {
    boardColumnPages.value = {};
    boardColumnLoading.value = {};
  }
  // Warm projects keep their board column cursors with their rows, so a warm switch restores columns
  // exactly instead of re-paging from the top (HS2-HNZZHC).
  const boardPagesByProject = signal<Record<string, Record<string, BoardColumnPage>>>({});
  const ticketPageQuery = signal<CheckoutTicketQuery>({ collection: 'queue' });
  const INITIAL_TICKET_RENDER_COUNT = 40,
    TICKET_RENDER_CHUNK = 160;
  const renderedTicketLimit = signal(INITIAL_TICKET_RENDER_COUNT);
  let ticketRenderGeneration = 0,
    ticketRenderScheduled = false,
    skipNextTicketMotion = false;
  function resetProgressiveTicketRendering() {
    ticketRenderGeneration += 1;
    ticketRenderScheduled = false;
    renderedTicketLimit.value = INITIAL_TICKET_RENDER_COUNT;
  }
  function continueProgressiveTicketRendering(total: number) {
    if (renderedTicketLimit.value >= total || ticketRenderScheduled) return;
    ticketRenderScheduled = true;
    const generation = ticketRenderGeneration;
    requestAnimationFrame(() => {
      const renderMore = () => {
        ticketRenderScheduled = false;
        if (generation !== ticketRenderGeneration) return;
        skipNextTicketMotion = true;
        renderedTicketLimit.value = Math.min(total, renderedTicketLimit.value + TICKET_RENDER_CHUNK);
      };
      if (typeof window.requestIdleCallback === 'function') window.requestIdleCallback(renderMore, { timeout: 100 });
      else globalThis.setTimeout(renderMore, 0);
    });
  }
  const sort = {
    get value(): WorkspaceSort {
      return activeWorkspaceSort().sort;
    },
    set value(value: WorkspaceSort) {
      const mode = sortableWorkspaceView(viewMode.value);
      workspaceSorts.value = { ...workspaceSorts.value, [mode]: { ...workspaceSorts.value[mode], sort: value } };
    },
  };
  const sortDirection = {
    get value(): WorkspaceSortDirection {
      return activeWorkspaceSort().sortDirection;
    },
    set value(value: WorkspaceSortDirection) {
      const mode = sortableWorkspaceView(viewMode.value);
      workspaceSorts.value = {
        ...workspaceSorts.value,
        [mode]: { ...workspaceSorts.value[mode], sortDirection: value },
      };
    },
  };
  // The application toast is Kerf's overlay toast (HS2-E4F1WM): one at a time, with a Close button.
  let shownToast: AppToastItem | undefined;
  const toastPresentation = createToastPresentation<AppToastItem>({
    create: (message) => {
      shownToast = showAppToast(message, (item) => {
        const generation = toastPresentation.dismissed(item);
        if (generation !== undefined) toastLifetime.hide(generation);
      });
      return Promise.resolve(shownToast);
    },
    clear: () => {
      shownToast?.remove();
      shownToast = undefined;
    },
    prepare: () => undefined,
  });
  // While a toast shows it rises above the media gallery's footer controls (HS2-DSW9TY) or, with no
  // gallery open, the collapsed terminal drawer's restore button (HS2-T90WCZ). Kerf hosts it inside the
  // topmost open modal dialog, so it stays clickable over the gallery (HS2-M2G31B, KF-9NQ3Q6).
  const toastClearance = createBrowserToastClearance(
    document.documentElement,
    () => findToastObstacle(document),
    () => shownToast?.element,
  );
  const toastLifetime = createToastLifetime((state) => {
    if (state.message) toastClearance.track();
    else toastClearance.stop();
    void toastPresentation.publish(state);
  });
  // Every toast stays up for its message's reading time (HS2-PC7VRA); `lifetime` overrides it.
  function showToast(message: string, lifetime?: number) {
    toastLifetime.show(message, lifetime);
  }
  const activeTicketCount = signal(0),
    projectTabClaimClock = signal(Date.now()),
    // Local render clock for ETA countdowns (HS2-XQMDQB); its timer never makes network requests.
    claimEtaClock = signal(Date.now());
  const {
    liveClaimNotice,
    scheduleClaimLeaseExpiry,
    dispose: disposeClaimClock,
  } = createClaimClockController({
    projects,
    selectedProjectId,
    ticketCountsByProject,
    activeTicketCount,
    projectTabClaimClock,
    claimEtaClock,
    projectTabTicketRows,
    projectTicketCounts,
    refreshProjectTab: (current) => projectTabRefresh.request(current),
  });
  // The selected settings view is shared across projects: switching project keeps the same
  // settings view rather than resetting per-project (HS2-4J50K3).
  // A saved standalone Milestones view restores as Settings › Milestones (HS2-5528EM, HS2-CJF9MW).
  const selectedSettingsCategory = signal<SettingsCategory>(storedWorkspacePreferences.settingsCategory ?? 'sources');
  const appleShortcutPlatform = isAppleShortcutPlatform();
  const keyboardShortcutOverrides = signal<Record<string, ShortcutChord>>(loadShortcutOverrides(localStorage));
  const capturingShortcutId = signal<string | undefined>(undefined);
  const notificationView = signal<NotificationView>('pending');
  // HS2-DBQSWB: the pending request Show Request opened; its card takes focus in Pending.
  const targetedPermission = signal<string | undefined>(undefined);
  const lastUsedTicketCategory = loadLastTicketCategory(localStorage);
  const composerExpanded = signal(false),
    composerTitle = signal(''),
    composerDetails = signal(''),
    composerCategory = signal(lastUsedTicketCategory),
    composerUpNext = signal(false),
    // The composer.s priority and Backlog destination (HS2-V72HCC, HS2-SMH0K5).
    composerPriority = signal('default'),
    composerMilestone = signal(''),
    composerBacklog = signal(false),
    // The destination the Create ticket toggle shows while neither placement is on (HS2-SMH0K5); in
    // memory for the page session, like the source pick.
    composerLastDestination = signal<NewTicketDestination>('up-next'),
    composerDestinationOptionsOpen = signal(false),
    // The new ticket's target source while the composer is open, and the last source a ticket was
    // created in per project — in memory only, never persisted (HS2-NZMJBJ).
    composerSource = signal<string | undefined>(undefined),
    lastTicketSourceByProject = signal<Record<string, string>>({}),
    inspectorTab = signal<InspectorTab>('info'),
    readerTab = signal<InspectorTab>('info'),
    sidebarVisible = signal(storedWorkspacePreferences.sidebarVisible),
    inspectorVisible = signal(storedWorkspacePreferences.inspectorVisible);
  const composerAttachments = signal<PendingEvidence[]>([]),
    composerUnrestoredAttachments = signal<StoredPendingAttachment[]>([]),
    composerAttachmentMessage = signal(''),
    composerAttachmentError = signal(false),
    composerScreening = signal(false),
    composerSubmitting = signal(false),
    // An accepted close request keeps the draft on screen through the exit motion (HS2-CR912H).
    composerClosing = signal(false);
  // Reopening during that motion reverses it, so the superseded close never fires: forget it.
  effect(() => {
    if (composerExpanded.value) composerClosing.value = false;
    else composerDestinationOptionsOpen.value = false;
  });
  let projectSessionTimer: number | undefined,
    restoringProjectSession = false,
    projectSessionDirtyDuringRestore = false,
    projectSessionInteractionVersion = 0,
    // The selection the activation or its latest session restore applied; a different array later means the
    // user selected since (HS2-VDJJEY). It outlives each restore, since one activation can restore twice
    // (HS2-CN0CS7).
    activationTicketSelection: string[] | undefined,
    // The section tabs and ticket view the activation or its latest restore applied; a different value
    // later means the user chose one (HS2-KBM5QK, HS2-123CV9, HS2-CN0CS7).
    activationSectionTabs: SessionSectionTabs | undefined;
  const sidebarSize = signal(loadAppRegionSize(localStorage, 'app-left-rail')),
    inspectorSize = signal(loadAppRegionSize(localStorage, 'app-right-rail'));
  const detailsMode = signal<MarkdownEditorMode>('preview'),
    detailsDraft = signal('');
  let detailsEditGeneration = 0;
  const readerOpen = signal(false),
    linkedReaderStack = signal<TicketReaderFrame[]>([]),
    // The reader whose ticket is still loading (HS2-5P2WK0), and the opens that drive it.
    pendingTicketReader = signal<PendingTicketReader | undefined>(undefined),
    pendingTicketReaderControl = createPendingTicketReader({
      publish: (pending) => {
        // The loading layer re-renders the readers beneath it, replacing an opening link inside one, so
        // the link is remembered while it is still in place; a cancelled open forgets it (HS2-5P2WK0).
        ticketLinkPendingOpener =
          pending && ticketLinkReturnFocus
            ? { element: ticketLinkReturnFocus, opener: rememberTicketReaderOpener(ticketLinkReturnFocus) }
            : undefined;
        pendingTicketReader.value = pending;
      },
    }),
    // Minimized ticket readers, per project tab, restored across reloads (HS2-Q8WF64).
    minimizedReaders = signal<MinimizedReader[]>(loadMinimizedReaders(localStorage)),
    // A minimized new-ticket composer per project tab; its draft stays in the project session (HS2-3JR0ZH).
    minimizedComposers = signal<MinimizedComposer[]>(loadMinimizedComposers(localStorage)),
    readerLargeText = signal(localStorage.getItem(READER_LARGE_TEXT_STORAGE_KEY) === 'true');
  const readerReturnFocus = new Map<string, TicketReaderFocusOpener>();
  const readerClosing = new Set<string>(),
    readerApprovedClose = new Set<string>();
  let ticketLinkReturnFocus: HTMLElement | undefined;
  let ticketLinkPendingOpener: { element: HTMLElement; opener: TicketReaderFocusOpener } | undefined;
  function attachmentContext(ticket: FullTicket, current = project()) {
    return ticketAttachmentContext(ticket, current);
  }
  const galleryController = createGalleryController({
    project: () => project(),
    selectedTicket,
    api: () => api(),
    attachmentContext,
    showToast,
    error,
    attachmentsEditable: (ticket) =>
      attachmentsEditableFor(ticket.connection_id) ||
      providerCapabilities.value[ticket.connection_id]?.attachment_crop === true,
    attachmentsCroppable: (ticket) => providerCapabilities.value[ticket.connection_id]?.attachment_crop === true,
    apiFor: (owner) => new Api(owner.apiPath),
  });
  const {
    attachmentGalleryUrl,
    attachmentGalleryGeometry,
    attachmentGalleryScale,
    attachmentGalleryMarkup,
    attachmentGallerySaveState,
    attachmentGalleryDrawMode,
    attachmentGalleryTool,
    attachmentGalleryAnnotations,
    attachmentGalleryCropMode,
    attachmentGalleryCrop,
    attachmentGalleryOriginalSize,
    beginGalleryCrop,
    restoreGalleryCrop,
    finishGalleryCrop,
    attachmentGallerySelectedAnnotation,
    attachmentGalleryPlayhead,
    attachmentGalleryDuration,
    attachmentGalleryPlaying,
    attachmentGalleryVolume,
    attachmentGalleryMuted,
    attachmentGalleryVolumeOpen,
    attachmentMenu,
    galleryImages,
    gallerySurface,
    stopGallerySvgClock,
    updateGalleryPlaybackPresentation,
    gallerySvgClock,
    activeAttachmentGalleryVideo,
    resetAttachmentGallery,
    syncAttachmentGalleryMeasurement,
    attachmentMenuSurfaceProps,
    beginGalleryAnnotationSession,
    finishGalleryAnnotationSession,
    discardGalleryAnnotationSession,
    shiftGallery,
    activeGallerySource,
  } = galleryController;
  const readerDetailsMode = signal<MarkdownEditorMode>('preview'),
    readerDetailsDraft = signal('');
  let readerDetailsEditGeneration = 0;
  const attachmentMessage = signal('');
  // The open attachment batch label editor lives in application state so a live rerender keeps it
  // open (HS2-SG0AZY).
  const attachmentLabelEditing = signal<AttachmentLabelEditing | undefined>(undefined);
  // A batch label recovery copy that overlaps a newer label waits here for the user's choice (HS2-9DQXGY).
  const attachmentLabelConflict = signal<AttachmentLabelConflict | undefined>(undefined);
  const attachmentFilenameEditing = signal<AttachmentFilenameEditing | undefined>(undefined);

  const editingNoteId = signal<string | undefined>(undefined),
    noteDraft = signal('');
  const noteWindows = new TicketNoteWindows();
  const readerEditingNoteId = signal<string | undefined>(undefined),
    readerNoteDraft = signal('');
  const feedbackResponseDrafts = createFeedbackResponseDrafts();
  const readerInlineFeedbackReplies = signal<Record<string, InlineFeedbackReply[]>>({});
  const readerFeedbackChoiceSelections = signal<Record<string, string[]>>({});
  const readerFeedbackChoiceAnchors = new Map<string, string>();
  const composingNote = signal(false),
    newNoteDraft = signal('');
  const blockedReasonEditing = signal(false),
    blockedReasonDraft = signal('');
  const readerBlockedReasonEditing = signal(false),
    readerBlockedReasonDraft = signal('');
  const titleEditingSurface = signal<TicketTitleEditSurface | undefined>(undefined),
    titleDraft = signal('');
  const fieldConflict = signal<TicketFieldConflict | undefined>(undefined),
    fieldConflictResolution = signal('');
  let detailsDraftBase = '',
    readerDetailsDraftBase = '',
    titleDraftBase = '',
    blockedReasonDraftBase = '',
    readerBlockedReasonDraftBase = '',
    noteDraftBase = '',
    readerNoteDraftBase = '';
  const providerCapabilities = signal<Record<string, Capabilities>>({});
  const defaultProviders = signal<Record<string, ProjectTicketSources | undefined>>({});
  const hideVerifiedByProject = signal<Record<string, boolean>>({});
  const {
    commandDefinitions,
    commandRuns,
    commandGroupExpanded,
    commandGroupsCollapsed,
    commandDialogId,
    commandStopConfirmation,
    commandSettingsEditingId,
    commandSettingsDraftsByProject,
    commandSettingsMessagesByProject,
    commandSettingsExtraGroupsByProject,
    commandIconSearch,
    commandSettingsMessage,
    setCommandSettingsDraft,
    setCommandSettingsMessage,
    commandSettingsDefinitions,
    commandSelection,
    selectCommandSetting,
    updateCommandSetting,
    updateCommandAiSelection,
    addCommandSetting,
    deleteCommandSetting,
    deleteCommandSettings,
    commandSettingsExtraGroups,
    loadCommandGroups,
    loadCommandRevisions,
    commandSettingsWriteVersion,
    commandSettingsReady,
    commandSettingsLoadState,
    commandSettingsLoadError,
    commandSettingsLoadFailed,
    retryCommandSettingsLoad,
    hasCommandSettingsConflict,
    reorderCommandSettings,
    addCommandGroup,
    commandGroupDialog,
    deleteCommandGroup,
    flushCommandAutosaves,
    commandRunFor,
    commandIcon,
    commandDialogSurface,
  } = createCommandsController({ projects, selectedProjectId, storedWorkspacePreferences, tickets, showToast });
  const commandSchedules = createCommandSchedulesController(() => project());
  const driveConversations = createDriveConversationsController({
    projects,
    conversationStorage: await openingConversationStorage,
    confirm: confirmation.request,
    project: () => project(),
    error,
    terminalDrawerChatsByProject,
    terminalDrawerSelected,
    terminalGroups,
    createDrawerAIChat: (selection, options) => terminalDrawer.createDrawerAIChat(selection, options),
    selectDrawerItem: (id) => {
      terminalDrawer.selectDrawerItem(id);
    },
    setTerminalDrawerVisible: (visible) => {
      terminalDrawer.setTerminalDrawerVisible(visible);
    },
    showToast,
    aiConfiguration: () => aiConfigurationController,
    driveUsesDefaults: (projectId) => usesDefaultDrive(driveOverridesByProject.value[projectId]),
  });
  const {
    driveConnectionsByProject,
    drivePendingByProject,
    conversationStates,
    conversationDrafts,
    conversationSelections,
    conversationConnectionId,
    conversationOpen,
    conversationRenderRevision,
    conversationPersistence,
    replaceConversationStates,
    updateConversation,
    deliverConversationActivity,
    syncConversationStreams,
    turnClockText,
    beginConversation,
    refreshDriveConnections,
    toggleSidebarDrive,
    openSidebarConversation,
    closeSidebarConversation,
    setConversationDraft,
    conversationDraftIsBlank,
    recallConversationHistory,
    sendConversationTurn,
    stopConversation,
  } = driveConversations;

  const aiConfigurationController = createAiConfigurationController({
    confirm: confirmation.request,
    selectedProjectId,
    project: () => project(),
    conversationConnectionId,
    conversationSelections,
    terminalDrawerChatsByProject,
    driveConnectionsByProject,
    conversationStates,
    conversationOpen,
    createDrawerAIChat: (selection) => terminalDrawer.createDrawerAIChat(selection),
    showToast,
    beginConversation,
    updateConversation,
    error,
    commandSettingsDefinitions,
    commandSettingsEditingId,
  });
  const {
    aiTools,
    aiDefaults,
    aiSettingsLoading,
    aiSettingsMessage,
    aiSettingsSaveError,
    driveOptionsOpen,
    driveOptionsAnchor,
    driveOverridesByProject,
    manualModelDialog,
    aiToolLabel,
    normalizedAiSelection,
    effectiveCommandAiSelection,
    effectiveDriveSelection,
    selectDriveModel,
    selectDefaultModel,
    selectDefaultEffort,
    selectDefaultPermissionMode,
    selectDefaultProvider,
    removeBackupProvider,
    removeBackupProviders,
    backupProviderAddDisabledReason,
    placeBackupProvider,
    addBackupDialog,
    openAddBackupDialog,
    chooseAddBackup,
    closeAddBackupDialog,
    confirmAddBackup,
    selectConversationModel,
    selectConversationEffort,
    selectConversationPermissionMode,
    selectConversationProvider,
    continueConversation,
    openManualModel,
    restoreCommandEditorAfterManualModel,
    aiLaunchConfiguration,
    aiLaunchDialog,
    refreshAiConfiguration,
    saveAiDefaults,
    conversationAiSelection,
  } = aiConfigurationController;
  // HS2-PWVG2Q: the sources Project Settings › Ticket sources lists, in display order.
  const ticketSourceIds = (projectId: string): readonly string[] =>
    (defaultProviders.value[projectId]?.sources ?? []).map((source) => source.connectionId);
  // HS2-ZXPBRX: the backups the AI tools page lists, in the order tried (as `AiToolSettings` derives them).
  const backupProviderIds = (): readonly string[] => {
    const defaults = aiDefaults.value,
      installed = aiTools.value,
      active = installed.find((tool) => tool.id === defaults.tool) ?? installed.at(0);
    return (defaults.fallback_tools ?? []).filter(
      (id) => id !== active?.id && installed.some((tool) => tool.id === id),
    );
  };
  const {
    conversationExportDialog,
    conversationSelectedMessages,
    pickConversationMessage,
    contextMessageIds,
    clearConversationSelection,
    copyConversationMessages,
    copyConversationSelection,
    downloadConversationMessages,
    downloadConversationSelection,
    updateConversationExportDraft,
    openConversationExport,
    finishConversationExport,
    openSavedConversation,
  } = createConversationArchiveController({
    project: () => project(),
    conversationConnectionId,
    conversationStates,
    driveConnectionsByProject,
    terminalDrawerChatsByProject,
    conversationAiSelection,
    aiToolLabel,
    showToast,
    error,
    terminalVisibility,
    persistTerminalVisibility: (next) => {
      persistTerminalVisibility(next);
    },
    replaceConversationStates,
    selectDrawerItem: (id) => {
      terminalDrawer.selectDrawerItem(id);
    },
    setTerminalDrawerVisible: (visible) => {
      terminalDrawer.setTerminalDrawerVisible(visible);
    },
  });
  let appRegionResizeDrag:
    | {
        id: AppRegionId;
        axis: ResizableRegionAxis;
        edge: ResizableRegionEdge;
        startPoint: number;
        startSize: number;
        pendingSize: number;
        collapseRequested?: boolean;
        region: HTMLElement;
        handle: HTMLElement;
        frame?: number;
      }
    | undefined;
  const permissionsController = createPermissionsController({ projects, selectedProjectId, showToast });
  const {
    loadPermissionAutomation,
    reloadPermissionAutomation,
    permissionRevision,
    permissionInbox,
    permissionTimer,
    permissionAutomationByProject,
    pendingPermissions,
    permissionHistory,
    projectPendingPermissions,
    projectPermissionHistory,
    permissionCount,
    projectTabPermissionCount,
    permissionAutomation,
    refreshPermissions,
    startPermissionUpdates,
    resolvePermission,
    reviewAfterAuto,
    rememberPermissionAfterAuto,
    dismissReviewAfterAuto,
    revokePermissionRule,
    changePermissionRuleDecision,
    changePermissionRuleScope,
    changePermissionRulePattern,
    openPermissionRuleEditor,
    closePermissionRuleEditor,
    changePermissionRuleEditorKind,
    changePermissionRuleEditorExpression,
    savePermissionRuleEditor,
    permissionRules,
    permissionRulesLoading,
    permissionRulesDialogFor,
    permissionRuleEditorFor,
    permissionRulesPreviewFor,
    openPermissionRules,
    retryPermissionRules,
    legacyDiscardFor: permissionLegacyDiscardFor,
    openLegacyPermissionDiscard,
    closeLegacyPermissionDiscard,
    applyLegacyPermissionDiscard,
    closePermissionRules,
    searchPermissionRules,
    filterPermissionRules,
    loadMorePermissionRules,
    permissionRuleItems,
    selectablePermissionRuleKeys,
    selectPermissionRules,
    togglePermissionRuleAction,
    selectVisiblePermissionRules,
    permissionRuleActionsToCopy,
    clearPermissionRuleSelection,
    requestDeleteSelectedPermissionRules,
    applySelectedPermissionRules,
    permissionRulesMessage,
    lockedPermissionRules,
    unrefreshedPermissionRules,
    revokingPermissionRules,
    serverResolvedPermission,
    permissionRulesChanged,
    updatePermissionTimer,
    permissionPopupSurface,
    permissionSettingsModalOpen,
    notificationsPaused,
    setNotificationsPaused,
  } = permissionsController;
  // HS2-NAR3Y0: the launch availability of the projects that show a blocked chat or a limit halt
  // (and the sidebar's Drive project, HS2-99S0ME), read once and then on `tool_capacity` events, and the chats that failed while their provider
  // read Limited (their failure hides once it reads Available again).
  const launchAvailability = createLaunchAvailability((projectId) => {
    const target = projects.peek().find((item) => item.id === projectId);
    return target
      ? new Api(target.apiPath).launchAvailability(projectId)
      : Promise.reject(new Error('The project is closed.'));
  });
  const limitBlockedChats = signal<ReadonlySet<string>>(new Set());
  const disposeLaunchAvailabilityRetain = effect(() => {
    trackReactiveRead(conversationRenderRevision.value);
    const conversations = conversationStates.peek(),
      wanted = new Set<string>(),
      subjects: (ChatLimitSubject & { projectId: string })[] = [];
    for (const [projectId, chats] of Object.entries(terminalDrawerChatsByProject.value)) {
      const connections = driveConnectionsByProject.value[projectId] ?? [];
      for (const chat of chats) {
        if (chat.readOnly) continue;
        const error = conversationError(
          conversations[chat.connectionId] ?? EMPTY_CONVERSATION,
          connections.find((item) => item.id === chat.connectionId),
        );
        subjects.push({ projectId, connectionId: chat.connectionId, tool: chat.tool, ...(error ? { error } : {}) });
        if (error) wanted.add(projectId);
      }
    }
    for (const group of terminalGroups.value)
      if (group.sessions.some((session) => session.halt && isLimitHalt(session.halt.error_type)))
        wanted.add(group.projectId);
    // HS2-99S0ME: the sidebar's project, while its Drive button walks the saved order (no provider
    // override), so the button names the provider Drive will use.
    const sidebarProject = projects.value.find((item) => item.id === selectedProjectId.value);
    if (sidebarProject && featureOn('drive') && usesDefaultDrive(driveOverridesByProject.value[sidebarProject.id]))
      wanted.add(sidebarProject.id);
    // The first read waits for the next frame, so a warm project switch paints from cache before the
    // sidebar project's read starts (HS2-8YHY6V, HS2-99S0ME). The latest set wins within the frame.
    const retained = [...wanted];
    requestAnimationFrame(() => {
      launchAvailability.retain(retained);
    });
    const next = trackLimitBlockedChats(
      limitBlockedChats.peek(),
      subjects,
      (chat) => launchAvailability.readings.value[chat.projectId],
      launchAvailability.clock.value,
    );
    if (next !== limitBlockedChats.peek()) limitBlockedChats.value = next;
  });
  /** What a chat shows (HS2-NAR3Y0): its failure while still relevant, and the Continue provider. */
  function chatContinue(projectId: string, connectionId: string, tool: string, error: string | undefined) {
    return chatContinueView(
      { connectionId, tool, ...(error ? { error } : {}) },
      limitBlockedChats.value,
      launchAvailability.reading(projectId),
      launchAvailability.clock.value,
    );
  }
  const haltedSessionsController = createHaltedSessionsController({
    restoring: () => projectRestorePendingRoots.value.length > 0,
    unresolvedProjects: () =>
      projects.value
        .filter(
          (project) =>
            !terminalGroups.value.some((group) => group.projectId === project.id) ||
            !Object.hasOwn(driveConnectionsByProject.value, project.id),
        )
        .map((project) => project.id),
    episodes: () => {
      trackReactiveRead(conversationRenderRevision.value);
      return projectHaltedSessions(
        projects.value,
        terminalGroups.value,
        terminalDrawerChatsByProject.value,
        driveConnectionsByProject.value,
        conversationStates.peek(),
        {
          chat: chatContinue,
          halt: (projectId, session) =>
            session.halt
              ? haltContinueTool(
                  session.halt,
                  session.tool,
                  launchAvailability.reading(projectId),
                  launchAvailability.clock.value,
                )
              : undefined,
          label: aiToolLabel,
        },
      );
    },
    paused: () => notificationsPaused.value,
    permissionVisible: () =>
      !notificationsPaused.value &&
      (Boolean(permissionInbox.visible()) ||
        (conversationOpen.value &&
          pendingPermissions().some(
            (item) => item.projectId === selectedProjectId.value && item.connection === conversationConnectionId.value,
          ))),
    open: (episode) => {
      if (episode.kind === 'chat') openGridAIChat(episode.projectId, episode.sessionId);
      else openTerminalInProject(`${episode.projectId}:${episode.sessionId}`);
    },
    // HS2-NAR3Y0: Continue goes to the halted session's project, then opens a new session on the
    // named provider, seeded with the transcript: a chat, or a new AI shell whose session the server
    // seeds from the halted terminal's own session record (HS2-7NSYRN). The original stays.
    continueElsewhere: (episode) => {
      const tool = episode.continueWith?.tool;
      if (!tool) return;
      if (episode.kind === 'chat') openGridAIChat(episode.projectId, episode.sessionId);
      else openTerminalInProject(`${episode.projectId}:${episode.sessionId}`);
      if (episode.kind === 'chat' && episode.connectionId) void continueConversation(episode.connectionId, tool);
      else {
        const halted = terminalGroups
          .peek()
          .find((group) => group.projectId === episode.projectId)
          ?.sessions.find((session) => session.id === episode.sessionId);
        void createProjectTerminal(normalizedAiSelection({ tool }), undefined, {
          terminalId: episode.sessionId,
          ...(halted?.tool ? { tool: halted.tool } : {}),
        });
      }
    },
    answer: async (episode, answers) => {
      const current = projects.peek().find((item) => item.id === episode.projectId);
      if (!current || !episode.question) throw new Error('Question is no longer active.');
      return new Api(current.apiPath).answerTerminalQuestion(episode.sessionId, episode.question, answers);
    },
  });
  const projectLifecycleController = createProjectLifecycleController({
    projects,
    confirm: confirmation.request,
    selectedProjectId,
    selectedView,
    loading,
    error,
    hideVerifiedByProject,
    providerCapabilities,
    defaultProviders,
    terminalDrawerSelected,
    terminalDrawerVisible,
    project: () => project(),
    rememberedProjectRoots: () => currentRememberedProjectRoots(),
    activateOpenProject,
    captureComposerRestoreIntent: (projectId) => {
      composerRestoreIntent.capture(
        projectId,
        projectActivationGeneration,
        attachmentEpochs().composer,
        loadProjectWorkspaceSession(localStorage, projectId)?.composer.open,
      );
    },
    projectSelectionGeneration: () => projectSelectionGeneration,
    loadPermissionAutomation,
    setPermissionAutomation: (projectId, automation) => {
      permissionAutomationByProject.value = { ...permissionAutomationByProject.value, [projectId]: automation };
    },
    startPermissionUpdates,
    // The change-stream controller is created later; resolve it lazily.
    syncProjectChangeStreams: () => {
      syncProjectChangeStreams();
    },
    refreshProject,
    refreshCommands,
    refreshCustomViews,
    refreshDriveConnections,
    refreshTerminalDashboard: () => refreshTerminalDashboard(),
    restoreProjectSession,
    projectSessionInteractionVersion: () => projectSessionInteractionVersion,
    customViewFor,
    restoreCustomView,
    observeTerminalDrawer,
    requestProjectRefresh: (target) => projectTabRefresh.request(target),
    showToast,
  });
  const {
    projectDialogOpen,
    projectDialogError,
    remoteProjectDialogOpen,
    remoteProjectCheckouts,
    remoteProjectLoading,
    remoteProjectError,
    projectSourceChoiceOpen,
    desktopRemoteDialogOpen,
    desktopRemoteFormOpen,
    desktopRemoteServers,
    desktopRemoteEditing,
    desktopRemoteDiscovery,
    desktopRemotePairing,
    desktopRemoteBundle,
    desktopRemoteFormDraft,
    desktopRemoteBusy,
    desktopRemoteError,
    unhealthyServerRecovery,
    unhealthyServerRecoveryBusy,
    hs1MigrationProject,
    hs1MigrationBusy,
    hs1MigrationError,
    migrationJobsByRoot,
    migrationConnectionErrors,
    migrationJobDetails,
    migrationJobs,
    ticketSourceSetupProject,
    ticketSourceSetupError,
    providerConnections,
    providerSetupKind,
    providerEditingId,
    providerAccounts,
    providerAccountsError,
    signingOutAccount,
    unusedAccountSourceChoice,
    removingUnusedAccountSource,
    refreshProviderAccounts,
    signOutProviderAccount,
    requestUnusedAccountSourceRemoval,
    cancelUnusedAccountSourceRemoval,
    removeUnusedAccountSource,
    useGithubAccount,
    providerAccountChoice,
    useProviderAccount,
    requestProjectSourceRemoval,
    setProjectDefaultSource,
    setProjectSourceColor,
    relinkProjectGitSource,
    setProjectGitTicketPrefix,
    providerSettingsBusy,
    providerSettingsError,
    providerRemovingId,
    requestProviderRemoval,
    cancelProviderRemoval,
    removeExternalProvider,
    toggleProviderDisabled,
    refreshGitHubRepositories,
    loadEditingGitHubRepositories,
    chooseGitHubEnterprise,
    copyGitHubCode,
    reopenGitHubSignIn,
    githubAuth,
    ticketSourceSetupNavigation,
    createdGitTicketStore,
    ticketSourceRemoteBusy,
    ticketSourceRemoteError,
    projectRestoreFailures,
    selectedProjectRestoreRoot,
    projectsPendingActivation,
    isProjectOpening,
    projectRestoreRank,
    setProjectRestoreRanks,
    hs1SourceIdentity,
    retainProjectRestoreFailure,
    wireOpenedProject,
    presentOpenedProjectSetup,
    activateOpenedProject,
    openProject,
    retryProjectRestore,
    recoverUnhealthyProjectServer,
    chooseHs1TicketStore,
    importHs1Project,
    removeOldHs1Data,
    createProjectGitSource,
    connectCreatedGitRemote,
    refreshProviderConnections,
    saveExternalProvider,
    startGitHubSignIn,
    cancelGitHubSignIn,
    chooseProjectPath,
    chooseAndOpenProject,
    openProjectPicker,
    chooseLocalProject,
    chooseDesktopRemoteProject,
    beginDesktopRemotePair,
    chooseDesktopRemoteBundle,
    clearDesktopRemoteBundle,
    updateDesktopRemoteDraft,
    closeDesktopRemoteDialog,
    finishDesktopRemotePair,
    discoverDesktopRemoteServer,
    editDesktopRemoteServer,
    showDesktopRemoteForm,
    cancelDesktopRemoteForm,
    openDesktopRemoteCheckout,
    removeDesktopRemoteServer,
    openRemoteProjectDialog,
    openRemoteCheckout,
    reviewDesktopRemoteServer,
  } = projectLifecycleController;
  // Remembered remote project tabs show at once and stay while their host is unreachable
  // (HS2-EJ5K09, HS2-WNK73S). Remote-browser clients have no machine registry and never seed it.
  /** Startup's local restore settled; until then a remote tab never takes the selection. */
  let localProjectRestoreSettled = false;
  const remoteReconnect = createRemoteReconnect({
    open: (bindingId, checkoutId) => desktopRemoteOpen(bindingId, checkoutId),
    // HS2-4B0KSD: the live discovery names an expired or revoked approval apart from an unreachable host.
    probe: async (bindingId) => {
      const discovery = await desktopRemoteDiscover(bindingId);
      return { reachable: discovery.checkouts !== null, failure: discovery.failure ?? discovery.remote.last_failure };
    },
    isOpen: (id) => projects.value.some((item) => item.id === id),
    opened: async (placeholder, remote) => {
      await wireOpenedProject(
        remote.root,
        { ok: true, project: remote, providers: await new Api(remote.apiPath).providers().catch(() => []) },
        placeholder.rank,
      );
      startPermissionUpdates();
      syncProjectChangeStreams();
      // The tab takes the selection only when the user is on its placeholder, or nothing is selected.
      const onPlaceholder = selectedProjectRestoreRoot.value === remotePlaceholderTabId(placeholder.id);
      if (
        onPlaceholder ||
        (localProjectRestoreSettled && !selectedProjectId.value && !selectedProjectRestoreRoot.value)
      ) {
        if (onPlaceholder) selectedProjectRestoreRoot.value = '';
        await activateOpenedProject(remote);
      }
    },
    discard: (placeholder) => {
      void desktopRemoteForget(placeholder.bindingId, placeholder.checkoutId).catch(() => undefined);
    },
  });
  type RemoteCredentialWatch = {
    id: string;
    abort: AbortController;
    connecting: boolean;
    finished: boolean;
    display?: number;
  };
  let credentialWatch: RemoteCredentialWatch | undefined;
  function stopCredentialWatch() {
    const previous = credentialWatch;
    credentialWatch = undefined;
    if (!previous) return;
    previous.abort.abort();
    window.clearTimeout(previous.display);
    remoteReconnect.setCredentialAccess(previous.id, undefined);
  }
  const disposeCredentialWatch = effect(() => {
    const selected = remotePlaceholderProjectId(selectedProjectRestoreRoot.value);
    const item = remoteReconnect.placeholders.value.find(
      (placeholder) =>
        placeholder.id === selected && placeholder.phase !== 'expired' && placeholder.phase !== 'revoked',
    );
    if (item && credentialWatch?.id === item.id) {
      const retrying = credentialWatch.finished && item.connecting && !credentialWatch.connecting;
      credentialWatch.connecting = item.connecting;
      if (!retrying) return;
    }
    stopCredentialWatch();
    if (!item) return;
    const watch: RemoteCredentialWatch = {
      id: item.id,
      abort: new AbortController(),
      connecting: item.connecting,
      finished: false,
    };
    credentialWatch = watch;
    void watchCredentialAccess(
      (query, signal) => desktopRemoteCredentialAccess(item.bindingId, item.checkoutId, query, signal),
      (notice) => {
        if (credentialWatch !== watch) return;
        window.clearTimeout(watch.display);
        if (notice?.phase === 'waiting') {
          remoteReconnect.setCredentialAccess(item.id, undefined);
          watch.display = window.setTimeout(() => {
            remoteReconnect.setCredentialAccess(item.id, notice);
          }, LAUNCH_PHASE_THRESHOLD_MS);
        } else {
          remoteReconnect.setCredentialAccess(item.id, notice);
        }
      },
      watch.abort.signal,
    ).finally(() => {
      watch.finished = true;
    });
  });
  /** With no local project to show, reveal the first remote tab instead of the empty application. */
  function revealRemoteTabWhenIdle() {
    // HS2-A3J61P: a project still opening is activated by its own open, never twice.
    const reveal = remoteTabToReveal({
      restoreSettled: localProjectRestoreSettled,
      selectedProjectId: selectedProjectId.value,
      selectedRestoreRoot: selectedProjectRestoreRoot.value,
      projects: projects.value,
      opening: isProjectOpening,
      placeholderIds: remoteReconnect.placeholders.value.map((placeholder) => placeholder.id),
    });
    if (reveal?.kind === 'project') void activateOpenedProject(reveal.project);
    else if (reveal) selectProjectTab(remotePlaceholderTabId(reveal.placeholderId));
  }
  // Each opened remote tab's machine name, kept per device so its placeholder is named the same way
  // next time, before the host answers (HS2-GN0WKS).
  let remoteHostNames = loadRemoteHostNames(localStorage);
  const disposeRemoteHostNames = effect(() => {
    const next = rememberRemoteHostNames(remoteHostNames, projects.value);
    if (next === remoteHostNames) return;
    remoteHostNames = next;
    saveRemoteHostNames(localStorage, next);
  });
  async function restoreRemoteProjectTabs() {
    if (isRemoteClient()) return;
    const [servers, selected] = await Promise.all([
      listDesktopRemoteServers().catch(() => []),
      desktopRemoteSelected().catch(() => []),
    ]);
    desktopRemoteServers.value = servers;
    const restoring = remoteReconnect.restore(
      remoteTabPlaceholders(selected, servers, loadRemoteHostNames(localStorage)).map((placeholder) => ({
        ...placeholder,
        rank: projectTabRank(placeholder.id, placeholder.rank),
      })),
    );
    revealRemoteTabWhenIdle();
    await restoring;
  }
  /**
   * Remote projects whose change stream has been down past a short grace (HS2-WNK73S). The grace
   * timer only changes what is displayed; it never makes a request.
   */
  const remoteStreamsDown = signal<ReadonlySet<string>>(new Set());
  const remoteStreamDownTimers = new Map<string, number>();
  function remoteStreamHealth(projectId: string, live: boolean | undefined) {
    if (!isRemoteProjectId(projectId)) return;
    const setDown = (down: boolean) => {
      if (remoteStreamsDown.peek().has(projectId) === down) return;
      const next = new Set(remoteStreamsDown.peek());
      if (down) next.add(projectId);
      else next.delete(projectId);
      remoteStreamsDown.value = next;
    };
    if (live === false) {
      if (remoteStreamDownTimers.has(projectId) || remoteStreamsDown.peek().has(projectId)) return;
      remoteStreamDownTimers.set(
        projectId,
        window.setTimeout(() => {
          remoteStreamDownTimers.delete(projectId);
          setDown(true);
        }, REMOTE_STREAM_DOWN_GRACE_MS),
      );
      return;
    }
    window.clearTimeout(remoteStreamDownTimers.get(projectId));
    remoteStreamDownTimers.delete(projectId);
    setDown(false);
  }
  let projectSelectionGeneration = 0;
  const composerRestoreIntent = createComposerRestoreIntent();
  let projectActivationGeneration = 0,
    ticketCollectionGeneration = 0,
    commandRefreshGeneration = 0,
    projectSessionRestoreRun = 0;
  // Runs started here while a command refresh reads stay listed when it settles (HS2-YA6D31).
  const localRunStarts = createLocalRunStarts();
  const ticketCollectionRefreshTask = createTrailingTask<TicketView>(250, (view) => {
    const query = sortedTicketQuery(ticketViewQuery(view));
    const boardPagesMissing =
      viewMode.value === 'board' &&
      isPerColumnBoardView(view, workspaceSearchActive()) &&
      Object.keys(boardColumnPages.value).length === 0;
    if (JSON.stringify(query) === JSON.stringify(ticketPageQuery.value) && !boardPagesMissing) {
      ticketCollectionGeneration += 1;
      ticketCollectionState.value = undefined;
      return;
    }
    void refreshTicketCollection(view);
  });
  const project = () => projects.value.find((item) => item.id === selectedProjectId.value);
  const providerQueueSelection = signal<{ projectId: string; connectionId: string } | undefined>(undefined);
  const providerQueueState = signal<ProviderQueueState>({ kind: 'idle' });
  const providerQueue = createProviderQueueObservation({
    read: ({ apiPath, projectId, connectionId }, signal) =>
      new Api(apiPath, '', { trackBusy: false }).observeProviderQueue(projectId, connectionId, signal),
    publish: (state) => {
      providerQueueState.value = state;
    },
  });
  const providerQueueSources = (projectId: string) =>
    (defaultProviders.value[projectId]?.sources ?? []).filter((source) => source.provider === 'github');
  effect(() => {
    const current = project(),
      selection = providerQueueSelection.value,
      source =
        current && selection?.projectId === current.id
          ? providerQueueSources(current.id).find((candidate) => candidate.connectionId === selection.connectionId)
          : undefined;
    providerQueue.select(
      current && viewMode.value === 'workers' && selection && source
        ? { ...selection, apiPath: current.apiPath, locator: source.locator }
        : undefined,
    );
  });
  // HS2-MA5VQA, HS2-PYP3P1, HS2-RK9DY5: the real-time channels are created further down; the Workers
  // stream, the Orchestration view and the target lines ask for one only once a project shows.
  const realtimeChannelsRef: { current?: RealtimeChannels } = {};
  let workerStreamKey = '',
    workerStreamIncludePast = false,
    workerStreamRestart: ((includePast: boolean) => void) | undefined,
    workerStreamStop: (() => void) | undefined,
    workerDetailRefresh: ReturnType<typeof createWorkerTicketRefresh> | undefined,
    workerStreamGeneration = 0;
  effect(() => {
    const current = project(),
      sources = current ? defaultProviders.value[current.id]?.sources : undefined,
      gitSources = sources?.filter(isNativeStoreSource).map((source) => source.connectionId) ?? [],
      key =
        current &&
        (viewMode.value === 'workers' ||
          (viewMode.value === 'settings' && selectedSettingsCategory.value === 'development-strategy')) &&
        sources
          ? `${current.id}:${current.apiPath}:${gitSources.join(',')}`
          : '';
    const includePast = current !== undefined && workerShowPast.value === current.id;
    if (key === workerStreamKey) {
      // HS2-CPBSG9: only the past-workers choice changed; restart the reads, keep the shown snapshot.
      if (key && includePast !== workerStreamIncludePast) {
        workerStreamIncludePast = includePast;
        workerStreamRestart?.(includePast);
      }
      return;
    }
    workerStreamStop?.();
    workerDetailRefresh?.dispose();
    workerStreamStop = undefined;
    workerStreamRestart = undefined;
    workerStreamKey = key;
    workerStreamIncludePast = includePast;
    const generation = ++workerStreamGeneration;
    workerGitStatus.close();
    workerViews.value = {};
    workerDetails.value = {};
    workerErrors.value = {};
    workerSources.value = sources?.map((source) => ({
      connectionId: source.connectionId,
      name: source.name,
      capabilities: source.capabilities,
    }));
    workerLoading.value = false;
    if (!key || !current || !sources) return;
    const pending = new Set(gitSources);
    workerLoading.value = pending.size > 0;
    if (gitSources.length === 0) return;
    const client = new Api(current.apiPath, '', { trackBusy: false });
    const detailRefresh = createWorkerTicketRefresh({
      load: async (qualified) => (await client.checkoutTicket(current.id, qualified)).ticket,
      waitUntilSafe: () => localTicketMutationBarrier.wait(),
      publish: (ticket) => {
        if (generation !== workerStreamGeneration || project()?.id !== current.id) return;
        if (selectedTicket.peek()?.qualified_id === ticket.qualified_id) projectRefresh.invalidateSelectedDetail();
        batch(() => {
          workerDetails.value = { ...workerDetails.value, [ticket.qualified_id]: ticket };
          reconcileWorkerSelection(current.id, ticket);
        });
      },
    });
    workerDetailRefresh = detailRefresh;
    // HS2-CPBSG9: the cursor ignores include_past, so a restarted stream's first read always applies.
    let refreshed = new Set<string>();
    const open = (includePast: boolean) => {
      workerStreamStop?.();
      refreshed = new Set(gitSources);
      // HS2-RK9DY5: each source's views arrive on the project's tickets channel; the long poll is the fallback.
      const channel = realtimeChannelsRef.current?.get(current.apiPath, 'tickets');
      workerStreamStop = startWorkerViewStream({
        client,
        checkout: current.id,
        sources: gitSources,
        includePast,
        onSnapshot,
        onError,
        ...(channel ? { channel } : {}),
      });
    };
    workerStreamRestart = open;
    const onSnapshot = (source: string, snapshot: WorkerView) => {
        if (generation !== workerStreamGeneration) return;
        pending.delete(source);
        workerLoading.value = pending.size > 0;
        const previous = workerViews.value[source],
          changed = refreshed.delete(source) || previous?.cursor !== snapshot.cursor;
        batch(() => {
          workerErrors.value = Object.fromEntries(Object.entries(workerErrors.value).filter(([id]) => id !== source));
          if (changed) workerViews.value = { ...workerViews.value, [source]: snapshot };
        });
        if (!changed) return;
        workerGitStatus.viewChanged(source);
        const refs = [
          ...snapshot.workers.flatMap((worker) => [
            ...worker.tickets.map((item) => item.ticket),
            ...worker.planned.map((item) => item.entry.ticket),
          ]),
        ];
        const seen = new Set<string>();
        for (const ref of refs) {
          const qualified = qualifiedWorkerTicket(ref);
          if (seen.has(qualified)) continue;
          seen.add(qualified);
          detailRefresh.request(qualified, `${source}:${snapshot.cursor}`);
        }
      },
      onError = (source: string, reason: unknown) => {
        if (generation !== workerStreamGeneration) return;
        pending.delete(source);
        workerLoading.value = pending.size > 0;
        batch(() => {
          // HS2-KX87JC: a failed source's previous snapshot cannot prove current availability.
          workerViews.value = Object.fromEntries(Object.entries(workerViews.value).filter(([id]) => id !== source));
          workerErrors.value = {
            ...workerErrors.value,
            [source]: {
              connectionId: source,
              name: sources.find((item) => item.connectionId === source)?.name ?? source,
              message: errorText(reason),
            },
          };
        });
      };
    open(includePast);
  });
  effect(() => {
    const current = project(),
      ticket = selectedTicket.value;
    feedbackResponseDrafts.retain([
      ...(readerOpen.value && current && ticket
        ? [{ projectId: current.id, qualifiedId: ticket.qualified_id, surface: 'workspace-reader' }]
        : []),
      ...linkedReaderStack.value
        .filter((frame) => frame.open)
        .map((frame) => ({ projectId: frame.projectId, qualifiedId: frame.ticket.qualified_id, surface: frame.id })),
      // A minimized reader keeps its response in progress (HS2-Q8WF64).
      ...minimizedReaders.value.map((entry) => ({
        projectId: entry.projectId,
        qualifiedId: entry.qualifiedId,
        surface: entry.id,
      })),
    ]);
  });

  // Machine-wide terminal limits (HS2-Y5DYC0): load them from the server the active project talks to,
  // once per server, so emulators mounted afterward use the configured, memory-aware history.
  const terminalLimitsSettings = createTerminalLimitsSettings({
    notify: showToast,
    api: () => {
      const current = project();
      return current ? new Api(current.apiPath, '', { trackBusy: false }) : undefined;
    },
  });
  // App Settings → Notifications (HS2-DPBJJA): machine-wide channels and rules, loaded each time the
  // category opens; every change re-reads what the server stored. Nothing polls.
  const notificationSettings = createNotificationSettings({
    notify: showToast,
    api: () => {
      const current = project();
      return current ? new Api(current.apiPath, '', { trackBusy: false }) : undefined;
    },
    // HS2-DNQFB8: a rule may name any open project's saved views.
    savedViews: async () => {
      const answers = await Promise.allSettled(
        projects.value.map(async (open) => ({
          checkout: open.id,
          project: open.name,
          views: await new Api(open.apiPath, '', { trackBusy: false }).customViews(),
        })),
      );
      return answers.flatMap((answer) => (answer.status === 'fulfilled' ? [answer.value] : []));
    },
  });
  // App Settings → Devices (HS2-DXM0YN): one long poll follows the host's device list while the category
  // shows, and stops when it hides.
  // A grant changed elsewhere reaches this page over the change channel (HS2-A3TDNH); a refused list
  // read also re-checks it. `start` reads the grant signal, so this effect follows it either way.
  // HS2-4B0KSD: an ended session shows the renewal or pairing screen on reload, never a silently
  // failing page. A host that does not answer is a 503 from the bridge and ends nothing.
  const browserGrants = createBrowserGrants({
    onSessionEnded: () => {
      window.location.reload();
    },
  });
  // HS2-4B0KSD: renewal reminders for this browser's session and for each remote server an open tab
  // uses. Lifetimes come from answers the page already receives; a local timer re-renders on each
  // reminder day and issues no request.
  const approvalReminders = createRemoteApprovalReminders({
    requestRenewal: async (scope) => {
      if (scope === BROWSER_APPROVAL_SCOPE) {
        const renewal = await requestBrowserRenewal();
        if (!renewal.ok) throw new Error('The host did not accept the renewal request. Try again.');
        return sessionLifetimeOf(renewal.body);
      }
      const answer = await desktopRemoteRenew(scope);
      if (answer.failure) throw new Error(remoteFailureText(answer.failure));
      return sessionLifetimeOf(answer.device);
    },
  });
  effect(() => {
    const lifetime = browserSessionLifetime();
    if (lifetime && stampedBrowserAuthMode() === 'remote')
      approvalReminders.set(BROWSER_APPROVAL_SCOPE, 'this browser', lifetime);
    else approvalReminders.remove(BROWSER_APPROVAL_SCOPE);
  });
  /** Remote servers whose session lifetime this page already read; one read per open, never a poll. */
  const approvalsRead = new Set<string>();
  /** Each remote server's access from the same session read: read-only or ended access disables the
   * drawer's terminals (HS2-NHB2XF). */
  const remoteAccess = signal<ReadonlyMap<string, RemoteSessionAccess>>(new Map());
  function recordRemoteAccess(bindingId: string, answer: { device?: unknown; failure?: string | null }) {
    const access = remoteSessionAccess(answer),
      next = new Map(remoteAccess.peek());
    // An unreachable host keeps the last known access; anything else replaces it.
    if (!access && !answer.device && remoteFailureKind(answer.failure) === 'unreachable') return;
    if (access) next.set(bindingId, access);
    else next.delete(bindingId);
    remoteAccess.value = next;
  }
  /** One coalesced session re-read per server: its role, validity and approval lifetime (HS2-X8E1M2). */
  const rereadRemoteSession = createRemoteSessionFollower(async (bindingId) => {
    const answer = await desktopRemoteSession(bindingId);
    recordRemoteAccess(bindingId, answer);
    const lifetime = sessionLifetimeOf(answer.device);
    if (lifetime) {
      const item = projects.peek().find((candidate) => parseRemoteProjectId(candidate.id)?.bindingId === bindingId);
      approvalReminders.set(
        bindingId,
        desktopRemoteServers.peek().find((server) => server.id === bindingId)?.label ??
          item?.remoteHost ??
          item?.name ??
          bindingId,
        lifetime,
      );
    }
  });
  /**
   * A remote tab's access may have changed since it opened: a drawer item failed to start there
   * (HS2-NHB2XF), or its change stream delivered a grants event, resynced or dropped (HS2-X8E1M2).
   */
  function recheckRemoteAccess(projectId: string) {
    const bindingId = parseRemoteProjectId(projectId)?.bindingId;
    if (bindingId) void rereadRemoteSession(bindingId);
  }
  function remoteDrawerAccessNotice(projectId: string) {
    const bindingId = parseRemoteProjectId(projectId)?.bindingId;
    if (!bindingId) return undefined;
    const item = projects.value.find((candidate) => candidate.id === projectId);
    return drawerAccessNotice(remoteAccess.value.get(bindingId), item?.remoteHost ?? 'The remote server');
  }
  effect(() => {
    for (const item of projects.value) {
      const bindingId = parseRemoteProjectId(item.id)?.bindingId;
      if (!bindingId || approvalsRead.has(bindingId)) continue;
      approvalsRead.add(bindingId);
      const label =
        desktopRemoteServers.peek().find((server) => server.id === bindingId)?.label ?? item.remoteHost ?? item.name;
      void desktopRemoteSession(bindingId)
        .then((answer) => {
          recordRemoteAccess(bindingId, answer);
          const lifetime = sessionLifetimeOf(answer.device);
          if (lifetime) approvalReminders.set(bindingId, label, lifetime);
          else if (remoteFailureKind(answer.failure) === 'unreachable') approvalsRead.delete(bindingId);
        })
        .catch(() => {
          approvalsRead.delete(bindingId);
        });
    }
  });
  const remoteDevices = createRemoteDevices({ onForbidden: () => void browserGrants.refresh(), showToast });
  // HS2-9RNVS5: this browser's own mTLS certificate. One read when the page loads over HTTPS, the only
  // connection that can carry a client certificate; anything but an answer leaves the banner hidden.
  const deviceCertificate = createDeviceCertificateRenewal({ showToast });
  if (deviceCertificateReadable(window.location.protocol)) void deviceCertificate.load();
  effect(() => {
    if (selectedSettingsCategory.value === 'devices' && Boolean(project())) remoteDevices.start();
    else remoteDevices.stop();
  });
  // HS2-PWVG2Q: sources that leave the project (removed here, or in another window) leave its selection.
  effect(() => {
    const current = project();
    if (!current) return;
    setSettingsSelection(
      current.id,
      TICKET_SOURCES_SETTINGS_PAGE,
      pruneSettingsSelection(
        settingsSelectionOf(current.id, TICKET_SOURCES_SETTINGS_PAGE),
        ticketSourceIds(current.id),
      ),
    );
  });
  // HS2-KEMJYW: remembered answers that leave a surface (deleted here, in another window, or pushed out of
  // the three recent answers) leave its selection.
  effect(() => {
    const current = project();
    if (!current) return;
    for (const surface of ['preview', 'dialog'] as const) {
      const page = permissionRulesPage(surface);
      setSettingsSelection(
        current.id,
        page,
        pruneSettingsSelection(
          settingsSelectionOf(current.id, page),
          selectablePermissionRuleKeys(current.id, surface),
        ),
      );
    }
  });
  // HS2-ZXPBRX: backups that leave the project's list leave the Backup AI Providers selection.
  effect(() => {
    const current = project(),
      ids = backupProviderIds();
    if (!current) return;
    setSettingsSelection(
      current.id,
      AI_BACKUP_SETTINGS_PAGE,
      pruneSettingsSelection(settingsSelectionOf(current.id, AI_BACKUP_SETTINGS_PAGE), ids),
    );
  });
  // HS2-8VAEM7: commands that leave the project's list (a reload, another window's save) leave the selection.
  effect(() => {
    const current = project();
    if (!current || !commandSettingsReady(current.id)) return;
    setSettingsSelection(
      current.id,
      COMMAND_SETTINGS_PAGE,
      pruneSettingsSelection(
        settingsSelectionOf(current.id, COMMAND_SETTINGS_PAGE),
        commandSettingsDefinitions(current.id).map((command) => command.id),
      ),
    );
  });
  // HS2-6348BN: a list update that drops a request, device or certificate drops it from the selection too.
  effect(() => {
    const listed = remoteDevices.list.value;
    if (!listed) return;
    setSettingsSelection(
      '',
      REMOTE_DEVICES_SETTINGS_PAGE,
      pruneSettingsSelection(settingsSelectionOf('', REMOTE_DEVICES_SETTINGS_PAGE), remoteDevicesItemIds(listed)),
    );
  });
  // A new pairing request reaches an admin or host page without opening Devices (HS2-BZHMEV): badges on
  // Settings and the Devices category, plus one notice per arrival unless Devices already shows it.
  const pairingRequests = createPairingRequests({
    onForbidden: () => void browserGrants.refresh(),
    onArrival: (request) => {
      if (viewMode.peek() === 'settings' && selectedSettingsCategory.peek() === 'devices') return;
      showToast(pairingRequestNotice(request));
    },
    onRenewalRequest: (device) => {
      if (viewMode.peek() === 'settings' && selectedSettingsCategory.peek() === 'devices') return;
      showToast(renewalRequestNotice(device));
    },
  });
  // The open Devices list already follows the host; its updates feed the badges without another read.
  effect(() => {
    const list = remoteDevices.list.value;
    // Outside the effect, so a notice it raises subscribes this effect to nothing else.
    if (list)
      queueMicrotask(() => {
        pairingRequests.observe(list.pending, list.devices, list.certificates);
      });
  });
  // A grant gained or lost elsewhere starts or drops the requests (HS2-A3TDNH); the first read comes from
  // the change stream's initial resync. The device-list read itself runs after an await, untracked.
  let managedDevices: boolean | undefined;
  effect(() => {
    const manages = canManageRemoteDevices(),
      changed = managedDevices !== undefined && manages !== managedDevices;
    managedDevices = manages;
    if (!manages) pairingRequests.clear();
    else if (changed) void pairingRequests.refresh();
  });
  // App Settings → Projects (HS2-R806FZ): the list loads each time the category opens; nothing polls.
  const registeredProjects = createRegisteredProjects({ notify: showToast });
  let registeredProjectsShown = false;
  effect(() => {
    const shown = selectedSettingsCategory.value === 'projects' && Boolean(project());
    if (shown && !registeredProjectsShown) registeredProjects.start();
    else if (!shown && registeredProjectsShown) registeredProjects.stop();
    registeredProjectsShown = shown;
  });
  // HS2-622N6C: a reload that drops removed projects drops them from the page's selection too.
  effect(() => {
    const listed = registeredProjects.list.value;
    if (!listed) return;
    setSettingsSelection(
      '',
      REGISTERED_PROJECTS_SETTINGS_PAGE,
      pruneSettingsSelection(
        settingsSelectionOf('', REGISTERED_PROJECTS_SETTINGS_PAGE),
        listed.map((item) => item.id),
      ),
    );
  });
  // HS2-Q10YY2: a re-read that drops channels or rules drops them from the page's selection too.
  effect(() => {
    const listed = notificationSettings.config.value;
    if (!listed) return;
    setSettingsSelection(
      '',
      NOTIFICATION_SETTINGS_PAGE,
      pruneSettingsSelection(settingsSelectionOf('', NOTIFICATION_SETTINGS_PAGE), notificationItemIds(listed)),
    );
  });
  let notificationSettingsShown = false;
  effect(() => {
    const shown = selectedSettingsCategory.value === 'notifications' && Boolean(project());
    if (shown && !notificationSettingsShown) void notificationSettings.refresh();
    notificationSettingsShown = shown;
  });
  // The runtime lives as long as the page, so this subscription needs no teardown.
  onTerminalLimitsChange(() => {
    enforceWarmTerminalLimit();
  });
  // Every project's `apiPath` is its own checkout route, so key the load by the server origin; keying it
  // by `apiPath` refetched on each tab switch, ahead of the cached switch's first paint (HS2-8YHY6V).
  let terminalLimitsServer: string | undefined;
  effect(() => {
    const current = project();
    if (!current) return;
    const server = new URL(current.apiPath, window.location.href).origin;
    if (server === terminalLimitsServer) return;
    terminalLimitsServer = server;
    void terminalLimitsSettings.refresh();
  });
  // Measure each project's repositories once when it is first shown, so the shell can warn while
  // one is over a GitHub limit (HS2-P1GYWH). One request per project, never repeated on a timer;
  // the statistics view refreshes the same report when it opens.
  const repositorySizeRequested = new Set<string>();
  effect(() => {
    const current = project();
    if (!current || repositorySizeRequested.has(current.id)) return;
    repositorySizeRequested.add(current.id);
    // Outside this effect's tracking scope, like the statistics loads (HS2-QF44T7).
    queueMicrotask(() => {
      void loadRepositorySize(current);
    });
  });
  const repositorySizeReport = (projectId: string) => {
    const state = repositorySizeByProject.value[projectId];
    return state?.status === 'ready' ? state.report : undefined;
  };
  // Ticket-store sync health for the shell's publication-failure strip (HS2-ADHFKZ): loaded when
  // a project is first shown and on `ticket_store_sync` change events, never on a timer.
  // HS2-JGFPG4: a transient failure retries on the bounded backoff; one that persists is forgotten, so
  // showing the project again asks again. HS2-JAJFC2: it raises no toast. An unreachable server is
  // already shown by the app's connection state, and a refusal means there is no health to show.
  // A background health read never drives the busy bars, including its quiet retries (HS2-JAJFC2).
  const ticketStoreSync = createTicketStoreSync(
    (target) => new Api(target.apiPath, '', { trackBusy: false }).checkoutRepositorySync(target.id),
    {
      repair: (target, source) =>
        new Api(target.apiPath, '', { trackBusy: false }).checkoutSyncRepair(target.id, source),
    },
  );
  effect(() => {
    const current = project();
    if (!current) return;
    // HS2-C07C8Y: after the switch has painted, so a warm switch issues no request before its first
    // frame; this matters since a failed load is asked again on the next show (HS2-JGFPG4).
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (project()?.id === current.id) ticketStoreSync.loadOnce(current);
      }),
    );
  });
  const ticketStoreSyncReport = ticketStoreSync.report;
  const attachmentRepair = createAttachmentRepairController({
    active: project,
    request: (target, request) => new Api(target.apiPath, '').checkoutAttachmentRepair(target.id, request),
    refresh: (target) => void ticketStoreSync.load(target),
  });
  const disposeAttachmentRepair = effect(attachmentRepair.closeForProjectChange);
  // Still-opening remembered roots stay remembered, in place, if the set is saved mid-restore (HS2-2BEJXD).
  /**
   * Every tab of the project strip in its shown order, local tabs by root and remote tabs by project
   * id, including still-opening local roots and not-yet-open remote placeholders (HS2-NRBWGF).
   */
  const currentProjectTabOrder = () =>
    interleaveByRank<string>(
      projects.value.map((item) => (parseRemoteProjectId(item.root) ? item.id : item.root)),
      (key) => {
        const item = projects.value.find((candidate) => candidate.root === key || candidate.id === key);
        return item && projectRestoreRank(item.id);
      },
      [
        ...pendingRestoreEntries((root) => root),
        ...remoteReconnect.placeholders.value
          .filter((placeholder) => !projects.value.some((item) => item.id === placeholder.id))
          .map((placeholder) => ({ rank: placeholder.rank, item: placeholder.id })),
      ],
    );
  /**
   * One project-strip drag (HS2-76EZFJ): reorder the whole shown order, opened tabs, still-opening
   * roots and remote placeholders alike, then rank every tab by its new index, so the interleave
   * that draws the strip, a placeholder that opens later and a root that registers later all agree.
   */
  function reorderProjectTabs(sourceId: string, targetId: string, position: TabDropPosition): boolean {
    const next = reorderProjectStrip(
      currentProjectTabOrder(),
      projectStripOrderKey(sourceId, projects.value),
      projectStripOrderKey(targetId, projects.value),
      position,
    );
    if (!next) return false;
    const index = new Map(next.map((key, at) => [key, at])),
      rankOf = (item: Project) =>
        index.get(projectStripOrderKey(item.id, projects.value) ?? item.id) ?? Number.MAX_SAFE_INTEGER;
    projects.value = [...projects.value].sort((left, right) => rankOf(left) - rankOf(right));
    setProjectRestoreRanks([
      ...projects.value.map((item) => [item.id, rankOf(item)] as const),
      ...remoteReconnect.placeholders.peek().flatMap((item) => {
        const rank = index.get(item.id);
        return rank === undefined ? [] : [[item.id, rank] as const];
      }),
    ]);
    remoteReconnect.rerank((id) => index.get(id));
    projectTabRank = projectTabRanks(next);
    return true;
  }
  const currentRememberedProjectRoots = () => [
    ...new Set([
      ...interleaveByRank(
        projects.value.map((item) => ({ root: item.root, rank: projectRestoreRank(item.id) })),
        (item) => item.rank,
        pendingRestoreEntries((root) => ({ root, rank: undefined as number | undefined })),
      )
        .map((item) => item.root)
        .filter((root) => !parseRemoteProjectId(root)),
      ...projectRestoreFailures.value.map((item) => item.root),
    ]),
  ];
  // HS2-W27N1D: Orchestration shows only for an Orchestration project; its surface is created below.
  const orchestrationSurfaceRef: { current?: OrchestrationSettingsSurface } = {};
  const settingsCategory = (): SettingsCategory => {
    const category = orchestrationSurfaceRef.current?.settingsCategory() ?? selectedSettingsCategory.value;
    // A feature area's category whose feature was turned off shows the default category (HS2-3GJZGG).
    return settingsCategoryShown(category, true) ? category : 'sources';
  };
  let developmentRequestKey = '';
  const developmentReadVersions = new Map<string, number>();
  function invalidateDevelopmentReads(id: string): number {
    const version = (developmentReadVersions.get(id) ?? 0) + 1;
    developmentReadVersions.set(id, version);
    developmentLoading.value = { ...developmentLoading.value, [id]: false };
    return version;
  }
  async function refreshDevelopmentStrategy(current: Project) {
    const id = current.id,
      version = invalidateDevelopmentReads(id);
    developmentLoading.value = { ...developmentLoading.value, [id]: true };
    developmentMessages.value = { ...developmentMessages.value, [id]: '' };
    const api = new Api(current.apiPath, '');
    // The integration policy only adds the upfront allowance notice; the save reads it again before deciding.
    void api.integrationStrategies(id).then(
      (integration) => {
        if (developmentReadVersions.get(id) === version)
          integrationReports.value = { ...integrationReports.value, [id]: integration };
      },
      () => undefined,
    );
    try {
      const report = await api.developmentStrategy(id);
      if (developmentReadVersions.get(id) !== version) return;
      developmentReports.value = { ...developmentReports.value, [id]: report };
      developmentDrafts.value = { ...developmentDrafts.value, [id]: draftFromDevelopmentReport(report) };
    } catch (error) {
      if (developmentReadVersions.get(id) !== version) return;
      developmentMessages.value = {
        ...developmentMessages.value,
        [id]: errorText(error),
      };
    } finally {
      if (developmentReadVersions.get(id) === version) {
        developmentLoading.value = { ...developmentLoading.value, [id]: false };
      }
    }
  }
  effect(() => {
    const current = project(),
      key =
        current && viewMode.value === 'settings' && selectedSettingsCategory.value === 'development-strategy'
          ? `${current.id}:${current.apiPath}`
          : '';
    if (developmentRequestKey === key) return;
    developmentRequestKey = key;
    if (key && current) void refreshDevelopmentStrategy(current);
  });
  function updateDevelopmentStrategyField(field: string, value: string | boolean | string[]) {
    const current = project();
    if (!current) return;
    const report = developmentReports.value[current.id],
      draft = developmentDrafts.value[current.id];
    if (!report || !draft) return;
    invalidateDevelopmentReads(current.id);
    // HS2-XKRY3K: choosing New Custom… opens the dialog over the draft it would replace.
    if (field === 'selection' && value === NEW_CUSTOM && developmentCustomDialogs.value[current.id] === undefined)
      developmentCustomDialogs.value = { ...developmentCustomDialogs.value, [current.id]: draft };
    developmentDrafts.value = {
      ...developmentDrafts.value,
      [current.id]:
        field === 'selection' && typeof value === 'string'
          ? selectDevelopmentStrategy(draft, value, report.policy)
          : changeDevelopmentStrategyField(draft, field, value),
    };
    developmentMessages.value = { ...developmentMessages.value, [current.id]: '' };
  }
  /**
   * Write one integration-policy change (HS2-NJZ495) through the same revision-checked PUT as the
   * strategy allowance: build the next policy from the read one, save it, and show the outcome. A
   * refusal or a concurrent change (412) keeps the message beside the section and re-reads the policy.
   */
  async function writeIntegrationPolicy(
    build: (policy: IntegrationStrategyPolicy) => IntegrationStrategyPolicy,
    success: string,
    after?: () => void,
  ): Promise<boolean> {
    const current = project();
    if (!current) return false;
    const id = current.id,
      report = integrationReports.value[id];
    if (!report || integrationBusy.value[id]) return false;
    const api = new Api(current.apiPath, '');
    integrationBusy.value = { ...integrationBusy.value, [id]: true };
    integrationMessages.value = { ...integrationMessages.value, [id]: '' };
    try {
      const saved = await api.saveIntegrationStrategies(id, build(report.policy), report.revision);
      integrationReports.value = { ...integrationReports.value, [id]: saved };
      after?.();
      showToast(success);
      return true;
    } catch (error) {
      // HS2-NK2F6K: a concurrent change answers 412; the re-read below shows the current policy.
      const text =
        error instanceof ApiHttpError && error.status === 412
          ? 'Another change to the integration policy was saved first. The modes below are current; try again.'
          : errorText(error);
      integrationMessages.value = { ...integrationMessages.value, [id]: text };
      void api.integrationStrategies(id).then(
        (fresh) => {
          integrationReports.value = { ...integrationReports.value, [id]: fresh };
        },
        () => undefined,
      );
      return false;
    } finally {
      integrationBusy.value = { ...integrationBusy.value, [id]: false };
    }
  }
  function openIntegrationAllow(mode: string) {
    const current = project();
    if (!current || (mode !== 'batch' && mode !== 'ci-staged' && mode !== 'pr-review')) return;
    integrationMessages.value = { ...integrationMessages.value, [current.id]: '' };
    integrationAllowDrafts.value = { ...integrationAllowDrafts.value, [current.id]: integrationAllowDraft(mode) };
  }
  function updateIntegrationAllowField(field: string, value: string) {
    const current = project(),
      draft = current && integrationAllowDrafts.value[current.id];
    if (!current || !draft) return;
    integrationAllowDrafts.value = {
      ...integrationAllowDrafts.value,
      [current.id]: changeIntegrationAllowField(draft, field, value),
    };
    // A refusal describes the fields as they were; editing one clears it.
    integrationMessages.value = { ...integrationMessages.value, [current.id]: '' };
  }
  function cancelIntegrationAllow() {
    const current = project();
    if (!current || integrationBusy.value[current.id]) return;
    integrationAllowDrafts.value = { ...integrationAllowDrafts.value, [current.id]: undefined };
    integrationMessages.value = { ...integrationMessages.value, [current.id]: '' };
  }
  async function saveIntegrationAllow() {
    const current = project(),
      draft = current && integrationAllowDrafts.value[current.id];
    if (!current || !draft) return;
    const id = current.id;
    await writeIntegrationPolicy(
      (policy) => allowIntegrationWith(policy, draft),
      `${INTEGRATION_LABELS[draft.strategy]} integration allowed.`,
      () => {
        integrationAllowDrafts.value = { ...integrationAllowDrafts.value, [id]: undefined };
      },
    );
  }
  async function makeIntegrationDefault(mode: string) {
    if (mode !== 'serial' && mode !== 'batch' && mode !== 'ci-staged' && mode !== 'pr-review') return;
    await writeIntegrationPolicy(
      (policy) => withIntegrationDefault(policy, mode),
      `${INTEGRATION_LABELS[mode]} is now the project's default integration.`,
    );
  }
  async function withdrawIntegration(mode: string) {
    const current = project();
    if (!current || (mode !== 'batch' && mode !== 'ci-staged' && mode !== 'pr-review')) return;
    const label = INTEGRATION_LABELS[mode];
    const confirmed = await confirmation.request({
      title: `Withdraw ${label} integration?`,
      message: `Development strategies and integrators can no longer choose ${label} for this project. A running integrator keeps its strategy until it restarts.`,
      confirmLabel: 'Withdraw',
    });
    if (!confirmed) return;
    await writeIntegrationPolicy((policy) => withoutIntegration(policy, mode), `${label} integration withdrawn.`);
  }
  /** Open the custom strategy dialog over the current draft (HS2-XKRY3K). */
  function openDevelopmentCustom() {
    const current = project(),
      draft = current && developmentDrafts.value[current.id];
    if (!current || !draft || developmentCustomDialogs.value[current.id] !== undefined) return;
    developmentCustomDialogs.value = { ...developmentCustomDialogs.value, [current.id]: draft };
  }
  /** Close the custom strategy dialog and restore the draft from before it opened (HS2-XKRY3K). */
  function cancelDevelopmentCustom() {
    const current = project(),
      snapshot = current && developmentCustomDialogs.value[current.id];
    if (!current || !snapshot || developmentSaving.value[current.id]) return;
    developmentCustomDialogs.value = { ...developmentCustomDialogs.value, [current.id]: undefined };
    developmentDrafts.value = { ...developmentDrafts.value, [current.id]: snapshot };
    developmentMessages.value = { ...developmentMessages.value, [current.id]: '' };
  }
  async function saveDevelopmentStrategy() {
    const current = project();
    if (!current) return;
    const id = current.id,
      report = developmentReports.value[id],
      draft = developmentDrafts.value[id];
    if (!report || !draft || developmentSaving.value[id]) return;
    invalidateDevelopmentReads(id);
    const saving = (value: boolean) => {
      developmentSaving.value = { ...developmentSaving.value, [id]: value };
    };
    saving(true);
    developmentMessages.value = { ...developmentMessages.value, [id]: '' };
    const api = new Api(current.apiPath, ''),
      required = requiredIntegration(draft);
    let allowed: string | undefined;
    try {
      const policy = policyFromDevelopmentDraft(report.policy, draft);
      // HS2-N0KNHK: a selection whose integration mode the project has not allowed is never saved into a
      // server conflict, and the mode is never allowed silently. Read the policy now (another client may have
      // changed it since the page loaded), then confirm and record the reason through the same
      // integration-policy route as the headless strategy-allow command before saving the strategy.
      if (required !== 'serial') {
        const integration = await api.integrationStrategies(id);
        integrationReports.value = { ...integrationReports.value, [id]: integration };
        if (!integrationAllowed(integration.policy, required)) {
          const reason = allowanceReason(draft.allowReason),
            mode = INTEGRATION_LABELS[required];
          saving(false);
          const confirmed = await confirmation.request({
            title: `Allow ${mode} integration for this project?`,
            message: `This strategy integrates through ${mode}. Allowing it records your reason in the project's shared integration policy. The integration default stays ${INTEGRATION_LABELS[integration.policy.default]}, a running integrator keeps its strategy, and CI gates still decide what reaches main.`,
            confirmLabel: 'Allow and Save',
          });
          if (!confirmed) return;
          saving(true);
          const updated = await api.saveIntegrationStrategies(
            id,
            allowIntegration(integration.policy, required, reason),
            integration.revision,
          );
          integrationReports.value = { ...integrationReports.value, [id]: updated };
          allowed = mode;
        }
      }
      const saved = await api.saveDevelopmentStrategy(id, policy);
      invalidateDevelopmentReads(id);
      developmentReports.value = { ...developmentReports.value, [id]: saved };
      if (developmentDrafts.value[id] === draft) {
        developmentDrafts.value = { ...developmentDrafts.value, [id]: draftFromDevelopmentReport(saved) };
      }
      // HS2-XKRY3K: a saved custom strategy closes its dialog; a refusal keeps it open with the edits.
      developmentCustomDialogs.value = { ...developmentCustomDialogs.value, [id]: undefined };
      // HS2-1K6122: a save's outcome is a toast; a failure also stays beside the form until the next change.
      showToast(
        allowed ? `${allowed} integration allowed and development strategy saved.` : 'Development strategy saved.',
      );
    } catch (error) {
      const detail = errorText(error),
        // An allowance that landed stays: the project is valid either way, and saving again only needs the strategy.
        reason = allowed
          ? `${allowed} integration is now allowed for this project, but the strategy was not saved. ${detail}`
          : detail;
      developmentMessages.value = { ...developmentMessages.value, [id]: reason };
      showToast(`The development strategy could not be saved. ${reason}`);
    } finally {
      saving(false);
    }
  }
  function setSettingsCategory(_projectId: string, category: SettingsCategory) {
    selectedSettingsCategory.value = category;
    if (category === 'guidance') {
      void refreshGuidance();
      // HS2-K99RB5: Update AI Tool Files on Open and its scope chip.
      if (_projectId) void settingScopes.refresh(_projectId, GUIDANCE_SCOPED_KEYS);
    }
  }
  const hideVerifiedColumn = () => hideVerifiedByProject.value[selectedProjectId.value] ?? false;
  const canUpdateSelected = () =>
    selectedTicket.value
      ? (entryOf(providerCapabilities.value, selectedTicket.value.connection_id)?.update ?? true)
      : false;
  // Started phases are git-provider workflow state; a ticket's own project decides (HS2-ANRXAE).
  const canEditStartedPhaseFor = (projectId: string, connectionId: string) =>
    Boolean(
      defaultProviders.value[projectId]?.sources.some(
        (source) => source.connectionId === connectionId && isNativeStoreSource(source),
      ),
    );
  const canEditStartedPhaseSelected = () => {
    const ticket = selectedTicket.value;
    const current = project();
    return Boolean(
      ticket && current && canUpdateSelected() && canEditStartedPhaseFor(current.id, ticket.connection_id),
    );
  };
  const noteCapabilities = () =>
    selectedTicket.value ? providerCapabilities.value[selectedTicket.value.connection_id] : undefined;
  const canAddNotes = () => noteCapabilities()?.notes ?? true;
  const canEditNotes = () => noteCapabilities()?.note_edit ?? canUpdateSelected();
  const canDeleteNotes = () => noteCapabilities()?.note_delete ?? canUpdateSelected();
  const canUseAttachments = () =>
    selectedTicket.value
      ? (entryOf(providerCapabilities.value, selectedTicket.value.connection_id)?.attachments ?? true)
      : false;
  // An append-only provider (GitHub's assets repository) adds and serves files but cannot edit
  // existing ones; servers that predate the capability edit whatever they can attach (HS2-HSA64D).
  const attachmentsEditableFor = (connectionId: string) => {
    const capabilities = providerCapabilities.value[connectionId];
    return capabilities?.attachment_edit ?? capabilities?.attachments ?? true;
  };
  const canEditAttachments = () =>
    canUseAttachments() && Boolean(selectedTicket.value && attachmentsEditableFor(selectedTicket.value.connection_id));
  // A delete-only provider (Jira) removes attachments it cannot rename (HS2-51ADSG); servers that
  // predate the capability delete exactly what they can edit.
  const attachmentsRemovableFor = (connectionId: string) => {
    const capabilities = providerCapabilities.value[connectionId];
    return capabilities?.attachment_delete ?? attachmentsEditableFor(connectionId);
  };
  const canRemoveAttachments = () =>
    canUseAttachments() && Boolean(selectedTicket.value && attachmentsRemovableFor(selectedTicket.value.connection_id));
  const capabilitiesFor = (connectionId: string) => providerCapabilities.value[connectionId];
  const defaultProvider = () => defaultProviders.value[selectedProjectId.value];
  // The Info tab's Blocked By editor (HS2-CHH28E).
  const ticketBlockersController = createTicketBlockersController({
    project: () => project(),
    selectedTicket,
    tickets,
    capabilitiesFor: (connectionId) => providerCapabilities.value[connectionId],
    sourceName: (projectId, connectionId) =>
      defaultProviders.value[projectId]?.sources.find((source) => source.connectionId === connectionId)?.name,
    canUpdateSelected: () => canUpdateSelected(),
    showToast,
    linkedReader: (frameId) => linkedReaderSubject(frameId),
  });
  const newTicketSource = () =>
    resolveNewTicketSource(
      defaultProvider(),
      composerSource.value ?? lastTicketSourceByProject.value[selectedProjectId.value],
    );
  /** The open project's ticket source display name for a connection (HS2-Y32T8A). */
  const ticketSourceName = (connectionId: string) =>
    defaultProviders.value[project()?.id ?? '']?.sources.find((source) => source.connectionId === connectionId)?.name;
  /** Why a workspace ticket's provider cannot change Up Next, or undefined (HS2-Y32T8A). */
  const upNextDisabledReasonFor = (ticket: Pick<WireTicketRow, 'connection_id'>) =>
    ticketUpNextDisabledReason([ticket], (connectionId) => providerCapabilities.value[connectionId], ticketSourceName);
  const canStageNewTicketAttachments = () => {
    const capabilities = newTicketSource()?.capabilities;
    return (capabilities?.create ?? true) && (capabilities?.attachments ?? true);
  };
  // Existing tags plus a development-strategy override tag for each strategy this project can use,
  // including its own custom ones once its policy has been read (HS2-PN74AH).
  const tagSuggestions = () => [
    ...new Set([
      ...tickets.value.flatMap((ticket) => ticket.tags),
      ...developmentStrategyTagSuggestions(developmentReports.value[project()?.id ?? '']),
    ]),
  ];
  // Read the project's strategy policy once, when a ticket is first selected there, so the tag
  // editor can offer its custom strategies. One attempt per project server, never retried in a loop.
  const strategyTagReads = new Set<string>();
  effect(() => {
    const current = project();
    if (!current || selectedTicketKeys.value.length === 0) return;
    const key = `${current.id}:${current.apiPath}`;
    if (strategyTagReads.has(key)) return;
    strategyTagReads.add(key);
    if (developmentReports.peek()[current.id]) return;
    void new Api(current.apiPath, '').developmentStrategy(current.id).then(
      (report) => {
        if (!developmentReports.peek()[current.id])
          developmentReports.value = { ...developmentReports.peek(), [current.id]: report };
      },
      () => undefined,
    );
  });
  const api = () => new Api(project()?.apiPath ?? '');
  const milestoneClient = (target: Project) => new Api(target.apiPath);
  const milestoneSettings = createMilestoneSettings((target) => new Api(target.apiPath));
  const milestoneWorkFocus = createMilestoneWorkFocus(
    (target) => new Api(target.apiPath),
    () => {
      showToast(SHARED_SETTING_WRITE_TOAST);
    },
  );
  const workerFocusMilestoneProject = () =>
    viewMode.value === 'workers' && Object.values(workerViews.value).some((view) => view.focused_milestones?.length)
      ? project()
      : undefined;
  const settingsMilestoneProject = () =>
    viewMode.value === 'settings' && settingsCategory() === 'milestones' ? project() : undefined;
  const milestoneRegistry = createMilestoneRegistry(milestoneClient);
  const workFocusMilestones = (target: Project) =>
    milestoneRegistry.error(target.id) ? undefined : milestoneRegistry.listing(target.id)?.milestones;
  effect(() => {
    const current = settingsMilestoneProject();
    if (current) {
      void milestoneSettings.refresh(current);
      void milestoneWorkFocus.refresh(current);
    }
    // Its rows open the shipped Edit Milestone dialog, which reads the full registry (HS2-ZVFBV6).
    if (current) void milestoneRegistry.refresh(current);
  });
  const milestoneWorkspace = createMilestoneWorkspace({
    project,
    client: milestoneClient,
    listing: milestoneRegistry.listing,
    // Settings › Milestones creates through the same dialog; its list shows the result at once (HS2-81Z203).
    refresh: async (target) => {
      await milestoneRegistry.refresh(target);
      const settings = settingsMilestoneProject();
      if (settings?.id === target.id && settings.apiPath === target.apiPath) await milestoneSettings.refresh(settings);
    },
  });
  /** HS2-S0AC2V: Settings › Milestones' selection, the one card the inspector shows, as ids. */
  const milestoneSettingsSelectedIds = (projectId: string): readonly string[] => {
    const id = milestoneWorkspace.selectedMilestone(projectId)?.id;
    return id === undefined ? [] : [id];
  };
  const isMilestoneWorkspaceOpen = (target: Project) =>
    selectedProjectId.peek() === target.id && viewMode.peek() === 'settings' && settingsCategory() === 'milestones';
  // Settings › Milestones inspects a selected milestone (HS2-0QGM8S).
  const milestoneInspectionProject = settingsMilestoneProject;
  const refreshMilestoneRegistry = (target: Project) => {
    if (
      isMilestoneWorkspaceOpen(target) ||
      settingsMilestoneProject()?.id === target.id ||
      milestoneSurfaceProject.peek()?.id === target.id ||
      workerFocusMilestoneProject()?.id === target.id ||
      ticketSchedule.needsRegistry(target.id)
    )
      void milestoneRegistry.refresh(target);
    // A ticket change can alter an inspector card without changing the roll-up (HS2-9WXBGF).
    if (isMilestoneWorkspaceOpen(target)) milestoneMemberRows.reload(target);
  };
  // HS2-HC6CVE, HS2-FTX6RC: milestones focus every ticket view. Showing one of them reads the person's
  // pins once per project; only a project with pins also reads the registry for each pinned
  // milestone's title, due date, and state. Milestone change events refresh both.
  const milestoneFocusChoice = signal<RememberedMilestoneFocus>(loadMilestoneFocus(localStorage));
  const milestoneFocusProject = computed(() =>
    (viewMode.value === 'list' || viewMode.value === 'board') && isMilestoneFocusView(selectedView.value)
      ? project()
      : undefined,
  );
  // Each project's pins load once, never again on a switch back; milestone change events refresh them.
  // Both reads wait for the next frame, so a warm project switch paints from cache first (HS2-8YHY6V).
  const milestoneFocusLoaded = new Set<string>();
  const disposeMilestoneFocusPins = effect(() => {
    const current = milestoneFocusProject.value,
      key = current && milestoneSettingsKey(current);
    if (!current || !key || milestoneFocusLoaded.has(key)) return;
    milestoneFocusLoaded.add(key);
    requestAnimationFrame(() => {
      void milestoneSettings.refresh(current);
    });
  });
  // The default set needs the registry even with nothing pinned (HS2-P7VXRC).
  const disposeMilestoneFocusRegistry = effect(() => {
    const current = milestoneFocusProject.value ?? workerFocusMilestoneProject();
    if (current && !milestoneRegistry.listing(current.id) && !milestoneRegistry.error(current.id))
      requestAnimationFrame(() => {
        if (!milestoneRegistry.listing(current.id)) void milestoneRegistry.refresh(current);
      });
  });
  const milestoneFocusFor = (scope: TicketScope) => {
    const current = project();
    if (!current) return { shown: [], pinned: [] };
    return {
      ...focusMilestones(
        milestoneRegistry.listing(current.id)?.milestones ?? [],
        milestoneSettings.view(current).listing?.pinned_ids ?? [],
        scope,
      ),
      // Each view keeps its own choice (HS2-FTX6RC).
      focus: isMilestoneFocusView(scope) ? milestoneFocusChoice.value[current.id]?.[scope] : undefined,
    };
  };
  const chooseMilestoneFocus = (focus: MilestoneFocus, view: MilestoneFocusView) => {
    const current = project();
    if (!current) return;
    milestoneFocusChoice.value = withMilestoneFocus(milestoneFocusChoice.peek(), current.id, view, focus);
    saveMilestoneFocus(localStorage, milestoneFocusChoice.peek());
  };
  // The inspected milestone's member rows, for the inspector's shared ticket cards (HS2-TB9YAR). They
  // reload with each registry summary refresh, which the change stream drives.
  const milestoneMemberRows = createMilestoneMemberRows<Project>(async (target, milestoneId) => {
    const page = await new Api(target.apiPath, '', { trackBusy: false }).checkoutTicketRowsPaged(target.id, {
      milestone: milestoneId,
      collection: 'all',
    });
    return page.items;
  });
  const disposeMilestoneMemberRows = effect(() => {
    const current = milestoneInspectionProject();
    milestoneMemberRows.sync(current, current && milestoneWorkspace.selectedMilestone(current.id));
  });
  // HS2-9WXBGF: the inspected milestone's loaded member rows, so the ticket context menu opened on
  // an inspector card acts on its ticket even when the ticket list has not loaded it.
  const milestoneContextRows = (projectId: string): WireTicketRow[] => {
    if (!milestoneInspectionProject()) return [];
    const milestone = milestoneWorkspace.selectedMilestone(projectId);
    return milestone ? Object.values(milestoneMemberRows.rowsFor(projectId, milestone.id) ?? {}) : [];
  };
  /** Rows ticket actions resolve beyond the loaded list: an inspected milestone's members and, in
   * Workers, the worker tickets' loaded details, so the selected worker ticket's Up Next and More
   * actions act on it by its qualified id (HS2-HJC6ZW). */
  const ticketActionContextRows = (projectId: string): WireTicketRow[] => {
    const rows = milestoneContextRows(projectId);
    return viewMode.value === 'workers' && project()?.id === projectId
      ? [...rows, ...Object.values(workerDetails.value).filter((ticket) => ticket !== undefined)]
      : rows;
  };
  const advisoryClaimResource = createAdvisoryClaimResource(api);
  // Created on first advisory use, never at startup: a page whose random source fails must
  // still boot and show its other surfaces (HS2-2MZWZT broke HS2-3ZBQDG by minting it eagerly).
  let advisoryWorkerId: string | undefined;
  const advisoryWorker = () => {
    if (advisoryWorkerId !== undefined) return advisoryWorkerId;
    let saved: string | null = null;
    try {
      saved = sessionStorage.getItem('hotsheet:advisory-worker');
    } catch {
      // Storage can be unavailable; the worker id then lasts for this page only.
    }
    advisoryWorkerId = saved ?? `web-${browserRandomId()}`;
    if (saved === null) {
      try {
        sessionStorage.setItem('hotsheet:advisory-worker', advisoryWorkerId);
      } catch {
        // Same: keep the in-memory id.
      }
    }
    return advisoryWorkerId;
  };
  const advisoryOperationKey = (checkout: string, connection: string, nativeId: string) =>
    `hotsheet:advisory-operation:${JSON.stringify([checkout, connection, nativeId])}`;
  const advisoryOperation = (checkout: string, connection: string, nativeId: string) => {
    try {
      return sessionStorage.getItem(advisoryOperationKey(checkout, connection, nativeId)) ?? undefined;
    } catch {
      return undefined;
    }
  };
  const setAdvisoryOperation = (checkout: string, connection: string, nativeId: string, operation?: string) => {
    try {
      const key = advisoryOperationKey(checkout, connection, nativeId);
      if (operation) sessionStorage.setItem(key, operation);
      else sessionStorage.removeItem(key);
    } catch {
      /* Session storage is optional; live state still works. */
    }
  };
  const advisoryClaimAttempt = (checkout: string, connection: string, nativeId: string) => {
    try {
      const parsed = JSON.parse(
        sessionStorage.getItem(`${advisoryOperationKey(checkout, connection, nativeId)}:claim`) ?? 'null',
      ) as { operation_id?: string; expires_unix_ms?: number } | null;
      return parsed?.operation_id && parsed.expires_unix_ms && parsed.expires_unix_ms > Date.now()
        ? { operation_id: parsed.operation_id, expires_unix_ms: parsed.expires_unix_ms }
        : undefined;
    } catch {
      return undefined;
    }
  };
  const setAdvisoryClaimAttempt = (
    checkout: string,
    connection: string,
    nativeId: string,
    attempt?: { operation_id: string; expires_unix_ms: number },
  ) => {
    try {
      const key = `${advisoryOperationKey(checkout, connection, nativeId)}:claim`;
      if (attempt) sessionStorage.setItem(key, JSON.stringify(attempt));
      else sessionStorage.removeItem(key);
    } catch {
      /* A session without storage can still claim; retries then need a fresh read. */
    }
  };
  effect(() => {
    const current = project(),
      ticket = selectedTicket.value;
    const supported = ticket && providerCapabilities.value[ticket.connection_id]?.advisory_claims;
    advisoryClaimResource.select(
      current && ticket && supported
        ? {
            checkout: current.id,
            connection: ticket.connection_id,
            nativeId: ticket.native_id,
            apiPath: current.apiPath,
          }
        : undefined,
    );
  });
  const advisoryClaimNotice = (ticket: WireTicketRow) => {
    const current = project(),
      state = advisoryClaimResource.state.value;
    if (
      !current ||
      !providerCapabilities.value[ticket.connection_id]?.advisory_claims ||
      state.target?.checkout !== current.id ||
      state.target.apiPath !== current.apiPath ||
      state.target.connection !== ticket.connection_id ||
      state.target.nativeId !== ticket.native_id
    )
      return undefined;
    return {
      status: state.status,
      loading: state.loading,
      busy: state.busy,
      error: state.error,
      unreachable: advisoryProviderUnreachable(state),
      worker: advisoryWorker(),
      operationId: activeAdvisoryOperationId(
        state.status,
        advisoryWorker(),
        advisoryOperation(current.id, ticket.connection_id, ticket.native_id),
      ),
    };
  };
  async function handleAdvisoryAction(action: string) {
    const current = project(),
      ticket = selectedTicket.value,
      state = advisoryClaimResource.state.peek();
    if (
      !current ||
      !ticket ||
      state.target?.checkout !== current.id ||
      state.target.apiPath !== current.apiPath ||
      state.target.connection !== ticket.connection_id ||
      state.target.nativeId !== ticket.native_id
    )
      return;
    if (action === 'advisory-refresh') {
      await advisoryClaimResource.refresh();
      return;
    }
    const own = state.status?.projection.claims.find((claim) => claim.worker === advisoryWorker());
    // HS2-315TEM: an unreachable provider takes a provisional claim the server replays under the same id.
    const provisional = action === 'advisory-claim' && advisoryProviderUnreachable(state);
    if (
      action === 'advisory-claim' &&
      !provisional &&
      (!state.status?.remote_verified ||
        state.status.provisional ||
        state.status.projection.conflicted ||
        state.status.projection.claims.length)
    )
      return;
    if (action !== 'advisory-claim' && !own) return;
    const previousAttempt =
      action === 'advisory-claim'
        ? advisoryClaimAttempt(current.id, ticket.connection_id, ticket.native_id)
        : undefined;
    const operationId =
      action === 'advisory-claim' ? (previousAttempt?.operation_id ?? browserOutboxId()) : own?.operation_id;
    if (!operationId) return;
    if (action === 'advisory-claim')
      setAdvisoryOperation(current.id, ticket.connection_id, ticket.native_id, operationId);
    const expires = previousAttempt?.expires_unix_ms ?? Date.now() + 30 * 60 * 1000;
    if (action === 'advisory-claim')
      setAdvisoryClaimAttempt(current.id, ticket.connection_id, ticket.native_id, {
        operation_id: operationId,
        expires_unix_ms: expires,
      });
    const renewExpiry = advisoryRenewExpiry(operationId);
    if (action === 'advisory-renew' && renewExpiry === undefined) return;
    const kind =
      action === 'advisory-release'
        ? { type: 'release' as const }
        : {
            type: action === 'advisory-renew' ? ('renew' as const) : ('claim' as const),
            expires_unix_ms: action === 'advisory-claim' ? expires : (renewExpiry ?? expires),
          };
    const result = await advisoryClaimResource.submit({
      worker: advisoryWorker(),
      operation_id: operationId,
      kind,
      ...(provisional ? { provisional: true } : {}),
    });
    if (result && action === 'advisory-claim')
      setAdvisoryClaimAttempt(current.id, ticket.connection_id, ticket.native_id);
    if (result && action === 'advisory-release')
      setAdvisoryOperation(current.id, ticket.connection_id, ticket.native_id);
  }
  async function checkGuidanceUpdates(force = false) {
    const current = project();
    if (!current) return;
    const generation = ++guidanceUpdateGeneration;
    const key = `hotsheet:guidance-updates:${current.id}`;
    const buildIdentity = guidanceUpdateBuildIdentity(current.compatibility);
    if (!force) {
      try {
        const cached = JSON.parse(localStorage.getItem(key) ?? 'null') as GuidanceUpdateCacheEntry | null;
        if (
          typeof cached?.checkedAt === 'number' &&
          Number.isFinite(cached.checkedAt) &&
          cached.checkedAt >= 0 &&
          cached.checkedAt <= Date.now()
        ) {
          guidanceUpdates.value = parseGuidanceSourceUpdates(cached.updates);
          guidanceUpdatesCheckedAt.value = cached.checkedAt;
          if (guidanceUpdateCacheIsFresh(cached, buildIdentity, Date.now())) {
            guidanceUpdatesLoading.value = false;
            guidanceUpdatesError.value = '';
            return;
          }
        }
      } catch {
        // Storage can be unavailable; the explicit check still works.
      }
    }
    guidanceUpdatesLoading.value = true;
    guidanceUpdatesError.value = '';
    try {
      const updates = await new Api(current.apiPath, '', { trackBusy: false }).checkoutGuidanceUpdates(current.id);
      if (generation !== guidanceUpdateGeneration || project()?.id !== current.id) return;
      const checkedAt = Date.now();
      guidanceUpdates.value = updates;
      guidanceUpdatesCheckedAt.value = checkedAt;
      try {
        localStorage.setItem(key, JSON.stringify({ checkedAt, buildIdentity, updates }));
      } catch {
        /* optional cache */
      }
    } catch (error) {
      if (generation === guidanceUpdateGeneration && project()?.id === current.id)
        guidanceUpdatesError.value = errorText(error);
    } finally {
      if (generation === guidanceUpdateGeneration) guidanceUpdatesLoading.value = false;
    }
  }
  async function reviewGuidanceSource(sourceId: string) {
    const current = project();
    if (!current || guidanceReviewLoading.value) return;
    guidanceUpdatesOpen.value = true;
    guidanceReviewLoading.value = true;
    guidanceReviewError.value = '';
    guidanceReview.value = undefined;
    try {
      const review = await new Api(current.apiPath).checkoutGuidanceReview(current.id, sourceId);
      if (project()?.id === current.id) guidanceReview.value = review;
    } catch (error) {
      if (project()?.id === current.id) guidanceReviewError.value = errorText(error);
    } finally {
      guidanceReviewLoading.value = false;
    }
  }
  function invalidateGuidanceBatchReview() {
    ++guidanceBatchGeneration;
    guidanceBatchReview.value = undefined;
    guidanceBatchError.value = '';
  }
  async function reviewGuidanceBatch() {
    const current = project();
    if (!current || guidanceBatchLoading.value) return;
    const generation = ++guidanceBatchGeneration;
    const rows = [
      { id: guidanceSourceId.value, repository: guidanceRepository.value, refs: guidanceRef.value },
      ...guidanceBatchRows.value,
    ];
    const requests: GuidanceBatchSource[] = rows.map((row) => ({
      id: row.id.trim(),
      repository: row.repository.trim(),
      refs: row.refs
        .split(/[\n,]/)
        .map((ref) => ref.trim())
        .filter(Boolean),
    }));
    if (requests.some((request) => !request.id || !request.repository || !request.refs.length)) {
      guidanceBatchError.value = 'Each source needs an ID, repository, and at least one ref.';
      guidanceBatchReview.value = undefined;
      return;
    }
    guidanceBatchLoading.value = true;
    guidanceBatchError.value = '';
    guidanceBatchReview.value = undefined;
    try {
      const review = await new Api(current.apiPath).reviewCheckoutGuidanceBatch(current.id, requests);
      if (generation === guidanceBatchGeneration && project()?.id === current.id) guidanceBatchReview.value = review;
    } catch (error) {
      if (generation === guidanceBatchGeneration && project()?.id === current.id)
        guidanceBatchError.value = errorText(error);
    } finally {
      guidanceBatchLoading.value = false;
    }
  }
  async function registerGuidanceBatch() {
    const review = guidanceBatchReview.value;
    if (!review || guidanceBatchLoading.value) return;
    await updateGuidance({ action: 'register_batch', review });
    invalidateGuidanceBatchReview();
  }
  async function refreshReviewedGuidance() {
    const review = guidanceReview.value;
    const source = guidanceOverview.value?.sources.find((item) => item.id === review?.update.id);
    if (!source || review?.update.state !== 'revision_changed' || !review.update.observed_commit) return;
    await updateGuidance({
      action: 'register',
      id: source.id,
      repository: source.repository,
      ref: source.requested_ref,
      expected_commit: review.update.observed_commit,
    });
  }
  async function refreshGuidance(current = project(), quiet = false) {
    if (!current) return;
    const generation = ++guidanceLoadGeneration;
    if (guidanceProjectId !== current.id) {
      guidanceProjectId = current.id;
      ++guidanceRecommendationsGeneration;
      guidanceRecommendationsLoading.value = false;
      ++guidanceInterviewGeneration;
      guidanceInterviewLoading.value = false;
      guidanceInterview.value = undefined;
      guidanceInterviewError.value = '';
      guidanceInterviewBusy.value = false;
      guidanceInterviewAnswerDraft.value = '';
      guidanceOverview.value = undefined;
      guidanceUpdates.value = [];
      guidanceUpdatesCheckedAt.value = undefined;
      guidanceUpdatesOpen.value = false;
      guidanceReview.value = undefined;
      guidanceRulePreview.value = undefined;
      guidanceRecommendations.value = undefined;
      guidanceRecommendationsError.value = '';
      recommendationDecisionBusy.value = '';
      guidanceRecommendationsOpen.value = false;
      rulesyncUpdateReport.value = null;
      guidanceRepository.value = '';
      guidanceRef.value = 'main';
      guidanceBatchRows.value = [];
      invalidateGuidanceBatchReview();
      guidanceBatchLoading.value = false;
      guidanceOlderCommitDrafts.value = {};
      guidanceSourceId.value = 'ai-playbook';
      guidanceSearchModel.clear();
      guidanceSearchOpen.value = false;
      guidanceOwnerFilter.value = '';
      guidanceTagFilter.value = '';
    }
    guidanceLoading.value = true;
    guidanceMessage.value = '';
    rulesyncUpdateReport.value = null;
    void checkGuidanceUpdates();
    void refreshGuidanceRecommendations(current);
    void new Api(current.apiPath, '', { trackBusy: false })
      .checkoutRulesyncUpdates(current.id)
      .then((report) => {
        if (generation === guidanceLoadGeneration && project()?.id === current.id) rulesyncUpdateReport.value = report;
      })
      .catch(() => {
        // The guidance overview remains usable with an older or unavailable server.
      });
    const draftGeneration = guidanceBatchGeneration;
    try {
      const next = await new Api(current.apiPath, '', { trackBusy: !quiet }).checkoutGuidance(current.id);
      if (generation === guidanceLoadGeneration && project()?.id === current.id) {
        guidanceOverview.value = next;
        guidanceReview.value = undefined;
        guidanceRulePreview.value = undefined;
        // HS2-4PNWAT: a late overview must not replace a draft typed while it loaded.
        if (draftGeneration === guidanceBatchGeneration) {
          const chosen = next.sources.find((source) => source.id === guidanceSourceId.value);
          guidanceRepository.value = chosen?.repository ?? next.default_repository;
          guidanceRef.value = chosen?.requested_ref ?? 'main';
        }
      }
    } catch (error) {
      if (generation === guidanceLoadGeneration) guidanceMessage.value = errorText(error);
    } finally {
      if (generation === guidanceLoadGeneration) guidanceLoading.value = false;
    }
  }
  async function refreshGuidanceRecommendations(current = project()) {
    if (!current) return;
    void refreshGuidanceInterview(current);
    const generation = ++guidanceRecommendationsGeneration;
    guidanceRecommendationsLoading.value = true;
    guidanceRecommendationsError.value = '';
    try {
      const report = await new Api(current.apiPath, '', { trackBusy: false }).checkoutGuidanceRecommendations(
        current.id,
      );
      if (generation === guidanceRecommendationsGeneration && project()?.id === current.id)
        guidanceRecommendations.value = report;
    } catch (error) {
      if (generation === guidanceRecommendationsGeneration && project()?.id === current.id)
        guidanceRecommendationsError.value = errorText(error);
    } finally {
      if (generation === guidanceRecommendationsGeneration) guidanceRecommendationsLoading.value = false;
    }
  }
  async function refreshGuidanceInterview(current = project()) {
    if (!current) return;
    const generation = ++guidanceInterviewGeneration;
    guidanceInterviewLoading.value = true;
    guidanceInterviewError.value = '';
    try {
      const review = await new Api(current.apiPath, '', { trackBusy: false }).checkoutGuidanceInterview(current.id);
      if (generation === guidanceInterviewGeneration && project()?.id === current.id) guidanceInterview.value = review;
    } catch (error) {
      if (generation === guidanceInterviewGeneration && project()?.id === current.id)
        guidanceInterviewError.value = errorText(error);
    } finally {
      if (generation === guidanceInterviewGeneration) guidanceInterviewLoading.value = false;
    }
  }
  async function openGuidanceInterview() {
    const current = project();
    const fingerprint = guidanceInterview.value?.preview.fingerprint;
    if (!current || !fingerprint || guidanceInterviewBusy.value) return;
    const generation = ++guidanceInterviewGeneration;
    guidanceInterviewBusy.value = true;
    guidanceInterviewError.value = '';
    try {
      const review = await new Api(current.apiPath).openCheckoutGuidanceInterview(current.id, fingerprint);
      if (generation === guidanceInterviewGeneration && project()?.id === current.id) guidanceInterview.value = review;
    } catch (error) {
      if (generation === guidanceInterviewGeneration && project()?.id === current.id)
        guidanceInterviewError.value = errorText(error);
    } finally {
      if (generation === guidanceInterviewGeneration) guidanceInterviewBusy.value = false;
    }
  }
  async function copyGuidanceInterviewPrompt() {
    const review = guidanceInterview.value;
    if (review?.state === 'not_started' || !review?.preview.outbound_prompt) return;
    try {
      await copyText(review.preview.outbound_prompt);
      // HS2-1K6122: an action's outcome is a toast, never the inline status line.
      showToast('Interview prompt copied. Share it with an AI tool you choose.');
    } catch (error) {
      guidanceInterviewError.value = errorText(error);
    }
  }
  async function submitGuidanceInterview() {
    const current = project();
    const review = guidanceInterview.value;
    if (!current || !review || guidanceInterviewBusy.value) return;
    let answer: GuidanceInterviewReview['answer'];
    try {
      const parsed: unknown = JSON.parse(guidanceInterviewAnswerDraft.value);
      if (!parsed || typeof parsed !== 'object' || !('advice' in parsed) || !Array.isArray(parsed.advice))
        throw new Error('Paste the AI advisory JSON with an advice array.');
      answer = parsed as GuidanceInterviewReview['answer'];
    } catch (error) {
      guidanceInterviewError.value = errorText(error);
      return;
    }
    const generation = ++guidanceInterviewGeneration;
    guidanceInterviewBusy.value = true;
    guidanceInterviewError.value = '';
    try {
      const result = await new Api(current.apiPath).submitCheckoutGuidanceInterview(
        current.id,
        review.preview.fingerprint,
        answer,
      );
      if (generation === guidanceInterviewGeneration && project()?.id === current.id) {
        guidanceInterview.value = result;
        showToast('AI advice recorded for review. Guidance selection is unchanged.');
      }
    } catch (error) {
      if (generation === guidanceInterviewGeneration && project()?.id === current.id)
        guidanceInterviewError.value = errorText(error);
    } finally {
      if (generation === guidanceInterviewGeneration) guidanceInterviewBusy.value = false;
    }
  }
  async function decideGuidanceRecommendation(decision: GuidanceRecommendationDecision) {
    const current = project();
    if (!current || recommendationDecisionBusy.value) return;
    const generation = ++guidanceRecommendationsGeneration;
    guidanceRecommendationsLoading.value = false;
    const decisionKey = `${decision.source}:${decision.kind}:${decision.name}`;
    recommendationDecisionBusy.value = decisionKey;
    guidanceRecommendationsError.value = '';
    try {
      const client = new Api(current.apiPath);
      const report = await client.decideCheckoutGuidanceRecommendation(current.id, decision);
      if (generation !== guidanceRecommendationsGeneration || project()?.id !== current.id) return;
      guidanceRecommendations.value = report;
      const overview = await client.checkoutGuidance(current.id);
      if (generation !== guidanceRecommendationsGeneration || project()?.id !== current.id) return;
      guidanceOverview.value = overview;
      void refreshGuidanceInterview(current);
      showToast(
        decision.decision === 'accepted'
          ? 'Suggestion selected. Apply Selected Guidance when ready.'
          : 'Suggestion dismissed for this evidence.',
      );
    } catch (error) {
      if (generation === guidanceRecommendationsGeneration && project()?.id === current.id)
        guidanceRecommendationsError.value = errorText(error);
    } finally {
      if (generation === guidanceRecommendationsGeneration) recommendationDecisionBusy.value = '';
    }
  }
  async function updateGuidance(action: GuidanceAction) {
    const current = project();
    if (!current || guidanceLoading.value) return;
    const generation = guidanceLoadGeneration;
    guidanceLoading.value = true;
    guidanceMessage.value = '';
    try {
      const next = await new Api(current.apiPath).updateCheckoutGuidance(current.id, action);
      if (generation === guidanceLoadGeneration && project()?.id === current.id) {
        guidanceOverview.value = next;
        guidanceReview.value = undefined;
        guidanceRulePreview.value = undefined;
        void refreshGuidanceRecommendations(current);
        if (action.action === 'register' || action.action === 'register_batch') void checkGuidanceUpdates(true);
        showToast(
          {
            register: 'Source pinned. Review the selection, then apply.',
            register_batch: 'Reviewed source revisions pinned. Review the selection, then apply.',
            select: 'Selection updated. Apply to install it.',
            cache_rule_version: 'Older rule version cached. Choose it, preview changes, then apply.',
            choose_rule_version: 'Rule version selected. Preview changes, then apply.',
            owner: 'Instruction writer selected. Apply when ready.',
            bundled_sections: 'Bundled sections updated. Apply to write them.',
            apply: 'Selected guidance applied.',
          }[action.action],
        );
      }
    } catch (error) {
      if (generation === guidanceLoadGeneration) {
        // The failure also stays on the page until the next change (its persistent record).
        guidanceMessage.value = errorText(error);
        showToast(`The guidance could not be changed. ${guidanceMessage.value}`);
      }
    } finally {
      if (generation === guidanceLoadGeneration) guidanceLoading.value = false;
    }
  }
  async function previewGuidanceRule(source: string, rule: string) {
    const current = project();
    if (!current) return;
    const stillShown = () => {
      const shown = guidanceRulePreview.value;
      return shown?.source === source && shown.rule === rule;
    };
    if (guidanceRulePreview.value?.source === source && guidanceRulePreview.value.rule === rule) {
      guidanceRulePreview.value = undefined;
      return;
    }
    guidanceRulePreview.value = { source, rule, loading: true, error: '' };
    try {
      const result = await new Api(current.apiPath).checkoutGuidanceRulePreview(current.id, source, rule);
      if (project()?.id === current.id && stillShown())
        guidanceRulePreview.value = { source, rule, loading: false, error: '', result };
    } catch (error) {
      if (project()?.id === current.id && stillShown())
        guidanceRulePreview.value = {
          source,
          rule,
          loading: false,
          error: errorText(error),
        };
    }
  }
  // Custom saved views belong to the Ticket groups and saved views feature area (HS2-3GJZGG); off, none
  // is offered and a selected one falls back to the Queue.
  const customViewsFor = (projectId = selectedProjectId.value) =>
    featureOn('ticket-groups') ? (customViewsByProject.value[projectId] ?? []) : [];
  effect(() => {
    if (!featureOn('ticket-groups') && customTicketViewKey(selectedView.value)) selectedView.value = 'all';
  });
  function customViewFor(view: TicketView, projectId = selectedProjectId.value) {
    const id = customTicketViewKey(view);
    return id ? customViewsFor(projectId).find((item) => item.id === id) : undefined;
  }
  const {
    savedViewDialogOpen,
    savedViewDialogSession,
    savedViewDialogMode,
    savedViewName,
    savedViewHelpOpen,
    savedViewBusy,
    savedViewError,
    savedViewMenu,
    savedViewDeleteTargetId,
    savedViewDeleteBusy,
    savedViewDeleteError,
    openSavedViewDialog,
    openSavedViewRename,
    closeSavedViewDialog,
    focusSavedViewQuery,
    savedViewSearchModel,
    savedViewSearchTokenOffset,
    saveSavedView,
    openSavedViewDelete,
    closeSavedViewDelete,
    deleteSavedView,
  } = createSavedViewsController({
    project,
    customViewsByProject,
    customViewsFor,
    customViewFor,
    selectedView,
    searchQuery,
    searchTokens,
    // The workspace search controller is created later; resolve it lazily.
    availableSearchTags: () => availableSearchTags(),
    availableSearchGroups: () => availableSearchGroups(),
    selectTicketView,
    showToast,
  });
  // A shared view's query is an implicit scope (HS2-50R1YQ): it never populates the search bar, and any
  // search-bar query narrows it as `(view query) AND (search-bar query)`.
  function activateCustomView() {
    searchMatchKeys.value = undefined;
    resetProgressiveTicketRendering();
    scheduleTicketSearch();
  }
  /** Restore a selected shared view; sessions saved before HS2-50R1YQ copied its query into the bar, so drop it. */
  function restoreCustomView(view: CustomView) {
    flushWorkspaceSearch();
    if (orderedSearchText(searchQuery.value, searchTokens.value, () => true).trim() === view.query.trim())
      workspaceSearchModel.clear();
    activateCustomView();
  }
  function selectTicketView(next: TicketView, { refresh = true }: { refresh?: boolean } = {}) {
    if (shellMode.value === 'stats' && statsProjectId.value !== undefined) {
      setShellMode('project');
      viewMode.value = ticketViewMode.value;
      persistWorkspacePreferences();
    }
    ticketCollectionRefreshTask.cancel();
    ticketCollectionGeneration += 1;
    const definition = customViewFor(next);
    if (customTicketViewKey(next) && !definition) return;
    const finishTiming = beginInteractionTiming('ticket-view-change', { view: next }),
      previous = selectedView.value,
      nextSelection = selectionAfterTicketViewChange(previous, next, selectedTicketKeys.value);
    batch(() => {
      if (nextSelection.length !== selectedTicketKeys.value.length) {
        cancelTicketDrafts();
        selectedCorruptKey.value = undefined;
        selectedTicketKeys.value = nextSelection;
        ticketSelectionAnchor = undefined;
        selectedTicket.value = null;
      }
      resetProgressiveTicketRendering();
      resetBoardColumnPages();
      // Choosing a sidebar view leaves All Tickets for that view (HS2-4J6764).
      searchAllTickets.value = false;
      selectedView.value = next;
      if (definition) activateCustomView();
      else if (customTicketViewKey(previous)) searchMatchKeys.value = undefined;
      ticketCollectionState.value =
        refresh && !definition && next !== 'errors' && !workspaceSearchActive()
          ? { projectId: selectedProjectId.value, view: next, status: 'loading' }
          : undefined;
    });
    if (refresh && !definition && next !== 'errors') {
      if (workspaceSearchActive()) void refreshTicketSearch();
      else ticketCollectionRefreshTask.schedule(next);
    }
    scheduleProjectSessionPersistence();
    finishTiming();
  }

  async function refreshTicketCollection(view: TicketView) {
    const current = project(),
      query = sortedTicketQuery(ticketViewQuery(view)),
      generation = ++ticketCollectionGeneration;
    if (!current) return;
    const active = () =>
      generation === ticketCollectionGeneration && project()?.id === current.id && selectedView.value === view;
    try {
      // Lists and board columns both page in the active sort: the server's keyset cursor is bound to that
      // sort, so page one is the head of the order the user sees and Load more appends below it (HS2-9ZZ8QQ).
      const board = boardRefreshSpec(view, current.id),
        index = await loadProjectTicketRefresh(new Api(current.apiPath), current.id, query, board);
      if (!active()) return;
      if (index.tickets)
        partialSourcesByProject.value = {
          ...partialSourcesByProject.value,
          [current.id]: Boolean(index.sourceErrors?.length),
        };
      if (index.tickets) {
        const mergedTickets = mergeRetainedCreatedRows(
          index.tickets,
          pendingCreatedTickets.retain(current.id, index.tickets),
        );
        boardColumnPages.value = boardPagesWithVisibleLimit(index.boardPages ?? {});
        ticketPageQuery.value = query;
        tickets.value = mergedTickets;
        ticketNextCursor.value = index.nextCursor;
        ticketRowsByProject.value = { ...ticketRowsByProject.value, [current.id]: mergedTickets };
        if (index.ticketCounts) {
          ticketCountsByProject.value = { ...ticketCountsByProject.value, [current.id]: index.ticketCounts };
          recordAuthoritativeTicketTrend(current.id, index.ticketCounts);
        }
        scheduleClaimLeaseExpiry();
      }
      ticketCollectionState.value = index.ticketsError ? { projectId: current.id, view, status: 'error' } : undefined;
      corruptTickets.value = index.corruptTickets ?? [];
      refreshError.value = [index.ticketsError, index.corruptTicketsError].filter(Boolean).join(' · ');
    } catch (reason) {
      if (active()) {
        ticketCollectionState.value = { projectId: current.id, view, status: 'error' };
        refreshError.value = errorText(reason);
      }
    }
  }
  const terminalDashboardController = createTerminalDashboardController({
    projects,
    selectedProjectId: () => selectedProjectId.value,
    terminalGroups,
    terminalDashboardLoading,
    terminalDashboardMessage,
    terminalVisibility,
    terminalVisibilityDialogScope: () => terminalVisibilityDialogScope.value,
    terminalDrawerOrderByProject,
    terminalDrawerChatsByProject: () => terminalDrawerChatsByProject.value,
    terminalNames: () => terminalNames.value,
    hasDriveConnections: (projectId) => Object.hasOwn(driveConnectionsByProject.value, projectId),
    refreshDriveConnections,
    reconcileTerminalNames,
    workspaceTerminalGroups: () => workspaceTerminalGroups(),
    chatFeatureOn: () => featureOn('ai-chat'),
    minimizedProjectIds: () => minimizedProjectIds.value,
    aiToolLabel,
    showToast,
    error,
  });
  const {
    terminalSession,
    terminalHiddenKeys,
    terminalScopeGroups,
    terminalAvailableTypes,
    terminalVisibleTypes,
    terminalHiddenCount,
    persistTerminalVisibility,
    terminalVisibilityScopeFor,
    terminalKeysForVisibilityDialog,
    drawerTabOrder,
    currentDrawerTabIds,
    persistDrawerTabOrder,
    refreshTerminalDashboard,
    supersedeTerminalSnapshots,
    clearTerminalHalt,
    setFeedbackPrimary,
  } = terminalDashboardController;
  // The workspace grid and drawer sizes follow whichever element currently renders them: a re-render
  // that replaces the measured node must re-bind the observer, or the size freezes (HS2-0PF13V).
  const terminalDashboardSizeObserver = createTrackedSizeObserver({
    // The drawer's own grid carries the same measure marker; only the workspace dashboard counts here.
    find: () =>
      Array.from(document.querySelectorAll<HTMLElement>('[data-terminal-grid-measure="true"]')).find(
        (element) => !element.closest('[data-component="terminal-drawer"]'),
      ),
    enabled: () => shellMode.value === 'terminals',
    onSize: (next) => {
      const previous = terminalDashboardSize.value;
      if (next.width !== previous.width || next.height !== previous.height) terminalDashboardSize.value = next;
    },
  });
  function observeTerminalDashboard() {
    queueMicrotask(terminalDashboardSizeObserver.sync);
  }
  function updateTerminalDrawerBounds(
    target: HTMLElement,
    rect: Pick<DOMRectReadOnly, 'width' | 'height'> = target.getBoundingClientRect(),
  ) {
    const next = { width: Math.max(1, Math.floor(rect.width)), height: Math.max(1, Math.floor(rect.height)) },
      previous = terminalDrawerBounds.value;
    if (next.width !== previous.width || next.height !== previous.height) terminalDrawerBounds.value = next;
  }
  // The drag owns the drawer size while it runs and applies the final bounds itself on release.
  const terminalDrawerSizeObserver = createTrackedSizeObserver({
    find: () => document.querySelector<HTMLElement>('[data-terminal-drawer-measure="true"] .terminal-drawer__content'),
    enabled: () => terminalDrawerVisible.value,
    paused: () => appRegionResizeDrag?.id === 'app-bottom-drawer',
    onSize: (size, target) => {
      updateTerminalDrawerBounds(target, size);
    },
  });
  function observeTerminalDrawer() {
    queueMicrotask(terminalDrawerSizeObserver.sync);
  }
  const terminalDrawer = createTerminalDrawerController({
    creationFailed: recheckRemoteAccess,
    terminalsLocked: (projectId) => remoteDrawerAccessNotice(projectId)?.detail,
    projects,
    selectedProjectId,
    terminalGroups,
    terminalDrawerVisible,
    terminalDrawerMounted,
    terminalDrawerTransitioning,
    terminalDrawerSelected,
    terminalDrawerChatsByProject,
    terminalDrawerPendingByProject,
    terminalDrawerClosingByProject,
    terminalDashboardLoading,
    terminalDashboardMessage,
    terminalVisibility,
    terminalContextMenu,
    appTabContextMenu,
    error,
    showToast,
    project: () => project(),
    conversationConnectionId,
    driveConnectionsByProject,
    drivePendingByProject,
    aiToolLabel,
    exitMobileTerminalFocus,
    settleTerminalDrawerGeometry,
    observeTerminalDrawer,
    disconnectTerminalDrawerSize: () => {
      terminalDrawerSizeObserver.disconnect();
    },
    refreshTerminalDashboard,
    terminalSession,
    currentDrawerTabIds,
    persistDrawerTabOrder,
    persistTerminalVisibility,
    saveTerminalName,
    activateOpenProject,
    refreshActivatedProject,
    refreshProject,
    refreshCommands,
    setShellMode,
  });
  const {
    focusDrawerTab,
    setTerminalDrawerVisible,
    selectDrawerItem,
    openTerminalInProject,
    openGridAIChat,
    createProjectTerminal,
    createShellCommandTerminal,
    createDrawerAIChat,
    closeDrawerTabIds,
    closeTerminalIds,
    closeDrawerAIChat,
    takeOverHostedSession,
    handBackHostedSession,
  } = terminalDrawer;
  const {
    requestProjectClose,
    confirmProjectClose,
    closeAllProjectResources,
    restoreBorrowedProjectCloseTerminal,
    cancelProjectClose,
  } = createProjectCloseController({
    projects,
    projectRestoreFailures,
    projectCloseDialog,
    terminalGroups,
    terminalDrawerChatsByProject,
    driveConnectionsByProject,
    conversationStates,
    aiToolLabel,
    closeProjectIds,
    remotePlaceholderName: (tabId) => {
      const id = remotePlaceholderProjectId(tabId);
      return id === undefined ? undefined : remoteReconnect.placeholders.value.find((item) => item.id === id)?.name;
    },
  });
  function setShellMode(mode: ProjectTabBarMode) {
    // A dashboard whose feature area is off is ignored, however it was asked for (HS2-3GJZGG).
    if (!shellModeEnabled(mode, statsProjectId.value)) {
      if (shellMode.value !== 'stats') statsProjectId.value = undefined;
      return;
    }
    if (terminalPreviewClickTimer !== undefined) {
      window.clearTimeout(terminalPreviewClickTimer);
      terminalPreviewClickTimer = undefined;
    }
    // One render pass per switch: the mode, its reset state and the dashboard refresh's synchronous
    // loading state land together, not as a render each (HS2-9PDWMK).
    batch(() => {
      if (mode !== 'stats') statsProjectId.value = undefined;
      if (mode !== 'terminals') terminalGridFullscreen.value = false;
      if (mode === 'terminals' && shellMode.value !== 'terminals') {
        terminalRailScreen.value = 'root';
      }
      shellMode.value = mode;
      if (mode === 'terminals' || mode === 'stats')
        for (const current of projects.value)
          if (current.id !== selectedProjectId.value && !Object.hasOwn(ticketRowsByProject.value, current.id))
            void projectTabRefresh.request(current);
      magnifiedTerminalKey.value = undefined;
      terminalContextMenu.value = undefined;
      if (mode === 'terminals') {
        void refreshTerminalDashboard();
        observeTerminalDashboard();
      } else terminalDashboardSizeObserver.disconnect();
    });
  }
  // A view whose feature area is off (the Workers view) falls back to the list (HS2-3GJZGG), once the
  // settings are read (HS2-06BG7M).
  effect(() => {
    const settings = featureSettings.value;
    if (viewModeHidden(viewMode.value, settings)) viewMode.value = 'list';
    if (viewModeHidden(ticketViewMode.value, settings)) ticketViewMode.value = 'list';
  });
  // Turning a dashboard's feature off while it shows returns to the project (HS2-3GJZGG).
  effect(() => {
    const settings = featureSettings.value;
    if (!shellModeEnabled(shellMode.peek(), statsProjectId.peek(), settings))
      queueMicrotask(() => {
        setShellMode('project');
      });
  });
  // Switch the workspace to a list/board/notifications/settings view from anywhere (a keyboard shortcut
  // may fire while a terminal grid or stats overlay is active), so return to the project shell first and
  // mirror the set-view-mode click handler's progressive-render reset + preference persistence (HS2-9SHYWD).
  function switchWorkspaceView(mode: WorkspaceViewMode) {
    setShellMode('project');
    resetProgressiveTicketRendering();
    viewMode.value = mode;
    persistWorkspacePreferences();
    if (mode === 'list' || mode === 'board') void refreshProject({ showLoading: loading.value });
  }
  function selectTerminalRailProject(next: string) {
    if (next === selectedProjectId.value || !projects.value.some((item) => item.id === next)) return;
    const activated = activateOpenProject(next);
    if (!activated) return;
    terminalRailScreen.value = 'root';
    void refreshActivatedProject(activated, false);
  }
  // Switch the active project tab (shared by the desktop project tab click and the mobile project Select —
  // HS2-4C5RM7). `next` is a tab id: a project id, or a restore-failure tab id.
  /** Wakes a project's change stream; set once the change-stream controller exists (HS2-ZTAJ1R). */
  const wakeChangeStreamRef: { current?: (projectId?: string) => void } = {};
  function selectProjectTab(next: string) {
    projectSelectionGeneration += 1;
    // Selecting a tab retries its change stream at once if it is backing off after an outage, so a
    // reconnecting remote tab recovers on click; a live stream ignores the wake (HS2-ZTAJ1R).
    wakeChangeStreamRef.current?.(next);
    exitMobileTerminalFocus();
    const projectStatsActive = shellMode.value === 'stats' && statsProjectId.value !== undefined;
    const keepProjectStats =
      projectStatsActive && next !== selectedProjectId.value && projects.value.some((item) => item.id === next);
    if (!keepProjectStats) setShellMode('project');
    const failure = projectRestoreFailures.value.find((item) => projectRestoreTabId(item.root) === next);
    if (failure) {
      selectedProjectRestoreRoot.value = failure.root;
      saveActiveProjectRoot(localStorage, failure.root);
      return;
    }
    // A remembered remote tab that is not open yet shows its loading or reconnecting panel, and
    // selecting it retries its host at once (HS2-WNK73S).
    const placeholderId = remotePlaceholderProjectId(next);
    if (placeholderId !== undefined) {
      if (!remoteReconnect.placeholders.value.some((item) => item.id === placeholderId)) return;
      selectedProjectRestoreRoot.value = next;
      void remoteReconnect.retryNow(placeholderId);
      return;
    }
    // A still-opening project tab is selectable and shows its opening panel until it registers (HS2-XGSSK1).
    const openingRoot = next.startsWith(PENDING_PROJECT_TAB_PREFIX)
      ? next.slice(PENDING_PROJECT_TAB_PREFIX.length)
      : undefined;
    if (openingRoot !== undefined) {
      if (!projectRestorePendingRoots.value.includes(openingRoot)) return;
      selectedProjectRestoreRoot.value = openingRoot;
      saveActiveProjectRoot(localStorage, openingRoot);
      return;
    }
    selectedProjectRestoreRoot.value = '';
    if (next === selectedProjectId.value) {
      if (projectStatsActive) {
        switchWorkspaceView(orchestrationView.homeViewMode());
        return;
      }
      // Re-selecting the current project from Notifications, Settings or Milestones returns to the ticket view
      // the user last had open (list or columns), like a home affordance (HS2-42T028, HS2-QZZ4JB); in an
      // orchestration project, the view orchestration projects last showed (HS2-BRRSYM).
      if (reselectReturnsHome(viewMode.value)) switchWorkspaceView(orchestrationView.homeViewMode());
      return;
    }
    const activated = activateOpenProject(next);
    if (activated) {
      if (keepProjectStats) statsProjectId.value = activated.project.id;
      void refreshActivatedProject(activated, terminalDrawerVisible.value);
    }
  }
  function minimizeProjectTab(id: string) {
    const order = projects.value.map((item) => item.id),
      result = minimizeProject(order, minimizedProjectIds.value, selectedProjectId.value, id);
    if (result.minimized.length === minimizedProjectIds.value.length) return;
    minimizedProjectIds.value = result.minimized;
    saveMinimizedProjects(localStorage, result.minimized);
    if (shellMode.value !== 'project' || selectedProjectId.value !== id) return;
    if (result.nextSelected) selectProjectTab(result.nextSelected);
    else if (featureOn('workspace-grid')) setShellMode('terminals');
  }
  function restoreMinimizedProject(id: string) {
    if (!minimizedProjectIds.value.includes(id) || !projects.value.some((item) => item.id === id)) return;
    const restored = restoreProject(minimizedProjectIds.value, id);
    minimizedProjectIds.value = restored;
    saveMinimizedProjects(localStorage, restored);
    selectProjectTab(id);
    // The restore trigger disappears after the final restore. Put keyboard focus on the restored
    // project's live control after Kerf has rendered the new tab or phone choice (HS2-4Q9DVS).
    queueMicrotask(() => {
      const tab = [...document.querySelectorAll<HTMLElement>('[data-tab-kind="project"]')].find(
        (item) => item.dataset.projectId === id,
      );
      (
        tab?.querySelector<HTMLElement>('[data-action="select-project-tab"]') ??
        document.querySelector<HTMLElement>('kui-select[name="mobile-project"] button')
      )?.focus();
    });
  }
  effect(() => {
    if (initialProjectRestorePending.value || shellMode.value !== 'project') return;
    const selected = selectedProjectId.value,
      hidden = minimizedProjectIds.value,
      visible = visibleProjectIds(
        projects.value.map((item) => item.id),
        hidden,
      );
    if (!selected || !hidden.includes(selected)) return;
    const [firstVisible] = visible;
    if (firstVisible)
      queueMicrotask(() => {
        if (minimizedProjectIds.peek().includes(selectedProjectId.peek())) selectProjectTab(firstVisible);
      });
    else if (featureOn('workspace-grid'))
      queueMicrotask(() => {
        if (shellMode.peek() === 'project' && minimizedProjectIds.peek().includes(selectedProjectId.peek()))
          setShellMode('terminals');
      });
  });
  const status = (value?: string): TicketStatus =>
    ['not_started', 'started', 'completed', 'verified', 'backlog', 'archive', 'deleted'].includes(value ?? '')
      ? (value as TicketStatus)
      : 'not_started';
  const priority = (value?: string): TicketPriority => priorityFromWire(value);
  const appRegionSize = (id: AppRegionId) =>
    id === 'app-left-rail'
      ? sidebarSize.value
      : id === 'app-right-rail'
        ? inspectorSize.value
        : terminalDrawerMaximized.value
          ? terminalDrawerMax.value
          : Math.max(terminalDrawerMin.value, Math.min(terminalDrawerSize.value, terminalDrawerMax.value));
  function setAppRegionSize(id: AppRegionId, size: number) {
    if (id === 'app-bottom-drawer') {
      const next = Math.min(
        terminalDrawerMax.value,
        Math.max(terminalDrawerMin.value, normalizeAppRegionSize(id, size)),
      );
      if (terminalDrawerMaximized.value && next === terminalDrawerMax.value) return;
      terminalDrawerMaximized.value = false;
      terminalDrawerSize.value = saveAppRegionSize(localStorage, id, next);
      return;
    }
    const next = saveAppRegionSize(localStorage, id, size);
    if (id === 'app-left-rail') sidebarSize.value = next;
    else inspectorSize.value = next;
  }
  function activeWorkspaceSort() {
    return workspaceSorts.value[sortableWorkspaceView(viewMode.value)];
  }
  // HS2-BRRSYM: a ticket view chosen in an orchestration project is remembered for orchestration projects
  // (by the Orchestration view controller), not as the software projects' ticket view. Only a change of
  // view counts, not a project switch that leaves the previous project's view showing.
  let viewingOrchestrationProject = () => false,
    seenViewMode: WorkspaceViewMode | undefined;
  effect(() => {
    const mode = viewMode.value;
    if (mode === seenViewMode) return;
    seenViewMode = mode;
    if ((mode === 'list' || mode === 'board' || mode === 'workers') && !viewingOrchestrationProject())
      ticketViewMode.value = mode;
  });
  function persistWorkspacePreferences() {
    saveWorkspacePreferences(localStorage, {
      viewMode: viewMode.value,
      ticketViewMode: ticketViewMode.value,
      orchestrationViewMode: orchestrationViewMode.value,
      sorts: workspaceSorts.value,
      sidebarVisible: sidebarVisible.value,
      inspectorVisible: inspectorVisible.value,
      commandGroupExpanded: commandGroupExpanded.value,
      commandGroupsCollapsed: commandGroupsCollapsed.value,
    });
  }
  function draftScope(kind: 'composer' | 'not-working', projectId = selectedProjectId.value) {
    return `${kind}:${projectId}`;
  }
  function persistProjectSessionNow() {
    // The saved session holds the typed text, including composer text still waiting for a typing
    // pause (HS2-458QGG); this also lands it in the old project before a project switch resets it.
    flushDraftInputs();
    if (initialProjectRestorePending.value) return;
    if (selectedProjectRestoreRoot.value) {
      saveActiveProjectRoot(
        localStorage,
        remotePlaceholderProjectId(selectedProjectRestoreRoot.value) ?? selectedProjectRestoreRoot.value,
      );
      return;
    }
    const current = project();
    if (!current) return;
    const feedbackNote = selectedTicket.value?.notes.find(
      (note) =>
        note.id === readerEditingNoteId.value && (note.kind === 'feedback_needed' || note.kind === 'feedback_draft'),
    );
    saveActiveProjectRoot(localStorage, current.root);
    retryUnsavedDraftFiles();
    const snapshot = {
      selectedView: selectedView.value,
      selectedTicketKeys: [...selectedTicketKeys.value],
      searchOpen: searchOpen.value,
      searchQuery: searchQuery.value,
      inspectorTab: inspectorTab.value,
      readerTab: readerTab.value,
      composer: {
        open: composerRestoreIntent.persistedOpen(
          current.id,
          projectActivationGeneration,
          attachmentEpochs().composer,
          composerExpanded.value,
        ),
        title: composerTitle.value,
        details: composerDetails.value,
        category: composerCategory.value,
        upNext: composerUpNext.value,
        priority: composerPriority.value,
        milestone: composerMilestone.value || undefined,
        backlog: composerBacklog.value,
        attachments: [
          ...composerAttachments.value.map(({ id, name }) => ({ id, name })),
          ...composerUnrestoredAttachments.value,
        ],
      },
      composingNote: composingNote.value,
      newNoteDraft: newNoteDraft.value,
      feedbackReplies: readerInlineFeedbackReplies.value,
      feedbackSelections: readerFeedbackChoiceSelections.value,
      feedbackNoteId: feedbackNote?.id,
      feedbackDraft: feedbackNote ? readerNoteDraft.value : '',
      notWorking: notWorkingTarget.value.slug
        ? {
            ticketId: notWorkingTarget.value.ticketId,
            slug: notWorkingTarget.value.slug,
            connectionId: notWorkingTarget.value.connectionId,
            mode: notWorkingTarget.value.mode,
            note: notWorkingNote.value,
            attachments: [
              ...notWorkingFiles.value.map(({ id, name }) => ({ id, name })),
              ...notWorkingUnrestoredFiles.value,
            ],
          }
        : undefined,
    };
    // Explicit pagehide/activation saves preserve current draft metadata while GET is held,
    // without replacing other session fields that have not hydrated yet (HS2-791W19).
    const previous = restoringProjectSession ? loadProjectWorkspaceSession(localStorage, current.id) : undefined;
    saveProjectWorkspaceSession(
      localStorage,
      current.id,
      previous
        ? {
            ...previous,
            composer: snapshot.composer,
            notWorking: snapshot.notWorking,
          }
        : snapshot,
    );
  }
  /** Background retry changes the recovery owner's reactive state (HS2-791W19). */
  function retryUnsavedDraftFiles() {
    void draftFiles.retry();
  }
  function cacheActiveProjectProjection() {
    const id = selectedProjectId.value;
    if (!id || !projects.value.some((item) => item.id === id)) return;
    // Leaving a cold project before its first load finished must not cache its empty placeholder as
    // a warm projection: the next activation would paint "No tickets" instead of loading (HS2-AZZ9TF).
    if (loading.value && !Object.hasOwn(ticketRowsByProject.value, id)) return;
    ticketRowsByProject.value = { ...ticketRowsByProject.value, [id]: tickets.value };
    ticketCursorsByProject.value = {
      ...ticketCursorsByProject.value,
      [id]: { cursor: ticketNextCursor.value, query: ticketPageQuery.value },
    };
    boardPagesByProject.value = { ...boardPagesByProject.value, [id]: boardColumnPages.value };
    projectProjectionById.value = {
      ...projectProjectionById.value,
      [id]: {
        corruptTickets: corruptTickets.value,
        repository: repository.value,
        repositoryError: repositoryError.value,
        commandDefinitions: commandDefinitions.value,
        commandRuns: commandRuns.value,
        searchMatchKeys: searchMatchKeys.value,
      },
    };
  }
  function activateOpenProject(next: string): { project: Project; generation: number; cached: boolean } | undefined {
    const nextProject = projects.value.find((item) => item.id === next);
    if (!nextProject) return;
    // Save or keep the outgoing ticket's open edit while its project and ticket are still active
    // (HS2-6DN83Q).
    if (next !== selectedProjectId.value)
      void leaveProjectTicketEdits({
        flushSelectedTicketEdits,
        captureTicketDraftRecovery,
        cancelTicketDrafts,
        report: (reason) => {
          console.warn('Could not keep a recovery copy of the open ticket edit.', reason);
        },
      });
    const finishTiming = beginInteractionTiming('project-change', { project: next });
    // Each reset, restore and clock write below would otherwise render the whole app on its own; one
    // batch paints a warm switch in a single pass within the 100 ms interaction budget (HS2-1FTH54).
    const activation = batch(() => {
      if (next !== selectedProjectId.value) parkProjectViewports(selectedProjectId.value);
      projectTabRefresh.activate(next);
      // Publish any typing still held by the old project's search projection before saving its session.
      flushWorkspaceSearch();
      // Retire an older restore before parking this surface. Its seeded references remain saveable
      // even while a GET is held, and its later continuation cannot publish into the next project.
      projectSessionRestoreRun += 1;
      restoringProjectSession = false;
      projectSessionDirtyDuringRestore = false;
      persistProjectSessionNow();
      cacheActiveProjectProjection();
      resetTicketComposer(false);
      closeNotWorking(false);
      resetProgressiveTicketRendering();
      resetBoardColumnPages();
      const rows = entryOf(ticketRowsByProject.value, next),
        cached = rows !== undefined,
        projection = entryOf(projectProjectionById.value, next),
        stored = loadProjectWorkspaceSession(localStorage, next),
        generation = ++projectActivationGeneration,
        // A saved selection restores by key; a session saved before keys restores an unambiguous slug (HS2-0SB96H).
        selection = restoreTicketSelection(rows ?? [], stored?.selectedTicketKeys ?? []),
        drawerActivation = terminalDrawerActivation(localStorage, next);
      // Resetting the old surface scheduled persistence. Keep this parked open intent while the
      // new activation refreshes, rather than saving its temporary closed placeholder (HS2-40JX5Q).
      composerRestoreIntent.capture(next, generation, attachmentEpochs().composer, stored?.composer.open);
      batch(() => {
        selectedProjectRestoreRoot.value = '';
        selectedProjectId.value = drawerActivation.projectId;
        // Keep saved references present before refresh/GET completes (HS2-791W19). Opening or
        // leaving this project during restore must not replace them with an empty draft.
        if (stored) {
          composerTitle.value = stored.composer.title;
          composerDetails.value = stored.composer.details;
          composerCategory.value = stored.composer.category;
          composerUpNext.value = stored.composer.upNext;
          composerPriority.value = stored.composer.priority;
          composerMilestone.value = stored.composer.milestone ?? '';
          composerBacklog.value = stored.composer.backlog;
          composerUnrestoredAttachments.value = [...stored.composer.attachments];
          if (stored.notWorking) {
            notWorkingTarget.value = {
              projectId: next,
              apiPath: nextProject.apiPath,
              ticketId: stored.notWorking.ticketId,
              slug: stored.notWorking.slug,
              connectionId: stored.notWorking.connectionId,
              mode: stored.notWorking.mode ?? 'not-working',
            };
            notWorkingNote.value = stored.notWorking.note;
            notWorkingUnrestoredFiles.value = [...stored.notWorking.attachments];
          }
        }
        terminalDrawerSelected.value = drawerActivation.selectedId;
        tickets.value = rows ?? [];
        const position = ticketCursorsByProject.value[next];
        ticketNextCursor.value = position?.cursor;
        // Without the issuing query the cached cursor is unusable; an empty query also forces the next view
        // refresh to reload page one instead of trusting a query it never fetched (HS2-38MPMC).
        ticketPageQuery.value = position?.query ?? {};
        boardColumnPages.value = boardPagesByProject.value[next] ?? {};
        ticketCollectionState.value = undefined;
        corruptTickets.value = projection?.corruptTickets ?? [];
        repository.value = projection?.repository ?? null;
        repositoryError.value = projection?.repositoryError ?? '';
        commandDefinitions.value = projection?.commandDefinitions ?? [];
        commandRuns.value = projection?.commandRuns ?? [];
        commandSettingsEditingId.value = undefined;
        selectedView.value =
          stored?.selectedView === 'errors' && !projection?.corruptTickets.length
            ? 'all'
            : (stored?.selectedView ?? 'all');
        searchOpen.value = stored?.searchOpen ?? false;
        searchQuery.value = stored?.searchQuery ?? '';
        // The editor is shared across projects; restore it in the same frame as the project state.
        // Waiting for refreshActivatedProject leaves the previous project's text visible in the new one.
        replaceTicketSearch(workspaceSearchModel, stored?.searchQuery ?? '');
        searchMatchKeys.value = projection?.searchMatchKeys;
        selectedCorruptKey.value = undefined;
        selectedTicket.value = null;
        selectedTicketKeys.value = selection;
        activationTicketSelection = selection;
        activationSectionTabs = { inspector: inspectorTab.value, reader: readerTab.value, view: selectedView.value };
        ticketSelectionAnchor = selection[0];
        error.value = '';
        refreshError.value = '';
        loading.value = !cached;
      });
      markProjectWarm(next);
      aiConfigurationController.restoreAiConfiguration(nextProject);
      scheduleClaimLeaseExpiry();
      saveActiveProjectRoot(localStorage, nextProject.root);
      return { project: nextProject, generation, cached };
    });
    finishTiming();
    return activation;
  }
  /** Mark a project most recently used and drop the resident projection of any LRU-evicted project. */
  function markProjectWarm(id: string) {
    const evicted = warmProjects.touch(id).filter((item) => item !== selectedProjectId.value);
    if (!evicted.length) return;
    const drop = new Set(evicted);
    const keep = <Value,>(record: Record<string, Value>) =>
      Object.fromEntries(Object.entries(record).filter(([key]) => !drop.has(key)));
    batch(() => {
      ticketRowsByProject.value = keep(ticketRowsByProject.value);
      ticketCursorsByProject.value = keep(ticketCursorsByProject.value);
      boardPagesByProject.value = keep(boardPagesByProject.value);
      projectProjectionById.value = keep(projectProjectionById.value);
    });
    for (const item of evicted) aiConfigurationController.forgetAiConfiguration(item);
  }
  /** Whether the all-project terminal dashboard snapshot already holds this project's group. */
  function terminalGroupLoaded(projectId: string) {
    return terminalGroups.value.some((group) => group.projectId === projectId);
  }
  async function refreshActivatedProject(
    activation: { project: Project; generation: number; cached: boolean },
    includeTerminals: boolean,
  ) {
    const { project: current, generation, cached } = activation;
    if (cached) {
      await afterBrowserPaint();
      if (generation !== projectActivationGeneration || project()?.id !== current.id) return;
    }
    const firstActivation = projectsPendingActivation.has(current.id);
    if (firstActivation) presentOpenedProjectSetup(current);
    // Settings projections are single-project signals, so they are always reloaded for the new project;
    // outside the Settings view that reload is invisible background work and must not flash the busy UI.
    const category = settingsCategory(),
      settingsQuiet = cached && viewMode.value !== 'settings',
      settingsRefresh =
        category === 'guidance'
          ? Promise.all([
              refreshGuidance(current, settingsQuiet),
              settingScopes.refresh(current.id, GUIDANCE_SCOPED_KEYS, settingsQuiet),
            ])
          : category === 'sources'
            ? refreshProviderConnections(current, settingsQuiet)
            : category === 'terminals'
              ? Promise.all([
                  refreshTerminalSettings(current, settingsQuiet),
                  settingScopes.refresh(current.id, TERMINALS_SCOPED_KEYS, settingsQuiet),
                ])
              : category === 'permissions'
                ? settingScopes.refresh(current.id, PERMISSIONS_SCOPED_KEYS, settingsQuiet)
                : category === 'lifecycle'
                  ? Promise.all([
                      refreshTrashSettings(current, settingsQuiet),
                      settingScopes.refresh(current.id, [TRASH_CLEANUP_DAYS_KEY], settingsQuiet),
                    ])
                  : category === 'automation'
                    ? Promise.all([
                        refreshTicketCreationSettings(current, settingsQuiet),
                        settingScopes.refresh(current.id, AUTOMATION_SCOPED_KEYS, settingsQuiet),
                        automationRules.refresh(current),
                        automationBuiltIns.refresh(current),
                      ])
                    : category === 'project-general'
                      ? Promise.all([
                          projectTimeZoneSettings.refresh(current.id, settingsQuiet),
                          settingScopes.refresh(current.id, PROJECT_GENERAL_SCOPED_KEYS, settingsQuiet),
                        ])
                      : category === 'groups'
                        ? ticketGroupSettings.refresh(current)
                        : category === 'ticket-guidance'
                          ? ticketGuidance.refresh(current.id, settingsQuiet)
                          : category === 'claim-backends'
                            ? claimBackends.refresh(current)
                            : category === 'remote-change'
                              ? remoteChange.refresh(current)
                              : Promise.resolve(),
      // A warm project restores its cached AI tool inventory at activation; only a cold project (or the
      // open AI settings page, which wants an authoritative answer) loads it here (HS2-AZZ9TF).
      aiRefresh =
        (category === 'ai' && viewMode.value === 'settings') ||
        !aiConfigurationController.restoreAiConfiguration(current)
          ? refreshAiConfiguration(current)
          : Promise.resolve(),
      // A cached activation revalidates silently: the rows are already painted and kept current by the
      // project's live change stream, so the switch must not show loading or the busy indicator.
      quiet = cached;
    // AI discovery is independent of the parked project session. Keep its bounded, project-owned
    // refresh running while ticket and session restoration proceeds (HS2-3VR31Y).
    void aiRefresh;
    await Promise.all([
      refreshProject({ showLoading: !cached, quiet, refreshRepository: true }),
      refreshCommands(current, quiet),
      refreshCustomViews(current, quiet),
      settingsRefresh,
      ...(firstActivation ? [refreshDriveConnections(current, true, quiet)] : []),
      // The terminal dashboard snapshot spans every open project; switching tabs only needs a load when
      // this project's group has never been loaded (terminal creation/close refresh it explicitly).
      ...(includeTerminals && !terminalGroupLoaded(current.id) ? [refreshTerminalDashboard()] : []),
    ]);
    if (generation !== projectActivationGeneration || project()?.id !== current.id) return;
    await restoreProjectSession(current, generation);
    const restored = customViewFor(selectedView.value, current.id);
    if (restored) restoreCustomView(restored);
    else if (customTicketViewKey(selectedView.value)) selectedView.value = 'all';
    if (includeTerminals) observeTerminalDrawer();
  }
  function scheduleProjectSessionPersistence() {
    if (restoringProjectSession) {
      projectSessionDirtyDuringRestore = true;
      return;
    }
    projectSessionInteractionVersion += 1;
    if (projectSessionTimer !== undefined) window.clearTimeout(projectSessionTimer);
    projectSessionTimer = window.setTimeout(() => {
      projectSessionTimer = undefined;
      persistProjectSessionNow();
    }, 700);
  }
  let previousSearchOpen = searchOpen.value;
  effect(() => {
    const next = searchOpen.value;
    if (next === previousSearchOpen) return;
    previousSearchOpen = next;
    if (!next) searchHelpOpen.value = false;
    scheduleProjectSessionPersistence();
  });
  async function restoreProjectSession(current: Project, generation = projectActivationGeneration) {
    const stored = loadProjectWorkspaceSession(localStorage, current.id),
      active = () => generation === projectActivationGeneration && project()?.id === current.id;
    // A project's restored search starts in its own view, never in another project's All Tickets.
    if (active()) searchAllTickets.value = false;
    if (!stored || !active()) return;
    const run = ++projectSessionRestoreRun,
      epochs = attachmentEpochs(),
      canRestoreComposer = composerRestoreIntent.canRestore(current.id, generation, epochs.composer),
      originalReportTarget = notWorkingTarget.value,
      sameReport = () => notWorkingTarget.value === originalReportTarget && !notWorkingSubmitting.value,
      restoreComposerOpen =
        canRestoreComposer &&
        stored.composer.open &&
        initialProjectRestoreComplete &&
        !ticketSourceSetupProject.value &&
        !hs1MigrationProject.value;
    restoringProjectSession = true;
    try {
      // If the user opened the new-ticket composer during this activation's async refresh window, leave it
      // alone — a delayed session restore must not close a composer the user just opened (HS2-T1F2VT).
      const composerOpenedByUser = composerExpanded.value;
      // A section tab or ticket view the user chose during the activation's async refresh window wins
      // over the parked session; resetting it left the clicked tab focused but unselected (HS2-KBM5QK),
      // and reverted a view switch to Queue under load (HS2-123CV9).
      const tabs = restoreSectionTabs(
        activationSectionTabs,
        { inspector: inspectorTab.value, reader: readerTab.value, view: selectedView.value },
        {
          inspector: stored.inspectorTab,
          reader: stored.readerTab,
          view: stored.selectedView === 'errors' && !corruptTickets.value.length ? 'all' : stored.selectedView,
        },
      );
      activationSectionTabs = tabs.applied;
      selectedView.value = tabs.show.view;
      // Search was restored during activation; a delayed network refresh must not undo a new edit.
      searchMatchKeys.value = undefined;
      inspectorTab.value = tabs.show.inspector;
      readerTab.value = tabs.show.reader;
      if (!composerOpenedByUser && canRestoreComposer) {
        composerExpanded.value = false;
        composerTitle.value = stored.composer.title;
        composerDetails.value = stored.composer.details;
        composerCategory.value = stored.composer.category;
        composerUpNext.value = stored.composer.upNext;
        composerPriority.value = stored.composer.priority;
        composerMilestone.value = stored.composer.milestone ?? '';
        composerBacklog.value = stored.composer.backlog;
      }
      const previousFiles = composerAttachments.value,
        previousUnrestored = composerUnrestoredAttachments.value,
        refs =
          composerOpenedByUser || !canRestoreComposer
            ? [...previousFiles, ...previousUnrestored]
            : stored.composer.attachments,
        restored = await draftFiles.restore(draftScope('composer', current.id), refs);
      if (!active() || run !== projectSessionRestoreRun) return;
      if (
        attachmentEpochs().composer === epochs.composer &&
        composerAttachments.value === previousFiles &&
        composerUnrestoredAttachments.value === previousUnrestored
      ) {
        composerAttachments.value = restored.files;
        composerUnrestoredAttachments.value = restored.unrestored;
        if (!composerOpenedByUser && restoreComposerOpen) {
          composerExpanded.value = true;
          requestAnimationFrame(() =>
            requestAnimationFrame(() => {
              if (
                !active() ||
                run !== projectSessionRestoreRun ||
                attachmentEpochs().composer !== epochs.composer ||
                !composerExpanded.value
              )
                return;
              showQuickTicketComposer(document);
              focusQuickTicketComposerTitle(document);
            }),
          );
        }
      }
      // A ticket the user selected during this activation's async refresh window wins over the parked
      // session, like the composer above (HS2-VDJJEY); its stored per-ticket drafts belong elsewhere.
      const userSelected = !selectionRestorable(activationTicketSelection, selectedTicketKeys.value);
      const selection = userSelected
        ? selectedTicketKeys.value
        : restoreTicketSelection(tickets.value, stored.selectedTicketKeys);
      if (!userSelected) {
        selectedTicketKeys.value = selection;
        activationTicketSelection = selection;
        ticketSelectionAnchor = selection[0];
      }
      if (!userSelected && selection.length === 1) {
        const row = tickets.value.find((ticket) => ticket.qualified_id === selection[0]);
        if (row) {
          const full = (await new Api(current.apiPath).checkoutTicket(current.id, row.qualified_id)).ticket;
          if (!active()) return;
          presentTicket(full);
        }
      }
      if (!userSelected) {
        composingNote.value = selection.length === 1 && stored.composingNote;
        newNoteDraft.value = composingNote.value ? stored.newNoteDraft : '';
        readerInlineFeedbackReplies.value = selection.length === 1 ? stored.feedbackReplies : {};
        readerFeedbackChoiceSelections.value = selection.length === 1 ? stored.feedbackSelections : {};
        const feedbackNote = selectedTicket.value?.notes.find(
          (note) =>
            note.id === stored.feedbackNoteId && (note.kind === 'feedback_needed' || note.kind === 'feedback_draft'),
        );
        readerEditingNoteId.value = feedbackNote?.id;
        readerNoteDraft.value = feedbackNote ? stored.feedbackDraft : '';
      }
      if (
        stored.notWorking &&
        attachmentEpochs().notWorking === epochs.notWorking &&
        sameReport() &&
        (!originalReportTarget.slug ||
          (originalReportTarget.ticketId === stored.notWorking.ticketId &&
            originalReportTarget.connectionId === stored.notWorking.connectionId &&
            originalReportTarget.mode === (stored.notWorking.mode ?? 'not-working')))
      ) {
        const row = tickets.value.find((ticket) => ticket.id === stored.notWorking!.ticketId);
        if (row) {
          const previousFiles = notWorkingFiles.value,
            previousUnrestored = notWorkingUnrestoredFiles.value;
          const restored = await draftFiles.restore(
            draftScope('not-working', current.id),
            originalReportTarget.slug ? [...previousFiles, ...previousUnrestored] : stored.notWorking.attachments,
          );
          if (
            !active() ||
            run !== projectSessionRestoreRun ||
            attachmentEpochs().notWorking !== epochs.notWorking ||
            !sameReport() ||
            notWorkingFiles.value !== previousFiles ||
            notWorkingUnrestoredFiles.value !== previousUnrestored
          )
            return;
          if (!originalReportTarget.slug) {
            notWorkingTarget.value = {
              projectId: current.id,
              apiPath: current.apiPath,
              ticketId: row.id,
              slug: row.slug,
              connectionId: row.connection_id,
              mode: stored.notWorking.mode ?? 'not-working',
            };
            notWorkingNote.value = stored.notWorking.note;
          }
          notWorkingFiles.value = restored.files;
          notWorkingUnrestoredFiles.value = restored.unrestored;
        }
      }
      if (searchQuery.value.trim()) void refreshTicketSearch();
    } finally {
      if (run === projectSessionRestoreRun) {
        composerRestoreIntent.finish(current.id, generation);
        restoringProjectSession = false;
        const dirty = projectSessionDirtyDuringRestore;
        projectSessionDirtyDuringRestore = false;
        if (
          dirty ||
          attachmentEpochs().composer !== epochs.composer ||
          attachmentEpochs().notWorking !== epochs.notWorking
        )
          scheduleProjectSessionPersistence();
      }
    }
  }
  // Mobile single-column layout (HS2-ZK51WP). Below the desktop size floor the sidebar and inspector
  // overlay the single main column instead of taking horizontal space. Each rail's `collapsed` signal
  // is the one state the Workbench renders and `wireWorkbench` drives (HS2-Y1B1Y1): on a phone both
  // start collapsed and Kerf keeps the overlays exclusive, closes them on Escape or an outside press,
  // traps Tab inside the open one, and returns focus to its opener; the persisted desktop
  // sidebar/inspector preferences are untouched by that ephemeral state and come back with the
  // side-by-side layout.
  // A touch-first device (coarse primary pointer) gets terminal Copy/Paste even at desktop widths, where
  // xterm offers no touch selection or Paste callout (HS2-5DHHPV). A trackpad-equipped tablet reports a
  // fine pointer and keeps the plain desktop chrome.
  const coarsePointerQuery = window.matchMedia('(pointer: coarse)'),
    coarsePointer = signal(coarsePointerQuery.matches);
  coarsePointerQuery.addEventListener('change', (event) => {
    coarsePointer.value = event.matches;
  });
  const viewportMobile = signal(isMobileViewport(window.innerWidth)),
    // Decided by projectTabActionFit from Kerf's fit report: the project tabs overflow the strip (HS2-RNR35H).
    projectTabActionCompact = signal(false),
    // Decided by the same fit report: the Global Dashboards buttons fold into one menu first (HS2-B0RJBY).
    projectDashboardsFolded = signal(false),
    sidebarCollapsed = signal(viewportMobile.value || !sidebarVisible.value),
    inspectorCollapsed = signal(viewportMobile.value || !inspectorVisible.value),
    // A breakpoint crossing changes the rails instantly, as Kerf's own responsive overlays do (HS2-WKFVZ7).
    breakpointRailMotion = createBreakpointRailMotion((callback) => requestAnimationFrame(callback));
  /**
   * Whether the phone's right-rail surface has content of its own worth a pushed view (HS2-AZTESX
   * decision 8): an orchestration overview or card, the orchestration settings project, a machine, or an
   * unreadable ticket. The empty notification inspector, the unavailable-project placeholder, the
   * Workspace Grid ticket rail, and Stats push nothing; a ticket pushes its reader instead.
   */
  function phoneInspectorSurface(): boolean {
    if (shellMode.value === 'systems') return true;
    if (shellMode.value !== 'project') return false;
    const current = project();
    if (!current) return false;
    switch (viewMode.value) {
      case 'orchestration': {
        const timeline = orchestrationView.timeline.value;
        return timeline !== undefined && timeline.phase !== 'no_projects';
      }
      case 'settings':
        return settingsCategory() === 'milestones'
          ? milestoneWorkspace.selectedMilestone(current.id) !== undefined
          : orchestrationSurfaceRef.current?.inspector(current) !== undefined;
      case 'list':
      case 'board':
      case 'workers':
        return selectedCorruptKey.value !== undefined || selectedJob.value !== undefined;
      case 'notifications':
        return false;
      default:
        return viewMode.value satisfies never;
    }
  }
  /** The phone navigation stack's pushed views, derived from the reader and rail state (HS2-AZTESX). */
  const phoneEntries = computed(() =>
    phoneNavigationEntries({
      mobile: viewportMobile.value,
      inspectorPushed: !inspectorCollapsed.value && phoneInspectorSurface(),
      workspaceReaderOpen: shellMode.value === 'project' && readerOpen.value,
      singleSelection: selectedTicketKeys.value.length === 1,
      linkedFrameIds: linkedReaderStack.value.filter((frame) => frame.open).map((frame) => frame.id),
      pendingReaderSlug: pendingTicketReader.value?.slug,
    }),
  );
  /**
   * The orchestrator permission requests still waiting, each with its operation and project. The inbox is
   * not a signal; its revision is what changes when a request arrives or is answered. HS2-NY0MRJ: Run
   * Validation recovers from it after a reload; HS2-BPTQ5X: so does a drawer hand-back.
   */
  function pendingOrchestratorAsks() {
    trackReactiveRead(permissionRevision.value);
    return pendingPermissions().flatMap((item) =>
      item.orchestrator
        ? [
            {
              request_id: item.orchestrator.request_id,
              operation_id: item.orchestrator.operation_id,
              owner_checkout_id: item.orchestrator.owner_checkout_id,
            },
          ]
        : [],
    );
  }
  // HS2-BPTQ5X: a drawer hand-back waiting on its permission request finishes once that is answered.
  effect(() => {
    const asks = pendingOrchestratorAsks();
    trackReactiveRead(terminalGroups.value);
    queueMicrotask(() => {
      terminalDrawer.continueHandBacks(asks);
    });
  });
  // HS2-J89JC7: the Orchestration view's timeline stream, selection, kick-off and run controls.
  // HS2-MA5VQA, HS2-PYP3P1: the channels are created further down; the Orchestration view and the
  // target lines ask only once a project opens or shows. The ref is declared before the Workers stream.
  const orchestrationView = createOrchestrationViewController({
    project,
    timelineChannel: (current) => realtimeChannelsRef.current?.get(current.apiPath, 'tickets'),
    viewMode,
    fallbackViewMode: () => ticketViewMode.value,
    orchestrationViewMode,
    mobile: () => viewportMobile.value,
    confirm: confirmation.request,
    showToast,
    openTicket: openTicketLinkMatch,
    showPermissionRequest,
    pendingOrchestratorRequests: pendingOrchestratorAsks,
    // HS2-W27N1D: the project's type decides the tab; Choose Projects… opens its settings category.
    // Unknown until Settings read the type, so the view's own declaration read decides meanwhile.
    orchestrationProject: (id) => orchestrationSurfaceRef.current?.knownOrchestrationProject(id),
    openOrchestrationSettings: () => {
      selectedSettingsCategory.value = 'orchestration';
      viewMode.value = 'settings';
      persistWorkspacePreferences();
    },
    persistWorkspacePreferences,
    personId: () => orchestrationPersonId(localStorage),
    // HS2-FA8G9J: Show Planner opens the planning session's tab as Settings › Orchestration's Show does.
    showTerminal: (projectId, terminalId) => {
      const key = `${projectId}:${terminalId}`;
      if (!terminalSession(key)) return false;
      openTerminalInProject(key);
      return true;
    },
    // HS2-DYSNC1: a Drive override is explicit. Otherwise the planner host chooses
    // from its project defaults and backups.
    planner: createServerPlanner({
      useDefaults: (current) => usesDefaultDrive(driveOverridesByProject.value[current.id]),
      choice: (current) => {
        const selection = effectiveDriveSelection(current.id);
        return aiTools.value.some((tool) => tool.id === selection.tool)
          ? { tool: selection.tool, model: selection.model, effort: selection.effort }
          : undefined;
      },
      installed: () => aiTools.value.length > 0,
      client: (current) => new Api(current.apiPath),
      personId: () => orchestrationPersonId(localStorage),
    }),
  });
  viewingOrchestrationProject = () => orchestrationView.isOrchestrationProject(selectedProjectId.peek());
  // HS2-S3FKJ7: a target project's List and Columns show the orchestration line of the tickets an
  // orchestration project on this machine plans, also when the project is a remote tab (HS2-3D8D6V).
  // HS2-PYP3P1: the channels are created further down; the lines follow them only once a project shows.
  const orchestrationTargetLines = createOrchestrationTargetLines({
    shown: computed(() =>
      shellMode.value === 'project' && (viewMode.value === 'list' || viewMode.value === 'board')
        ? project()
        : undefined,
    ),
    // HS2-3D8D6V: a remote project's tab asks this machine's server, through an open local project.
    halves: (current) => targetLinesHalvesFor(current, projects.peek(), (apiPath) => new Api(apiPath)),
    channel: (apiPath) => realtimeChannelsRef.current?.get(apiPath, 'tickets'),
  });
  /**
   * HS2-DBQSWB: open one orchestrator permission request where every request is answered, the
   * project's Pending notifications, and move focus to its card. A request this browser has not
   * read yet is read first; one already answered leaves Pending showing and says so.
   */
  async function showPermissionRequest(requestId: string) {
    const current = project();
    if (!current) return;
    const find = () =>
      projectPendingPermissions(current.id).find((item) => item.orchestrator?.request_id === requestId);
    let item = find();
    if (!item) {
      await refreshPermissions(current.id);
      item = find();
    }
    if (project()?.id !== current.id) return;
    targetedPermission.value = item?.key;
    notificationView.value = 'pending';
    viewMode.value = 'notifications';
    // A phone shows the inspector as a sheet over the view; Pending is what the person asked for.
    if (viewportMobile.value) setInspectorVisible(false);
    persistWorkspacePreferences();
    if (!item) {
      showToast('That permission request was already answered.');
      return;
    }
    const key = item.key;
    requestAnimationFrame(() => {
      const card = [...document.querySelectorAll<HTMLElement>('[data-component="permission-request-card"]')].find(
        (candidate) => candidate.dataset.requestKey === key && candidate.dataset.presentation === 'list',
      );
      card?.focus({ preventScroll: true });
      card?.scrollIntoView({ block: 'center' });
    });
  }
  function setInspectorVisible(visible: boolean) {
    inspectorCollapsed.value = !visible;
    if (viewportMobile.value) return;
    inspectorVisible.value = visible;
    persistWorkspacePreferences();
  }
  function setSidebarVisible(visible: boolean) {
    sidebarCollapsed.value = !visible;
    if (viewportMobile.value) return;
    sidebarVisible.value = visible;
    persistWorkspacePreferences();
  }
  /** Show a ticket the user tapped or just created: a phone pushes its reader onto the navigation stack
   * (HS2-AZTESX, formerly the inspector overlay of HS2-N7RPFP and HS2-QFW2A7); larger layouts keep the
   * inspector the user chose. Reports whether the reader was pushed. */
  function revealInspectorOverlay(trigger?: HTMLElement) {
    return pushPhoneTicket(trigger);
  }
  // HS2-SQCBFK: the same reader frame mounts a new native popover when changing presentations.
  function carryOpenChangeEvidence(mobile: boolean) {
    const frameId = changeEvidenceReader.peek();
    if (!frameId) return;
    const previous = readerSurface(frameId)?.querySelector('#change-evidence-dialog:popover-open');
    if (!previous) return;
    const projectId = selectedProjectId.peek();
    const ticketId = selectedTicket.peek()?.qualified_id;
    requestAnimationFrame(() => {
      if (
        viewportMobile.peek() !== mobile ||
        changeEvidenceReader.peek() !== frameId ||
        selectedProjectId.peek() !== projectId ||
        selectedTicket.peek()?.qualified_id !== ticketId
      )
        return;
      const owner = readerSurface(frameId);
      const next = owner?.querySelector<HTMLElement>('#change-evidence-dialog');
      if (owner?.dataset.readerActive === 'true' && next && next !== previous) next.showPopover();
    });
  }
  window.addEventListener('resize', () => {
    const mobile = isMobileViewport(window.innerWidth);
    if (mobile !== viewportMobile.value) {
      carryOpenChangeEvidence(mobile);
      carryTicketReaderEditFocus();
      // The new textarea needs the live draft before its saved selection can be restored.
      flushDraftInputs();
      // HS2-T25VJF: entering the phone layout removes the inspector. WebKit can remove
      // its focused Details textarea without delivering the delegated focusout.
      if (mobile && document.activeElement?.matches('#app-right-rail textarea[name="markdown-source"]'))
        void finishDetailsEdit();
      breakpointRailMotion.begin();
      viewportMobile.value = mobile;
      if (mobile) {
        sidebarCollapsed.value = true;
        inspectorCollapsed.value = true;
        breakpointRailMotion.settle();
      } else {
        // A search typed in the phone search bar continues in the rail's field (HS2-7HPXCY).
        const searching = document.activeElement?.closest('[data-component="terminal-focus-search"]');
        exitMobileTerminalFocus();
        if (searching)
          requestAnimationFrame(() => {
            const editor = document.querySelector<HTMLElement>(
              '[data-component="terminal-drawer"] [data-search-field-editor="terminal-search"]',
            );
            if (editor) placeSearchFieldCaret(editor);
          });
        // Restore the desktop preferences once the rails render inline again: while a rail still
        // presents as an overlay, Kerf's exclusive-overlay rule would close the other one.
        requestAnimationFrame(() => {
          if (viewportMobile.value) return;
          sidebarCollapsed.value = !sidebarVisible.value;
          inspectorCollapsed.value = !inspectorVisible.value;
          breakpointRailMotion.settle();
        });
      }
    }
    if (mobile) {
      syncMobileTerminalViewport();
      syncMobileViewportGeometry();
    }
  });
  window.visualViewport?.addEventListener('resize', syncMobileTerminalViewport);
  window.visualViewport?.addEventListener('scroll', syncMobileTerminalViewport);
  window.visualViewport?.addEventListener('resize', syncMobileViewportGeometry);
  window.visualViewport?.addEventListener('scroll', syncMobileViewportGeometry);
  // History reads rows by source-qualified id; two sources can share a slug (HS2-1QXSGE).
  const ticketSnapshot = (key: string) =>
    tickets.value.find((item) => item.qualified_id === key) as TicketSnapshot | undefined;
  const ticketSearchKey = (ticket: Pick<WireTicketRow, 'connection_id' | 'native_id'>) =>
    `${ticket.connection_id}:${ticket.native_id}`;
  const ago = (value?: string) => (value ? formatRelativeTime(Date.parse(value), Date.now()) : 'Recently');
  const pendingOperations = (ids?: string[]) =>
    ids?.map((id) => providerOutboxOperations.value[id]).filter((item) => item !== undefined) ?? [];
  const pendingOperationsFor = (ticket: Pick<WireTicketRow, 'connection_id' | 'native_id'>) =>
    Object.values(providerOutboxOperations.value)
      .filter((operation): operation is ProviderOutboxOperation =>
        Boolean(
          operation && operation.connection_id === ticket.connection_id && operation.native_id === ticket.native_id,
        ),
      )
      .slice(0, 5);
  /** A row's group display name from the project's registry summaries (HS2-9KZSD4). */
  const rowGroupName = (ticket: WireTicketRow) => {
    const value = ticketGroupValue(ticket);
    return value === undefined ? undefined : projectTicketGroupName(project()?.id, value);
  };
  const jobs = createProjectJobs();
  const pendingCommandJobs = signal<ReadonlySet<string>>(new Set());
  const commandJobRequestKey = (projectId: string, commandId: string) => JSON.stringify([projectId, commandId]);
  // HS2-RH6AJ3: each open driven chat's context reading, read once and then on its change events.
  const driveContext = createDriveContextReadings((projectId, connectionId) => {
    const target = projects.peek().find((item) => item.id === projectId);
    return target
      ? new Api(target.apiPath).driveProviderUsage(projectId, connectionId)
      : Promise.reject(new Error('The project is closed.'));
  });
  const disposeDriveContextRetain = effect(() => {
    const open: [string, string][] = [];
    for (const [projectId, chats] of Object.entries(terminalDrawerChatsByProject.value)) {
      const live = new Set((driveConnectionsByProject.value[projectId] ?? []).map((connection) => connection.id));
      for (const chat of chats)
        if (!chat.readOnly && live.has(chat.connectionId)) open.push([projectId, chat.connectionId]);
    }
    driveContext.retain(open);
  });
  const jobsClock = signal(0);
  /** HS2-XNTFMT: the selected Job, which the inspector shows in a ticket's place. */
  const selectedJob = computed(() =>
    findSelectedJob(
      Object.fromEntries(Object.entries(jobs.resources.value).map(([id, resource]) => [id, resource?.state.value])),
      selectedProjectId.value,
    ),
  );
  /**
   * Select a Job as a ticket row selects its ticket: it replaces the ticket (and unreadable-ticket)
   * selection and any other project's Job, and opens the inspector. A modified click selects only
   * the Job too: Jobs join no multi-selection.
   */
  function selectJob(projectId: string, id: string) {
    batch(() => {
      for (const [other, resource] of Object.entries(jobs.resources.peek()))
        if (other !== projectId) resource?.select(undefined);
      selectedCorruptKey.value = undefined;
      selectedTicket.value = null;
      selectedTicketKeys.value = [];
      ticketSelectionAnchor = undefined;
      jobs.resources.peek()[projectId]?.select(id);
    });
    setInspectorVisible(true);
  }
  // Selecting a ticket, or an unreadable one, clears the Job selection, as selecting a Job clears theirs.
  const disposeJobTicketExclusion = effect(() => {
    if (selectedTicketKeys.value.length === 0 && selectedCorruptKey.value === undefined) return;
    for (const resource of Object.values(jobs.resources.peek())) resource?.select(undefined);
  });
  const ticketJobs = (projectId: string, ticket: WireTicketRow) => {
    trackReactiveRead(jobsClock.value);
    const state = ticketJobsState(jobs.resources.value[projectId]?.state.value, ticket);
    // HS2-XNTFMT: a ticket's linked Jobs are static rows there; selecting one would replace the ticket.
    return state ? { projectId, state, now: serverClocks.now(projectId), selectable: false } : undefined;
  };
  const row = (ticket: WireTicketRow): TicketRowProps => ({
    slug: ticket.slug,
    // The row's selection key (HS2-0SB96H): same-slug tickets from two sources select apart.
    qualifiedId: ticket.qualified_id,
    title: ticket.title,
    status: status(ticket.status),
    startedPhase: ticket.started_phase,
    priority: priority(ticket.priority),
    category: ticket.category ?? 'issue',
    source: defaultProviders.value[project()?.id ?? '']?.sources.find(
      (source) => source.connectionId === ticket.connection_id,
    ),
    showSourceIcon: (defaultProviders.value[project()?.id ?? '']?.sources.length ?? 0) > 1,
    tags: ticket.tags,
    // With Ticket groups and saved views off, grouped tickets show ungrouped (HS2-3GJZGG).
    group: featureOn('ticket-groups') ? ticketGroupValue(ticket) : undefined,
    groupName: featureOn('ticket-groups') ? rowGroupName(ticket) : undefined,
    upNext: ticket.up_next,
    upNextEligible: ticket.status === 'not_started' || ticket.status === 'started',
    upNextDisabledReason: upNextDisabledReasonFor(ticket),
    feedbackNeeded: ticket.needs_review ?? ticket.feedback_needed,
    blocked: hasUnresolvedBlocker(ticket),
    selected: selectedTicketKeys.value.includes(ticket.qualified_id),
    cutPending: Boolean(
      clipboard?.cut &&
      clipboard.source.id === project()?.id &&
      clipboard.tickets.some(
        (item) => item.connection_id === ticket.connection_id && item.native_id === ticket.native_id,
      ),
    ),
    busy: isTicketActivelyWorkedOn(ticket),
    claimEta: claimEtaPresentation(ticket, claimEtaClock.value),
    jobs: ticketJobIndicator(linkedTicketJobs(jobs.resources.value[project()?.id ?? '']?.state.value, ticket)),
    phaseEstimate: phaseEstimatePresentation(ticket, claimEtaClock.value),
    agentName: claimHolderName(ticket),
    remoteClaim: ticket.claim_origin === 'remote',
    claimStanding: ticket.claim_standing?.kind,
    updatedLabel: ago(ticket.updated_at),
    latestConfidence: ticket.latest_confidence,
    aiCreatorLabel: aiCreatorLabel(ticket.created_by),
    contextLine: orchestrationTargetLines.lineFor(project()?.id, ticket),
    pendingOperationCount: ticket.pending_operation_ids?.length ?? 0,
    pendingSyncState: pendingOperations(ticket.pending_operation_ids).some((item) => item.state === 'needs_attention')
      ? 'needs_attention'
      : pendingOperations(ticket.pending_operation_ids).some((item) => item.state === 'sending')
        ? 'sending'
        : pendingOperations(ticket.pending_operation_ids).some((item) => item.state === 'rate_limited')
          ? 'rate_limited'
          : 'queued',
  });

  async function refreshProviderOutbox(current: Project) {
    const connections = writeBehindConnectionIds(defaultProviders.value[current.id]?.sources);
    if (!connections.length) return;
    const client = new Api(current.apiPath);
    const results = await Promise.allSettled(connections.map((connection) => client.providerOutbox(connection)));
    const next = { ...providerOutboxOperations.value };
    for (const result of results)
      if (result.status === 'fulfilled') for (const operation of result.value) next[operation.operation_id] = operation;
    providerOutboxOperations.value = next;
  }

  async function changeProviderOutbox(connectionId: string, operationId: string, action: 'retry' | 'discard') {
    const current = project();
    if (!current) return;
    const client = new Api(current.apiPath);
    try {
      const result =
        action === 'retry'
          ? await client.retryProviderOutbox(connectionId, operationId)
          : await client.discardProviderOutbox(connectionId, operationId);
      providerOutboxOperations.value = { ...providerOutboxOperations.value, [operationId]: result };
      await projectTabRefresh.request(current);
      if (selectedTicket.value?.connection_id === connectionId && selectedTicket.value.native_id === result.native_id)
        selectedTicket.value = (await client.checkoutTicket(current.id, `${connectionId}:${result.native_id}`)).ticket;
      showToast(
        result.state === 'confirmed'
          ? 'Jira already confirmed this edit.'
          : action === 'retry'
            ? 'Jira edit queued for retry.'
            : 'Local edit discarded.',
      );
    } catch (reason) {
      showToast(errorText(reason));
    }
  }
  const retryProviderOutbox = (connectionId: string, operationId: string) =>
    changeProviderOutbox(connectionId, operationId, 'retry');
  const discardProviderOutbox = (connectionId: string, operationId: string) =>
    changeProviderOutbox(connectionId, operationId, 'discard');

  function projectTabTicketRows(projectId: string) {
    return projectId === selectedProjectId.value ? tickets.value : (ticketRowsByProject.value[projectId] ?? []);
  }
  function projectTicketCounts(projectId: string) {
    const exact = entryOf(ticketCountsByProject.value, projectId);
    if (exact) return exact;
    const rows = projectTabTicketRows(projectId),
      work = projectTabTicketState(rows),
      carry = entryOf(ticketTrendByProject.value, projectId),
      completionTrend = carry ? [...carry.trend] : ticketCompletionTrend(rows);
    return {
      total: rows.length,
      queued: rows.filter(isQueuedTicket).length,
      backlog: rows.filter((ticket) => ticket.status === 'backlog').length,
      archive: rows.filter(isArchivedTicket).length,
      trash: rows.filter(isTrashedTicket).length,
      open: rows.filter(isOpenTicket).length,
      up_next: work.upNextCount,
      active: work.activeTicketCount,
      remote_active: work.remoteActiveTicketCount,
      started: rows.filter((ticket) => ticket.status === 'started').length,
      completed_today: carry ? carry.completedToday : (completionTrend.at(-1) ?? 0),
      completion_trend: completionTrend,
    };
  }
  function publishOptimisticTicketRows(projectId: string) {
    ticketRowsByProject.value = { ...ticketRowsByProject.value, [projectId]: tickets.value };
    ticketCountsByProject.value = Object.fromEntries(
      Object.entries(ticketCountsByProject.value).filter(([id]) => id !== projectId),
    );
  }

  function visibleTickets() {
    let result: WireTicketRow[];
    if (workspaceSearchActive()) {
      const matches = searchMatchKeys.value,
        matched = matches ? tickets.value.filter((ticket) => matches.has(ticketSearchKey(ticket))) : [];
      result = matched;
    } else result = ticketsForView(tickets.value, selectedView.value);
    const active = activeWorkspaceSort(),
      sorted = result.slice().sort((a, b) => compareWorkspaceTickets(a, b, active.sort, active.sortDirection));
    // A list gathers each group where its first ticket sorts, so selection and keyboard order
    // follow the rows as drawn; each board column gathers its own members instead (HS2-WZ3JGZ).
    return viewMode.value === 'board' || !featureOn('ticket-groups') ? sorted : clusterTicketsByGroup(sorted);
  }
  const {
    searchBarActive,
    workspaceSearchActive,
    searchScope,
    allTicketsSearchAvailable,
    setAllTicketsSearch,
    workspaceSearchModel,
    workspaceSearchTokenOffset,
    searchSignature,
    sortedTicketQuery,
    refreshTicketSearch,
    availableSearchTags,
    availableSearchGroups,
    focusWorkspaceSearch,
    scheduleTicketSearch,
    flushWorkspaceSearch,
  } = createWorkspaceSearchController({
    searchQuery,
    searchTokens,
    searchHelpOpen,
    searchMatchKeys,
    sidebarSearchCounts,
    selectedView,
    searchAllTickets,
    error,
    ticketPageQuery,
    ticketNextCursor,
    tickets,
    ticketRowsByProject,
    project,
    customViewFor,
    customViewsFor,
    activeWorkspaceSort,
    ticketSearchKey,
    mergeTicketLinkRows,
    refreshProject,
    resetBoardColumnPages,
    resetProgressiveTicketRendering,
    scheduleProjectSessionPersistence,
    workersSearch: () => viewMode.value === 'workers',
  });
  // HS2-N7T4HV: entering or leaving Workers changes what an active search covers (Started tickets
  // in every collection, or the selected view), so the search runs again for the new view.
  let searchedWorkers = viewMode.peek() === 'workers';
  effect(() => {
    const workers = viewMode.value === 'workers';
    if (workers === searchedWorkers) return;
    searchedWorkers = workers;
    queueMicrotask(() => {
      scheduleTicketSearch(0);
    });
  });

  function mergeTicketLinkRows(existing: readonly WireTicketRow[], incoming: readonly WireTicketRow[]) {
    const byId = new Map(existing.map((ticket) => [ticket.qualified_id, ticket]));
    for (const ticket of incoming) byId.set(ticket.qualified_id, ticket);
    return [...byId.values()];
  }
  function readerDialog(id: string) {
    return document.querySelector<TicketReaderDialogElement>(
      `dialog[data-reader-dialog][data-reader-frame-id="${CSS.escape(id)}"]`,
    );
  }
  function presentTicketReaderDialog(
    id: string,
    trigger: HTMLElement | undefined,
    onOpen: () => void,
    afterOpen?: () => void,
  ) {
    const remembered =
      trigger && ticketLinkPendingOpener?.element === trigger ? ticketLinkPendingOpener.opener : undefined;
    ticketLinkPendingOpener = undefined;
    if (trigger) readerReturnFocus.set(id, remembered ?? rememberTicketReaderOpener(trigger));
    if (trigger?.isConnected) trigger.focus({ preventScroll: true });
    onOpen();
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        // A phone pushes the reader onto the navigation stack, whose wiring moves focus into it
        // (HS2-AZTESX); a follow-up such as Respond to Feedback still runs there.
        if (viewportMobile.value) {
          if (readerSurface(id)) afterOpen?.();
          return;
        }
        if (!readerDialog(id)?.open) return;
        if (afterOpen) afterOpen();
        else focusTopTicketReader();
      }),
    );
  }
  /** The open reader frame's own surface: the desktop modal, or a phone's pushed reader content. */
  function readerSurface(id: string): HTMLElement | null {
    const dialog = readerDialog(id);
    if (dialog?.open) return dialog;
    return document.querySelector<HTMLElement>(
      `[data-component="ticket-reader"][data-reader-part="content"][data-reader-frame-id="${CSS.escape(id)}"]`,
    );
  }
  /** Return focus after closing reader `id`; `key` is its ticket's source-qualified id (HS2-XQH0MD). */
  function focusAfterTicketReader(id: string, key: string) {
    const trigger = readerReturnFocus.get(id);
    readerReturnFocus.delete(id);
    restoreTicketReaderFocus(trigger, key);
  }
  async function openTicketLinkMatch(match: TicketLinkMatch, token?: number) {
    const target = projects.value.find((item) => item.id === match.projectId);
    if (!target) {
      if (token !== undefined) pendingTicketReaderControl.finish(token);
      showToast(`No open project matches ${match.projectId}.`);
      return;
    }
    ticketLinkChoice.value = undefined;
    const cached = ticketRowsByProject.value[target.id] ?? [],
      row = cached.find((item) => item.qualified_id === match.qualifiedId);
    if (row)
      ticketRowsByProject.value = { ...ticketRowsByProject.value, [target.id]: mergeTicketLinkRows(cached, [row]) };
    // A choice made in the ambiguity dialog starts its own open; a direct link continues the one its
    // click began (HS2-5P2WK0).
    const open = token ?? pendingTicketReaderControl.begin(match.slug, target.name);
    try {
      const ticket = (await new Api(target.apiPath).checkoutTicket(target.id, match.qualifiedId)).ticket,
        capabilities = entryOf(providerCapabilities.value, ticket.connection_id);
      if (!pendingTicketReaderControl.isCurrent(open)) return;
      if (!capabilities) throw new Error(`Capabilities unavailable for ${ticket.connection_id}.`);
      const id = browserRandomId(),
        trigger = ticketLinkReturnFocus;
      ticketLinkReturnFocus = undefined;
      linkedReaderStack.value = pushTicketReaderFrame(linkedReaderStack.value, {
        id,
        open: false,
        projectId: target.id,
        projectName: target.name,
        apiPath: target.apiPath,
        ticket,
        activeTab: 'info',
        capabilities,
        edit: ticketReaderEditState(ticket),
      });
      void resolveDuplicateTargetFor(ticket, target.id);
      presentTicketReaderDialog(id, trigger, () => {
        // The reader replaces its loading view in one step, so a phone stack keeps its depth (HS2-SJ3CAD).
        batch(() => {
          pendingTicketReaderControl.finish(open);
          replaceLinkedReaderFrame(id, (frame) => ({ ...frame, open: true }));
        });
      });
    } catch (reason) {
      if (pendingTicketReaderControl.isCurrent(open)) error.value = errorText(reason);
    } finally {
      pendingTicketReaderControl.finish(open);
    }
  }
  async function selectLinkedTicket(
    slug: string,
    projectId?: string,
    preferredProjectId = activeTicketReaderProject(linkedReaderStack.value, selectedProjectId.value),
  ) {
    const reference = ticketReferenceInProject(slug, projectId);
    if (!reference) {
      showToast(`No exact match for ${slug}.`);
      return;
    }
    // The searches below wait on every candidate project; the loading reader shows the click took
    // effect if they are not done within the local-feedback budget (HS2-5P2WK0).
    const open = pendingTicketReaderControl.begin(
      reference.slug,
      reference.projectId ? projects.value.find((item) => item.id === reference.projectId)?.name : undefined,
    );
    const candidates = reference.projectId
        ? projects.value.filter((item) => item.id === reference.projectId)
        : projects.value,
      results = await Promise.allSettled(
        candidates.map(async (item) => ({
          project: item,
          result: await new Api(item.apiPath).checkoutTickets(item.id, {
            text: reference.slug,
            compact: true,
            limit: 500,
          }),
        })),
      ),
      linkProjects = results.flatMap((result) =>
        result.status === 'fulfilled'
          ? [{ id: result.value.project.id, name: result.value.project.name, tickets: result.value.result.items }]
          : [],
      ),
      incomplete = results.some(
        (result) => result.status === 'rejected' || result.value.result.partial || result.value.result.truncated,
      );
    for (const item of linkProjects)
      ticketRowsByProject.value = {
        ...ticketRowsByProject.value,
        [item.id]: mergeTicketLinkRows(ticketRowsByProject.value[item.id] ?? [], item.tickets),
      };
    if (!pendingTicketReaderControl.isCurrent(open)) return;
    const resolution = resolveTicketLink(reference, linkProjects, preferredProjectId, incomplete);
    if (resolution.kind !== 'open') pendingTicketReaderControl.finish(open);
    if (resolution.kind === 'not_found') {
      ticketLinkReturnFocus = undefined;
      showToast(resolution.message);
      return;
    }
    if (incomplete)
      error.value =
        'Linked-ticket search results may be incomplete because a source failed or reached its result limit.';
    if (resolution.kind === 'choose') {
      ticketLinkChoice.value = resolution;
      return;
    }
    await openTicketLinkMatch(resolution.match, open);
  }
  async function flushWorkspaceTicketReader() {
    const [details, note, blocked] = await Promise.all([
      finishDetailsEdit(true),
      readerNoteAutosave.flush(),
      readerBlockedReasonAutosave.flush(),
    ]);
    if (note) readerEditingNoteId.value = undefined;
    if (blocked) readerBlockedReasonEditing.value = false;
    return details && note && blocked;
  }
  function approveTicketReaderClose(dialog: TicketReaderDialogElement) {
    const id = dialog.dataset.readerFrameId;
    if (!id || readerClosing.has(id)) return;
    readerClosing.add(id);
    void (id === 'workspace-reader' ? flushWorkspaceTicketReader() : flushLinkedReader(id)).then((saved) => {
      readerClosing.delete(id);
      if (!saved) return;
      readerApprovedClose.add(id);
      if (id === 'workspace-reader') readerOpen.value = false;
      else replaceLinkedReaderFrame(id, (frame) => ({ ...frame, open: false }));
    });
  }
  function finishTicketReaderClose(dialog: TicketReaderDialogElement) {
    const id = dialog.dataset.readerFrameId;
    // Reordering a native modal stack can also emit close; only a saved dismissal pops a frame.
    if (!id || !readerApprovedClose.delete(id)) return;
    if (id === 'workspace-reader') {
      const key = selectedTicket.value?.qualified_id ?? '';
      noteWindows.close(id);
      readerOpen.value = false;
      focusAfterTicketReader(id, key);
      return;
    }
    const top = linkedReaderStack.value.at(-1);
    if (!top || top.id !== id) return;
    // Typed text still waiting for a pause lands in the frame before it closes (HS2-WV0VPE).
    flushDraftInputs();
    const popped = popTicketReaderFrame(linkedReaderStack.value);
    linkedReaderAutosaves.delete(id);
    noteWindows.close(id);
    linkedReaderStack.value = popped.stack;
    focusAfterTicketReader(id, popped.closed?.ticket.qualified_id ?? '');
  }
  /**
   * Close a phone's pushed reader (HS2-AZTESX): the same saved dismissal the modal reader's close
   * approves, without a dialog to close. A failed save keeps the view, as it keeps the modal open.
   */
  async function closePhoneReader(id: string): Promise<boolean> {
    if (readerClosing.has(id)) return false;
    readerClosing.add(id);
    const saved = await (id === PHONE_WORKSPACE_READER ? flushWorkspaceTicketReader() : flushLinkedReader(id));
    readerClosing.delete(id);
    if (!saved) return false;
    noteWindows.close(id);
    if (id === PHONE_WORKSPACE_READER) {
      const key = selectedTicket.value?.qualified_id ?? '';
      readerOpen.value = false;
      focusAfterTicketReader(id, key);
      return true;
    }
    // Typed text still waiting for a pause lands in the frame before it closes (HS2-WV0VPE).
    flushDraftInputs();
    const closed = linkedReaderStack.value.find((frame) => frame.id === id);
    linkedReaderAutosaves.delete(id);
    linkedReaderStack.value = linkedReaderStack.value.filter((frame) => frame.id !== id);
    focusAfterTicketReader(id, closed?.ticket.qualified_id ?? '');
    return true;
  }
  /** Close the phone stack's top views until `depth` remain; Back and the browser's history land here. */
  let phonePopping: Promise<boolean> | undefined;
  function popPhoneNavigation(depth: number) {
    const run = async () => {
      for (;;) {
        const entries = phoneEntries.peek();
        if (entries.length <= depth) return true;
        const top = phoneNavigationBackTarget(entries);
        if (!top) return false;
        if (top.kind === 'inspector') inspectorCollapsed.value = true;
        // Back on the loading view cancels the open, as Close does on the desktop (HS2-SJ3CAD).
        else if (top.kind === 'loading') pendingTicketReaderControl.cancel();
        else if (!(await closePhoneReader(top.frameId))) return false;
      }
    };
    const popping = (phonePopping ?? Promise.resolve()).then(run).finally(() => {
      if (phonePopping === popping) phonePopping = undefined;
    });
    phonePopping = popping;
    return popping;
  }
  async function openWorkspaceSearchShortcut() {
    // On a phone the workspace search belongs to the root view (HS2-CSP42A, HS2-AZTESX).
    // Follow Back's save rules so a failed save keeps search from hiding the reader.
    if (viewportMobile.peek()) {
      if (phoneEntries.peek().length > 0 && !(await popPhoneNavigation(0))) return;
      inspectorCollapsed.value = true;
    }
    searchOpen.value = true;
    focusWorkspaceSearch();
  }
  /**
   * A plain tap on a ticket row on a phone (HS2-AZTESX decisions 3 and 6): the stack resets to the
   * list plus that ticket's reader, which renders the row's partial detail until the full detail loads.
   * Back returns focus to `trigger`.
   */
  function pushPhoneTicket(trigger?: HTMLElement) {
    if (!viewportMobile.value) return false;
    inspectorCollapsed.value = true;
    for (const frame of linkedReaderStack.peek()) if (frame.open) void closePhoneReader(frame.id);
    if (trigger) readerReturnFocus.set(PHONE_WORKSPACE_READER, trigger);
    readerOpen.value = true;
    return true;
  }
  function cancelTicketLinkChoice() {
    ticketLinkChoice.value = undefined;
    const focus = ticketLinkReturnFocus;
    ticketLinkReturnFocus = undefined;
    requestAnimationFrame(() => {
      if (focus?.isConnected) focus.focus({ preventScroll: true });
    });
  }

  function showFieldConflict(conflict: TicketFieldConflict) {
    error.value = '';
    // A refresh that re-derives the open card must not reset the merge the user is writing to their
    // local draft, or Apply Merged Value would save that draft (HS2-GDDXDH).
    if (rederivesOpenConflict(fieldConflict.peek(), conflict)) return;
    fieldConflict.value = conflict;
    fieldConflictResolution.value = conflict.mine;
  }
  function reconcileRefreshedSelected(previous: FullTicket, refreshed: FullTicket) {
    // A merge must see the text the user typed, not a draft still waiting for a typing pause (HS2-EQTXTJ).
    flushDraftInputs();
    let conflict: TicketFieldConflict | undefined, settledConflictKey: string | undefined;
    /** Open drafts a newer change was merged into, so their text moved under the user (HS2-JJ3R1G). */
    const mergedFields = new Set<string>();
    if (detailsMode.value === 'write' && !detailsAutosave.pending()) {
      const next = reconcileActiveDraft(detailsDraftBase, detailsDraft.value, refreshed.details);
      detailsDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        detailsDraft.value = next.draft;
        settledConflictKey = 'details';
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('details');
        detailsAutosave.schedule(next.draft);
      }
      if (next.kind === 'conflict') {
        detailsAutosave.cancel();
        conflict = {
          key: 'details',
          field: 'details',
          label: 'Details',
          base: previous.details,
          mine: detailsDraft.value,
          theirs: refreshed.details,
        };
      }
    }
    if (readerDetailsMode.value === 'write' && !readerDetailsAutosave.pending()) {
      const next = reconcileActiveDraft(readerDetailsDraftBase, readerDetailsDraft.value, refreshed.details);
      readerDetailsDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        readerDetailsDraft.value = next.draft;
        settledConflictKey = 'details';
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('details');
        readerDetailsAutosave.schedule(next.draft);
      }
      if (next.kind === 'conflict' && !conflict) {
        readerDetailsAutosave.cancel();
        conflict = {
          key: 'details',
          field: 'details',
          label: 'Details',
          base: previous.details,
          mine: readerDetailsDraft.value,
          theirs: refreshed.details,
        };
      }
    }
    if (titleEditingSurface.value !== undefined && !titleAutosave.pending()) {
      const next = reconcileActiveDraft(titleDraftBase, titleDraft.value, refreshed.title);
      titleDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        titleDraft.value = next.draft;
        settledConflictKey = 'title';
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('title');
        titleAutosave.schedule(next.draft);
      }
      if (next.kind === 'conflict' && !conflict) {
        titleAutosave.cancel();
        conflict = {
          key: 'title',
          field: 'title',
          label: 'Title',
          base: previous.title,
          mine: titleDraft.value,
          theirs: refreshed.title,
        };
      }
    }
    if (blockedReasonEditing.value && !blockedReasonAutosave.pending()) {
      const remote = refreshed.blocked_reason ?? '',
        next = reconcileActiveDraft(blockedReasonDraftBase, blockedReasonDraft.value, remote);
      blockedReasonDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        blockedReasonDraft.value = next.draft;
        settledConflictKey = 'blocked_reason';
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('blocked_reason');
        blockedReasonAutosave.schedule(next.draft);
      }
      if (next.kind === 'conflict' && !conflict) {
        blockedReasonAutosave.cancel();
        conflict = {
          key: 'blocked_reason',
          field: 'blocked_reason',
          label: 'Blocked Reason',
          base: previous.blocked_reason ?? '',
          mine: blockedReasonDraft.value,
          theirs: remote,
        };
      }
    }
    if (readerBlockedReasonEditing.value && !readerBlockedReasonAutosave.pending()) {
      const remote = refreshed.blocked_reason ?? '',
        next = reconcileActiveDraft(readerBlockedReasonDraftBase, readerBlockedReasonDraft.value, remote);
      readerBlockedReasonDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        readerBlockedReasonDraft.value = next.draft;
        settledConflictKey = 'blocked_reason';
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('blocked_reason');
        readerBlockedReasonAutosave.schedule(next.draft);
      }
      if (next.kind === 'conflict' && !conflict) {
        readerBlockedReasonAutosave.cancel();
        conflict = {
          key: 'blocked_reason',
          field: 'blocked_reason',
          label: 'Blocked Reason',
          base: previous.blocked_reason ?? '',
          mine: readerBlockedReasonDraft.value,
          theirs: remote,
        };
      }
    }
    const noteId = editingNoteId.value;
    if (noteId && !noteAutosave.pending()) {
      const remote = refreshed.notes.find((note) => note.id === noteId)?.text ?? '',
        previousNote = previous.notes.find((note) => note.id === noteId)?.text ?? '',
        next = reconcileActiveDraft(noteDraftBase, noteDraft.value, remote);
      noteDraftBase = next.base;
      if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
        noteDraft.value = next.draft;
        settledConflictKey = `note:${noteId}`;
      }
      // A clean merge of both edits still has to be saved (HS2-A4XCXE).
      if (next.kind === 'merged') {
        syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
        mergedFields.add('note');
        noteAutosave.schedule({ id: noteId, value: next.draft });
      }
      if (next.kind === 'conflict' && !conflict) {
        noteAutosave.cancel();
        conflict = {
          key: `note:${noteId}`,
          field: 'note',
          label: 'Note',
          base: previousNote,
          mine: noteDraft.value,
          theirs: remote,
        };
      }
    }
    const readerNoteId = readerEditingNoteId.value;
    const responseOwner = project()
      ? feedbackResponseDrafts.get({
          projectId: project()!.id,
          qualifiedId: refreshed.qualified_id,
          surface: 'workspace-reader',
        })
      : undefined;
    if (readerNoteId && responseOwner?.request.id !== readerNoteId && !readerNoteAutosave.pending()) {
      const remote = refreshed.notes.find((note) => note.id === readerNoteId)?.text ?? '',
        previousNote = previous.notes.find((note) => note.id === readerNoteId)?.text ?? '',
        next = reconcileReaderNoteDraft(previous, refreshed, readerNoteId, readerNoteDraftBase, readerNoteDraft.value);
      if (!next) settledConflictKey = `note:${readerNoteId}`;
      else {
        readerNoteDraftBase = next.base;
        if (next.kind === 'adopt-remote' || next.kind === 'converged' || next.kind === 'merged') {
          readerNoteDraft.value = next.draft;
          settledConflictKey = `note:${readerNoteId}`;
        }
        // A clean merge of both edits still has to be saved (HS2-A4XCXE).
        if (next.kind === 'merged') {
          syncFocusedDraftControl(document.activeElement, next.mine, next.draft);
          mergedFields.add('note');
          readerNoteAutosave.schedule({ id: readerNoteId, value: next.draft });
        }
        if (next.kind === 'conflict' && !conflict) {
          readerNoteAutosave.cancel();
          conflict = {
            key: `note:${readerNoteId}`,
            field: 'note',
            label: 'Note',
            base: previousNote,
            mine: readerNoteDraft.value,
            theirs: remote,
          };
        }
      }
    }
    selectedTicket.value = refreshed;
    committedTickets.set(refreshed.qualified_id, refreshed);
    if (conflict) showFieldConflict(conflict);
    else if (fieldConflict.value?.key === settledConflictKey) {
      fieldConflict.value = undefined;
      fieldConflictResolution.value = '';
    }
    if (mergedFields.size) showToast(mergedEditNotice([...mergedFields]));
  }

  const projectRefresh = createProjectRefresh({
    loading,
    refreshError,
    selectedView,
    tickets,
    ticketRowsByProject,
    ticketNextCursor,
    ticketPageQuery,
    ticketCountsByProject,
    partialSourcesByProject,
    boardColumnPages,
    defaultProviders,
    selectedTicketKeys,
    selectedTicket,
    corruptTickets,
    selectedCorruptKey,
    repository,
    repositoryError,
    commandDefinitions,
    commandRuns,
    projectProjectionById,
    localTicketMutationBarrier,
    pendingCreatedTickets,
    ticketSelectionAnchor: {
      get: () => ticketSelectionAnchor,
      set: (value) => {
        ticketSelectionAnchor = value;
      },
    },
    project: () => project(),
    sortedTicketQuery: (query) => sortedTicketQuery(query),
    // Built later by the board column paging owner, so it is read through a callback.
    boardRefreshSpec: (view, projectId, loaded) => boardRefreshSpec(view, projectId, loaded),
    boardPagesWithVisibleLimit: (pages) => boardPagesWithVisibleLimit(pages),
    workspaceSearchActive: () => workspaceSearchActive(),
    refreshTicketSearch: () => refreshTicketSearch(),
    markProjectWarm,
    recordAuthoritativeTicketTrend,
    scheduleClaimLeaseExpiry: () => {
      scheduleClaimLeaseExpiry();
    },
    reconcileRefreshedSelected: (previous, refreshed) => {
      // HS2-J118P3: an older worker read cannot undo an accepted ordinary source refresh.
      workerDetailRefresh?.invalidate();
      reconcileRefreshedSelected(previous, refreshed);
      void advisoryClaimResource.refresh();
    },
    // Built later by the ticket workflows owner, so it is read through a callback (HS2-QW3PGE).
    flushSelectedTicketEdits: () => flushSelectedTicketEdits(),
  });
  // A hoisted entry point: earlier-built owners and handlers call it before this line runs.
  function refreshProject(options?: ProjectRefreshOptions) {
    return projectRefresh.refreshProject(options);
  }
  async function loadNextTicketPage() {
    const current = project(),
      cursor = ticketNextCursor.value,
      query = ticketPageQuery.value;
    if (!current || !cursor || ticketPageLoading.value) return;
    ticketPageLoading.value = true;
    try {
      const page = await new Api(current.apiPath).checkoutTicketPage(current.id, 200, cursor, query);
      if (project()?.id !== current.id || ticketNextCursor.value !== cursor) return;
      const previous = tickets.value,
        next = appendUniqueTicketRows(previous, page.items),
        rows = next.slice(previous.length);
      tickets.value = next;
      ticketRowsByProject.value = { ...ticketRowsByProject.value, [current.id]: tickets.value };
      ticketCountsByProject.value = { ...ticketCountsByProject.value, [current.id]: page.counts };
      recordAuthoritativeTicketTrend(current.id, page.counts);
      if (page.source_errors?.length) {
        partialSourcesByProject.value = { ...partialSourcesByProject.value, [current.id]: true };
        error.value = page.source_errors.join(' · ');
      }
      ticketNextCursor.value = page.next_cursor;
      if (searchQuery.value.trim() || searchTokens.value.length) {
        // HS2-VGPV7R / HS2-27QCGC: a page the server already filtered by the whole search keeps
        // every row; only terms left to the client are evaluated here.
        const effective = effectiveSearch(searchQuery.value, searchTokens.value),
          matched =
            page.expression_applied !== true && needsLocalSearchEvaluation(effective.text)
              ? filterAdvancedSearchResults(rows, effective.text)
              : rows,
          matches = searchMatchKeys.value ?? new Set<string>();
        for (const ticket of matched) matches.add(ticketSearchKey(ticket));
        searchMatchKeys.value = new Set(matches);
      }
      resetProgressiveTicketRendering();
      scheduleClaimLeaseExpiry();
    } catch (reason) {
      const text = errorText(reason);
      // A cursor the server no longer accepts cannot be repaired by retrying it; restart the visible
      // collection from page one instead of surfacing a dead-end error (HS2-38MPMC).
      if (isStaleTicketCursorError(text) && project()?.id === current.id && ticketNextCursor.value === cursor) {
        ticketNextCursor.value = undefined;
        ticketPageQuery.value = {};
        if (workspaceSearchActive()) void refreshTicketSearch();
        else void refreshTicketCollection(selectedView.value);
      } else error.value = text;
    } finally {
      if (project()?.id === current.id) ticketPageLoading.value = false;
    }
  }
  function suppressBulkTicketMotion(count: number) {
    if (count > 12) skipNextTicketMotion = true;
  }
  const { boardRefreshSpec, beginBulkBoardRefill, finishBulkBoardRefill, loadBoardColumnMore } =
    createBoardColumnPaging({
      viewMode,
      selectedProjectId,
      selectedView,
      hideVerifiedByProject,
      boardColumnPages,
      boardColumnLoading,
      ticketPageQuery,
      tickets,
      ticketRowsByProject,
      ticketCountsByProject,
      partialSourcesByProject,
      error,
      project,
      hideVerifiedColumn,
      workspaceSearchActive,
      visibleTickets: () => visibleTickets(),
      refreshProject: (options) => refreshProject(options),
      loadNextTicketPage: () => loadNextTicketPage(),
      recordAuthoritativeTicketTrend,
      scheduleClaimLeaseExpiry: () => {
        scheduleClaimLeaseExpiry();
      },
    });
  const projectTabRefresh = createProjectTabRefreshCoordinator<Project, ProjectTicketRefresh>({
    waitUntilSafe: async () => {
      for (let open = openMetadataPopup(); open; open = openMetadataPopup())
        await new Promise<void>((resolve) => {
          // A popover's `toggle` fires (on the popover itself) once it has closed.
          open.addEventListener(
            'toggle',
            () => {
              resolve();
            },
            { once: true },
          );
        });
    },
    activeProjectId: () => selectedProjectId.value,
    isOpen: (target) =>
      projects.value.some(
        (item) => item.id === target.id && item.root === target.root && item.apiPath === target.apiPath,
      ),
    refreshActive: async (target) => {
      if (project()?.id === target.id) await refreshProject({ showLoading: false });
    },
    // Background tab refreshes are invisible work: they load the collection the project will show when
    // reactivated (its remembered view) without driving the busy indicator (HS2-AZZ9TF).
    loadBackground: async (target) => {
      const view = loadProjectWorkspaceSession(localStorage, target.id)?.selectedView ?? 'all',
        rows = ticketRowsByProject.value[target.id],
        pages = boardPagesByProject.value[target.id];
      const query = sortedTicketQuery(ticketViewQuery(view)),
        board = boardRefreshSpec(view, target.id, rows && pages ? { rows, pages } : undefined),
        // A warm background tab keeps the rows it had paged (HS2-9DF0DA).
        loadedRows =
          !board && sameTicketQuery(ticketCursorsByProject.value[target.id]?.query ?? {}, query)
            ? (rows?.length ?? 0)
            : 0;
      const snapshot = await loadProjectTicketRefresh(
        new Api(target.apiPath, '', { trackBusy: false }),
        target.id,
        query,
        board,
        loadedRows,
      );
      return { ...snapshot, nextCursorQuery: query };
    },
    publishBackground: (target, snapshot) => {
      // Rows stay resident only for warm projects (spare LRU capacity admits a live-refreshed background one); counts
      // for tab badges are always kept.
      if (snapshot.tickets && warmProjects.admit(target.id)) {
        ticketRowsByProject.value = {
          ...ticketRowsByProject.value,
          [target.id]: mergeRetainedCreatedRows(
            snapshot.tickets,
            pendingCreatedTickets.retain(target.id, snapshot.tickets),
          ),
        };
        ticketCursorsByProject.value = {
          ...ticketCursorsByProject.value,
          [target.id]: snapshot.nextCursorQuery
            ? { cursor: snapshot.nextCursor, query: snapshot.nextCursorQuery }
            : undefined,
        };
        boardPagesByProject.value = { ...boardPagesByProject.value, [target.id]: snapshot.boardPages ?? {} };
      }
      if (snapshot.ticketCounts) {
        ticketCountsByProject.value = { ...ticketCountsByProject.value, [target.id]: snapshot.ticketCounts };
        recordAuthoritativeTicketTrend(target.id, snapshot.ticketCounts);
      }
      if (snapshot.tickets)
        partialSourcesByProject.value = {
          ...partialSourcesByProject.value,
          [target.id]: Boolean(snapshot.sourceErrors?.length),
        };
      scheduleClaimLeaseExpiry();
    },
  });
  async function refreshCommands(current = project(), quiet = false) {
    const generation = ++commandRefreshGeneration;
    if (!current) return;
    // HS2-X66412: warm project activation refreshes schedule metadata without a global loading cue.
    void commandSchedules.refresh(current, quiet);
    const active = () => generation === commandRefreshGeneration && project()?.id === current.id;
    const startedDuringRead = localRunStarts.capture();
    try {
      const client = new Api(current.apiPath, '', { trackBusy: !quiet }),
        previous = commandSettingsDraftJson(commandDefinitions.value),
        // A save that starts or settles while these reads are in flight makes them stale (HS2-A6K8D5).
        writes = commandSettingsWriteVersion(current.id),
        [commandResult, serverRuns, groupResult] = await Promise.all([
          client.commandsWithRevision(),
          client.commandRuns(),
          /* An older server without kept command groups (HS2-EZ5KMC) must not block commands. */ client
            .commandGroupsWithRevision()
            .catch((reason: unknown) => {
              if (reason instanceof ApiHttpError && reason.status === 404) return undefined;
              throw reason;
            }),
        ]);
      if (!active()) return;
      const runs = mergeRefreshedCommandRuns(serverRuns, commandRuns.value, startedDuringRead);
      commandRuns.value = runs;
      if (hasCommandSettingsConflict(current.id)) return;
      const { definitions, revision } = commandResult,
        groups = groupResult?.groups,
        draft = entryOf(commandSettingsDraftsByProject.value, current.id);
      if (draft === undefined || draft === previous)
        loadCommandRevisions(current.id, revision, groupResult?.revision ?? '*', writes);
      commandDefinitions.value = definitions;
      if (groups) loadCommandGroups(current.id, groups, writes);
      const projection = entryOf(projectProjectionById.value, current.id);
      projectProjectionById.value = {
        ...projectProjectionById.value,
        [current.id]: {
          corruptTickets: projection?.corruptTickets ?? corruptTickets.value,
          repository: projection?.repository ?? repository.value,
          repositoryError: projection?.repositoryError ?? repositoryError.value,
          commandDefinitions: definitions,
          commandRuns: runs,
        },
      };
      if (viewMode.value !== 'settings' || draft === undefined || draft === previous)
        setCommandSettingsDraft(current.id, commandSettingsDraftJson(definitions));
      setCommandSettingsMessage(current.id, '');
    } catch (reason) {
      const message = errorText(reason);
      // Before the first read succeeds, the editor shows a failed-load state with Retry (HS2-BZKTDC).
      if (active() && !commandSettingsLoadFailed(current.id, message)) setCommandSettingsMessage(current.id, message);
    } finally {
      localRunStarts.release(startedDuringRead);
    }
  }
  async function refreshCustomViews(current = project(), quiet = false) {
    if (!current) return;
    try {
      const views = await new Api(current.apiPath, '', { trackBusy: !quiet }).customViews();
      if (!projects.value.some((item) => item.id === current.id)) return;
      customViewsByProject.value = { ...customViewsByProject.value, [current.id]: views };
      if (project()?.id !== current.id) return;
      const key = customTicketViewKey(selectedView.value);
      if (!key) return;
      const selected = views.find((view) => view.id === key);
      if (selected) activateCustomView();
      else selectTicketView('all');
    } catch {
      /* older or temporarily unavailable servers simply keep their last known shared view list */
    }
  }
  async function refreshTerminalSettings(current = project(), quiet = false) {
    if (current) await terminalHistorySetting.refresh(current, quiet);
  }
  async function refreshTicketCreationSettings(current = project(), quiet = false) {
    if (current) await autoGroupSetting.refresh(current, quiet);
  }
  async function saveAutoGroupNewTickets(checked: boolean) {
    const current = project();
    if (current) await autoGroupSetting.save(current, checked);
  }
  async function saveTerminalHistory(checked: boolean) {
    const current = project();
    if (current) await terminalHistorySetting.save(current, checked);
  }
  async function refreshTrashSettings(current = project(), quiet = false) {
    if (!current) return;
    const showReadFeedback = (loading: boolean, readError = '') => {
      const currentFeedback = trashSettingsFeedbackByProject.value;
      trashSettingsFeedbackByProject.value = {
        ...currentFeedback,
        [current.id]: { ...currentFeedback[current.id], loading, readError },
      };
    };
    showReadFeedback(true);
    try {
      const value = await new Api(current.apiPath, '', { trackBusy: !quiet }).trashSettings(current.id);
      if (project()?.id !== current.id) return;
      trashCleanupDaysByProject.value = { ...trashCleanupDaysByProject.value, [current.id]: value.trash_cleanup_days };
      showReadFeedback(false);
    } catch (reason) {
      if (project()?.id === current.id) showReadFeedback(false, errorText(reason));
    }
  }
  // An open Select listbox or inspector status menu: Kerf popovers in the top layer (@kerfjs/ui beta.106).
  const openMetadataPopup = () =>
    document.querySelector<HTMLElement>(
      'kui-select [popover]:popover-open, [data-inspector-status-menu] > [role="menu"]:popover-open',
    ) ?? undefined;
  function beginLocalTicketMutation() {
    // A refresh may already have passed the barrier and be waiting on an older
    // ticket snapshot. Invalidate that active-project response before applying
    // optimistic rows; later refreshes still wait for the mutation to settle.
    projectRefresh.invalidate();
    const release = localTicketMutationBarrier.begin();
    workerDetailRefresh?.invalidate();
    return release;
  }
  function beginLocalTicketCreation() {
    const release = beginLocalTicketMutation();
    return async () => {
      await new Promise<void>((next) =>
        requestAnimationFrame(() => {
          next();
        }),
      );
      await waitForTicketMotionSettled();
      release();
    };
  }
  const announcerController = createAnnouncerController(projects);
  const clientNotifications = createClientNotifications({
    api: (current) => new Api(current.apiPath),
    present: (current, item) => {
      presentClientNotification(current, item, {
        paused: notificationsPaused.value,
        visible: document.visibilityState === 'visible',
        focused: document.hasFocus(),
        sendSystem: sendSystemNotification,
        toast: showToast,
      });
    },
  });
  // Server-pushed per-store live state that glance surfaces bind to (HS2-JTTQMY).
  const liveStates = createLiveStateStore();
  // Cross-server tabs keep their own snapshots (HS2-4R99XY); the Live section reads both through one lookup.
  const remoteLiveStates = createRemoteLiveStates();
  const sidebarLiveStates = projectLiveStates(liveStates, remoteLiveStates);
  // This Computer's host data stays local even when the selected project or Stats scope is remote.
  const localHostTarget = (open = projects.peek(), scope = statsProjectId.peek()) => {
    const scoped = open.find((item) => item.id === scope);
    return scoped && !isRemoteProjectId(scoped.id) ? scoped : open.find((item) => !isRemoteProjectId(item.id));
  };
  const hostHealth = createHostHealthResource(() => new Api(localHostTarget()?.apiPath ?? ''));
  // A cross-server tab reads its own server's health (HS2-K4DY5G); the sidebar picks per project.
  const remoteHostHealth = createRemoteHostHealth();
  // HS2-DWH09K: the host's AI provider allowances for Host Stats, read like host health: once, then
  // only on `provider_usage` events and stream resyncs. A remote tab reads its own server's.
  const providerUsage = createProviderUsageResource(() => new Api(localHostTarget()?.apiPath ?? ''));
  const remoteProviderUsage = createRemoteProviderUsage();
  const sidebarHostHealth = projectHostHealth(
    {
      get value() {
        return hostHealth.state.value.snapshot;
      },
    },
    remoteHostHealth,
  );
  const serverProtocolNotices = createServerProtocolNotices();
  // HS2-BR87BQ: channel sockets share one browser socket per web host, across tabs through the
  // change-stream SharedWorker, under the legacy stream's cross-tab adoption gate (docs/40 §40.20).
  const openChannelSocket = createChannelSocketSharing({
    mode: channelSocketSharingMode(changeStreamWorkerEnabled(), changeStreamSharedWorkerEnabled()),
  });
  // Channel long polls take the origin's four direct-poll slots, so a fallback never fills the
  // browser's HTTP/1.1 connections (HS2-BR87BQ, HS2-GDF4ZJ).
  const channelPollSlots = new DirectPollSlots();
  const realtimeChannels = createRealtimeChannels((apiPath) => new Api(apiPath, '', { trackBusy: false }), {
    openSocketUrl: openChannelSocket,
    pollSlots: channelPollSlots,
    reportProtocol: (apiPath, channel, incompatible) => {
      serverProtocolNotices.report(apiPath, channel, incompatible);
    },
    // The web host names the client build it serves on each channel welcome (HS2-00JF6R).
    onClientBuild: noteHostClientBuild,
  });
  realtimeChannelsRef.current = realtimeChannels;
  const createProjectCpuFeed = (apiPath: string) => {
    const poll = () => createHostCpuFeed(() => new Api(apiPath, '', { trackBusy: false }));
    return apiPath ? createChannelHostCpuFeed(() => realtimeChannels.get(apiPath, 'host'), poll) : poll();
  };
  const sidebarCpu = createSidebarHostCpu(createProjectCpuFeed);
  const sidebarHardware = createSidebarHostFeed((apiPath) =>
    createChannelHostHardwareFeed(
      () => realtimeChannels.get(apiPath, 'host'),
      () => createHostPollFeed(new Api(apiPath, '', { trackBusy: false }).hostHardware),
    ),
  );
  const hostGaugesShown = signal(false);
  const pageVisible = signal(document.visibilityState !== 'hidden');
  const jobsClockTimer = createTurnClock(
    () =>
      pageVisible.value &&
      (viewMode.value === 'list' ||
        viewMode.value === 'board' ||
        viewMode.value === 'workers' ||
        Boolean(selectedTicket.value) ||
        readerOpen.value ||
        linkedReaderStack.value.length > 0) &&
      (viewMode.value === 'workers'
        ? projects.value.map((item) => item.id)
        : [selectedProjectId.value, ...linkedReaderStack.value.map((frame) => frame.projectId)]
      ).some((id) =>
        jobs.resources.value[id]?.state.value.page?.jobs.some(
          (job) =>
            (job.eta && job.liveness !== 'finished') ||
            ((viewMode.value === 'board' || viewMode.value === 'workers') && jobHasStarted(job)),
        ),
      ),
    () => {
      jobsClock.value++;
    },
    30_000,
  );
  const disposeJobsClock = effect(() => {
    jobsClockTimer.sync();
  });
  const disposeJobsInteractions = wireJobs(document.body, (id) => jobs.resources.peek()[id], showToast, {
    select: selectJob,
    selected: () => {
      const current = selectedJob.peek();
      return (
        current && {
          projectId: current.projectId,
          id: current.group.lead.id,
          members: current.group.members.map((member) => member.id),
        }
      );
    },
  });
  // Disk choices for host health (HS2-NHK8V8): saved through the same server, then the snapshot re-read.
  const hostDisks = createHostDiskChoices(
    () => new Api(localHostTarget()?.apiPath ?? ''),
    hostHealth.refresh,
    showToast,
  );
  // Render-only clock that ages the Live section's rates and times while live state exists; it never
  // issues a request (HS2-F788GW).
  const liveClock = signal(Date.now());
  const liveClockTimer = createTurnClock(
    () => liveStates.states.peek().size > 0 || hostGaugesShown.peek(),
    () => {
      liveClock.value = Date.now();
    },
    30_000,
  );
  effect(() => {
    if (hostGaugesShown.value || liveStates.states.value.size > 0 || liveClockTimer.running()) liveClockTimer.sync();
  });
  const sidebarHostGauges = (current: Project) => {
    if (!featureOn('live-activity')) return undefined;
    const remote = isRemoteProjectId(current.id);
    const health = remote ? remoteHostHealth.reading(current.id) : hostHealth.state.value;
    const now = Math.max(liveClock.value, Date.now());
    return hostGaugeReadings(
      health,
      sidebarCpu.reading(current.apiPath),
      remote ? (current.remoteHost ?? 'Remote host') : 'This Computer',
      now,
      sidebarHardware.reading(current.apiPath),
      // HS2-A7E4H1: the per-core meter keeps this host's layout while a newly selected feed warms up.
      sidebarCpu.coreLayout(sidebarCpuHostKey(current.id)),
    );
  };
  const sidebarProviderAllowances = (current: Project) => {
    if (!featureOn('live-activity')) return undefined;
    const state = isRemoteProjectId(current.id) ? remoteProviderUsage.reading(current.id) : providerUsage.state.value;
    // The live clock ages "as of" and reset times while the gauges show; it issues no request.
    const now = Math.max(liveClock.value, Date.now());
    return { ...(state?.snapshot ? allowanceSummary(state.snapshot, now) : {}), error: state?.error };
  };
  // The compact CI chip's `CI · 1:05` face moves each second (HS2-505PHC): a second render-only clock,
  // running only while the page and sidebar show (the section is always compact, HS2-D1QK9S) and the selected project's
  // newest `main` run is running with a known start. It writes the same clock and never issues a request.
  // A run reported running so long ago that it is stale stops the clock (HS2-CC7TCB).
  const ciChipClockRunning = () =>
    liveCiClockRunning(
      sidebarLiveStates.forProject(selectedProjectId.value),
      { visible: pageVisible.value && sidebarVisible.value },
      liveClock.value,
    );
  const ciChipClockTimer = createTurnClock(
    ciChipClockRunning,
    () => {
      liveClock.value = Date.now();
    },
    1_000,
  );
  // Tracks the same signals, so the clock starts and stops as soon as any of them changes.
  effect(() => {
    if (ciChipClockRunning() || ciChipClockTimer.running()) ciChipClockTimer.sync();
  });
  // Standby (HS2-EQVZTZ): the idle-entered night display over the same live state; its settings are
  // machine-wide on the server the active project talks to.
  /** Set once the Stats glance exists: a stream resync re-reads the Overnight history while Stats shows. */
  const statsOvernight: { resync?: () => Promise<void> } = {};
  // Every open tab's stores, remote ones labelled with their host (HS2-RVQ2J5, HS2-0YFJ1C).
  const workspaceLiveStates = allProjectLiveStates(
    liveStates,
    remoteLiveStates,
    (projectId) => projects.value.find((item) => item.id === projectId)?.remoteHost,
  );
  const standby = createStandbyController({
    notify: showToast,
    liveStates: workspaceLiveStates,
    openProjectIds: () => projects.value.map((item) => item.id),
    // Machine-wide: this computer's server, even while a remote tab is selected (HS2-N3QBVG).
    api: () => {
      const source = machineSettingsProject(projects.value, project());
      return source ? new Api(source.apiPath, '', { trackBusy: false }) : undefined;
    },
    // The away digest (HS2-JJ9RYN): host rows from the pushed host health; completions read once on exit.
    hostHealth: () => hostHealth.state.value.snapshot,
    completions: async (projectIds) => {
      const reports = await Promise.all(
        projects
          .peek()
          .filter((item) => projectIds.includes(item.id))
          .map((item) =>
            new Api(item.apiPath, '', { trackBusy: false }).checkoutConfidenceReport(item.id).catch(() => undefined),
          ),
      );
      return reports.filter((report) => report !== undefined);
    },
    // HS2-ZTRF4Q: each store's recorded tokens across the whole standby window. Any failed read makes the
    // total unknown to the digest, which then falls back to what the pushed snapshots saw.
    windowTokens: async (stores, sinceMs, untilMs) => {
      const byProject = new Map(projects.peek().map((item) => [item.id, item]));
      const totals = await Promise.all(
        stores.map(({ projectId, store }) => {
          // HS2-C5XSRH: a remote tab's store is read through that tab's bridge path with its native id.
          const item = byProject.get(projectId),
            native = projectStoreId(projectId, store);
          return item && native !== undefined
            ? new Api(item.apiPath, '', { trackBusy: false })
                .storeLiveTokens(native, sinceMs, untilMs)
                .catch(() => undefined)
            : Promise.resolve(undefined);
        }),
      );
      if (totals.some((total) => total === undefined || !total.complete)) return undefined;
      // HS2-9V4CGN: the cost stands only when every store reported it and priced all its usage.
      const priced = totals.every((total) => total?.cost_usd !== undefined && total.unpriced_tokens === 0);
      return {
        tokens: totals.reduce((sum, total) => sum + (total?.tokens ?? 0), 0),
        costUsd: priced ? totals.reduce((sum, total) => sum + (total?.cost_usd ?? 0), 0) : null,
      };
    },
  });
  // App Settings › Features (HS2-3GJZGG): the machine-wide feature-area choices of the server the
  // active project talks to, kept current by `feature_settings` events.
  const featureAreas = createFeatureAreasController({
    notify: showToast,
    // Machine-wide: this computer's server, even while a remote tab is selected (HS2-N3QBVG).
    api: () => {
      const source = machineSettingsProject(projects.value, project());
      return source ? new Api(source.apiPath, '', { trackBusy: false }) : undefined;
    },
  });
  let standbySettingsServer: string | undefined;
  effect(() => {
    const source = machineSettingsProject(projects.value, project());
    if (!source) return;
    // Keyed by the source, not the URL origin: remote tabs share this computer's origin (HS2-N3QBVG).
    const server = machineSettingsKey(source, window.location.href);
    if (server === standbySettingsServer) return;
    standbySettingsServer = server;
    queueMicrotask(() => {
      void standby.refreshSettings();
      void featureAreas.refresh();
    });
  });
  // A restarted host forgets every project session; reopen a local project's root as a reload
  // would, or a remote-binding checkout through the host's reviewed remote open (HS2-NEABX6), then
  // retry its stream at once so its resync re-reads everything (HS2-6DPA11).
  const projectSessionRecovery = createProjectSessionRecovery<Project>({
    reopen: (lost) =>
      reopenProjectSession(lost, {
        local: async (root) => {
          const opened = await openProjectFetch(root);
          return opened.ok ? { ok: true, id: opened.project.id } : { ok: false, error: opened.error };
        },
        remote: async (bindingId, checkoutId) => ({
          ok: true,
          id: (await desktopRemoteOpen(bindingId, checkoutId)).id,
        }),
      }),
    recovered: (lost) => {
      wakeChangeStreamRef.current?.(lost.id);
    },
    failed: (lost, error) => {
      showToast(`Could not reconnect ${lost.name} after the host restarted: ${error}`);
    },
  });
  const {
    syncProjectChangeStreams,
    wakeProjectChangeStream,
    dispose: disposeProjectChangeStreams,
  } = createProjectChangeStreamsController({
    openChannelSocket,
    channelPollSlots,
    projects,
    project,
    shellMode,
    statsProjectId,
    localTicketMutationBarrier,
    localTicketChangeAcknowledgements,
    projectTabRefresh,
    turnStreamEvents,
    conversationPersistence,
    updateConversation,
    deliverConversationActivity,
    refreshDriveConnections,
    refreshPermissions,
    refreshAdvisoryClaim: (current, connection, nativeId) =>
      advisoryClaimResource.refreshMatching(current.id, connection, nativeId),
    serverResolvedPermission,
    permissionRulesChanged,
    applyTerminalRenamed,
    refreshTerminalDashboard,
    refreshProviderOutbox,
    refreshCommands,
    refreshCustomViews,
    refreshRepositoryStatus,
    loadConfidenceReport,
    loadPhaseReport: (target: Project) => loadPhaseReport(target),
    loadAnalytics,
    refreshClientNotifications: clientNotifications.refresh,
    removeClientNotifications: clientNotifications.removeProject,
    // The Announcer is an optional feature area: off, nothing is narrated or spoken (HS2-3GJZGG).
    onActivity: (...args: Parameters<typeof announcerController.onActivity>) => {
      if (featureOn('announcer')) announcerController.onActivity(...args);
    },
    // HS2-E0QB55: a refused first turn moves to the next provider before it shows as a failure.
    claimTurnEvent: (envelope) =>
      automaticTicketGrouping.claimTurnEvent(envelope) || driveConversations.claimTurnEvent(envelope),
    loadRepositorySize,
    loadTicketStoreSync: ticketStoreSync.load,
    refreshMilestoneRegistry,
    milestoneRiskChanged: (target) => {
      if (isMilestoneWorkspaceOpen(target)) void milestoneRegistry.refresh(target);
    },
    orchestrationChanged: (target) => {
      orchestrationSurfaceRef.current?.changed(target);
      orchestrationView.sessionsChanged(target.id);
    },
    // HS2-PV2F9H: another client or the CLI changed the automation rules or the Group new tickets
    // switch; reread them quietly while Settings › Automation shows for that project.
    automationChanged: (target) => {
      const current = project();
      if (
        viewMode.value !== 'settings' ||
        settingsCategory() !== 'automation' ||
        current?.id !== target.id ||
        current.apiPath !== target.apiPath
      )
        return;
      void Promise.all([
        refreshTicketCreationSettings(current, true),
        settingScopes.refresh(current.id, AUTOMATION_SCOPED_KEYS, true),
        automationRules.refresh(current),
        automationBuiltIns.refresh(current),
      ]);
    },
    milestonesChanged: (target) => {
      refreshMilestoneRegistry(target);
      const current = settingsMilestoneProject();
      if (current?.id === target.id && current.apiPath === target.apiPath) {
        void milestoneSettings.refresh(current);
        void milestoneWorkFocus.refresh(current);
      }
      const focused = milestoneFocusProject.peek();
      if (focused?.id === target.id && focused.apiPath === target.apiPath) {
        void milestoneSettings.refresh(focused);
        if (milestoneSettings.view(focused).listing?.pinned_ids.length) void milestoneRegistry.refresh(focused);
      }
      if (project()?.id === target.id && viewMode.value === 'settings' && settingsCategory() === 'project-general') {
        void projectTimeZoneSettings.reconcile(target.id);
        void settingScopes.refresh(target.id, [TIME_ZONE_KEY], true);
      }
    },
    reloadTicketGroups: (target) =>
      Promise.all([
        ticketGroups.reloadGroups(target),
        // Project Settings › Ticket groups follows registry changes from any client (HS2-GXKX1Q).
        viewMode.value === 'settings' && settingsCategory() === 'groups' && project()?.id === target.id
          ? ticketGroupSettings.refresh()
          : undefined,
      ]).then(() => undefined),
    liveStates,
    remoteLiveStates,
    hostHealth,
    remoteHostHealth,
    providerUsage,
    remoteProviderUsage,
    jobs,
    driveContext,
    launchAvailability,
    standbySettings: { applyEvents: standby.applySettingsEvents, resync: standby.resyncSettings },
    featureSettings: { applyEvents: featureAreas.applyEvents, resync: featureAreas.resync },
    browserGrants,
    remoteSessionChanged: recheckRemoteAccess,
    pairingRequests,
    onStreamHealth: (projectId, live) => {
      standby.streamHealth(projectId, live);
      remoteStreamHealth(projectId, live);
      if (live === false) providerQueue.disconnected(projectId);
      // A live stream proves the project's session is back, ending any lost episode (HS2-QKYMNJ).
      if (live === true) projectSessionRecovery.confirmed(projectId);
      if (live === undefined) {
        providerQueue.forget(projectId);
        projectSessionRecovery.forget(projectId);
      }
    },
    realtimeChannels,
    projectSessionLost: (lost) => {
      projectSessionRecovery.lost(lost);
    },
    providerQueue,
    liveHistory: { resync: () => statsOvernight.resync?.() ?? Promise.resolve() },
  });
  wakeChangeStreamRef.current = wakeProjectChangeStream;
  // The network came back: every stream backing off retries now instead of waiting out its delay.
  const wakeChangeStreamsOnline = () => {
    wakeProjectChangeStream();
  };
  window.addEventListener('online', wakeChangeStreamsOnline);
  const {
    feedbackDelivery,
    deliveredNotes,
    chooseFeedbackSession,
    dismissFeedbackDelivery,
    attachmentEpochs,
    restoreTicketDraft,
    clearConflictRecoveryCopy,
    cancelConflictedFieldSave,
    resolveLinkedReaderConflict,
    flushTicketDrafts,
    flushSelectedTicketEdits,
    captureTicketDraftRecovery,
    updateSelected,
    dismissFeedbackRequest,
    history,
    updateSelectedTracked,
    detailsAutosave,
    readerDetailsAutosave,
    noteAutosave,
    readerNoteAutosave,
    blockedReasonAutosave,
    readerBlockedReasonAutosave,
    titleAutosave,
    linkedReaderFrame,
    linkedReaderAutosaves,
    replaceLinkedReaderFrame,
    refreshLinkedCodeReview,
    linkedReaderSaves,
    flushLinkedReader,
    selectedRows,
    restoreTrashedTickets,
    knownTicketRows,
    executeBulkTicketAction,
    openEmptyTrash,
    emptyTrash,
    openBulkTicketDialog,
    copySelection,
    pasteSelection,
    copyDraggedTickets,
    isEditableEvent,
    ticketWorkAreaFocused,
    ordinaryTextSelected,
    timeline,
    timelineUsage,
    refreshTicketUsage,
    notes,
    attachmentContext: ticketAttachmentContext,
    duplicateTargetFor,
    resolveDuplicateTargetFor,
    addAttachments,
    selectionOrder,
    rangeOrder,
    presentTicket,
    reconcileWorkerSelection,
    cancelTicketDrafts,
    selectTickets,
    openTicketReader,
    closeNotWorking,
    presentNotWorkingDialog,
    openNotWorking,
    closeTicketCloseDialog,
    openTicketClose,
    setTicketCloseReason,
    searchTicketCloseTargets,
    submitTicketClose,
    openDuplicateTarget,
    openFollowUpComposer,
    followUpSource,
    addNotWorkingFiles,
    openTicketComposer,
    resetTicketComposer,
    addNewTicketFiles,
    submitNewTicket,
    submitNotWorking,
  } = createTicketWorkflows({
    pendingTicketReader: pendingTicketReaderControl,
    confirm: (options) => confirmation.request(options),
    openRemoteHostCheckout: (bindingId, checkoutId) =>
      projectLifecycleController.openRemoteHostCheckout(bindingId, checkoutId),
    remoteHostCheckoutName: (bindingId, checkoutId) =>
      projectLifecycleController.remoteHostCheckoutName(bindingId, checkoutId),
    state: {
      get blockedReasonDraftBase() {
        return blockedReasonDraftBase;
      },
      set blockedReasonDraftBase(value) {
        blockedReasonDraftBase = value;
      },
      get bulkTicketKeys() {
        return bulkTicketKeys;
      },
      set bulkTicketKeys(value) {
        bulkTicketKeys = value;
      },
      get clipboard() {
        return clipboard;
      },
      set clipboard(value) {
        clipboard = value;
      },
      get detailsDraftBase() {
        return detailsDraftBase;
      },
      set detailsDraftBase(value) {
        detailsDraftBase = value;
      },
      get detailsEditGeneration() {
        return detailsEditGeneration;
      },
      set detailsEditGeneration(value) {
        detailsEditGeneration = value;
      },
      get noteDraftBase() {
        return noteDraftBase;
      },
      set noteDraftBase(value) {
        noteDraftBase = value;
      },
      get readerBlockedReasonDraftBase() {
        return readerBlockedReasonDraftBase;
      },
      set readerBlockedReasonDraftBase(value) {
        readerBlockedReasonDraftBase = value;
      },
      get readerDetailsDraftBase() {
        return readerDetailsDraftBase;
      },
      set readerDetailsDraftBase(value) {
        readerDetailsDraftBase = value;
      },
      get readerDetailsEditGeneration() {
        return readerDetailsEditGeneration;
      },
      set readerDetailsEditGeneration(value) {
        readerDetailsEditGeneration = value;
      },
      get readerNoteDraftBase() {
        return readerNoteDraftBase;
      },
      set readerNoteDraftBase(value) {
        readerNoteDraftBase = value;
      },
      get ticketSelectionAnchor() {
        return ticketSelectionAnchor;
      },
      set ticketSelectionAnchor(value) {
        ticketSelectionAnchor = value;
      },
      get titleDraftBase() {
        return titleDraftBase;
      },
      set titleDraftBase(value) {
        titleDraftBase = value;
      },
    },
    CLOSED_NOT_WORKING_TARGET,
    projects,
    selectedProjectId,
    tickets,
    workerDetails,
    ticketRowsByProject,
    ticketCountsByProject,
    selectedTicket,
    selectedTicketKeys,
    selectedCorruptKey,
    selectedView,
    ticketCollectionState,
    loading,
    error,
    attachmentMessage,
    inspectorTab,
    inspectorVisible,
    readerTab,
    readerOpen,
    linkedReaderStack,
    detailsMode,
    detailsDraft,
    readerDetailsMode,
    readerDetailsDraft,
    titleEditingSurface,
    titleDraft,
    blockedReasonEditing,
    blockedReasonDraft,
    readerBlockedReasonEditing,
    readerBlockedReasonDraft,
    editingNoteId,
    readerEditingNoteId,
    noteDraft,
    readerNoteDraft,
    fieldConflict,
    fieldConflictResolution,
    readerInlineFeedbackReplies,
    readerFeedbackChoiceSelections,
    readerFeedbackChoiceAnchors,
    codeReview,
    codeReviewLoading,
    codeReviewMessage,
    expandedCodeReviewCommits,
    duplicateBacklinkState,
    ticketUsageState,
    resolvedDuplicateTargets,
    ticketCloseDialog,
    ticketLinkChoice,
    bulkTicketDialog,
    notWorkingTarget,
    notWorkingNote,
    notWorkingFiles,
    notWorkingUnrestoredFiles,
    notWorkingScreening,
    notWorkingSubmitting,
    notWorkingError,
    composerExpanded,
    composerTitle,
    composerDetails,
    composerCategory,
    composerUpNext,
    composerPriority,
    composerMilestone,
    composerBacklog,
    composerSource,
    lastTicketSourceByProject,
    composerAttachments,
    composerUnrestoredAttachments,
    composerAttachmentMessage,
    composerAttachmentError,
    composerScreening,
    composerSubmitting,
    histories,
    mutationGenerations,
    committedTickets,
    singleTicketMutationSequencer,
    bulkTicketMutationSequencer,
    localTicketChangeAcknowledgements,
    pendingCreatedTickets,
    project,
    api,
    defaultProvider,
    newTicketSource,
    capabilitiesFor,
    canUseAttachments,
    canStageNewTicketAttachments,
    ticketSnapshot,
    visibleTickets,
    projectTabTicketRows,
    contextTicketRows: ticketActionContextRows,
    viewOnlySelectionKeys: () => new Set(viewMode.value === 'workers' ? Object.keys(workerDetails.value) : []),
    contextTicketRowsChanged: (target, keys) => {
      milestoneMemberRows.reload(target);
      if (project()?.id === target.id)
        for (const key of keys) if (workerDetails.value[key]) workerDetailRefresh?.reload(key);
    },
    projectTicketCounts,
    suppressBulkTicketMotion,
    beginBulkBoardRefill,
    finishBulkBoardRefill,
    publishOptimisticTicketRows,
    beginLocalTicketMutation,
    beginLocalTicketCreation,
    refreshProject,
    refreshTicketCollection,
    refreshCodeReview,
    selectTicketView,
    scheduleClaimLeaseExpiry,
    scheduleProjectSessionPersistence,
    persistWorkspacePreferences,
    showToast,
    showFieldConflict,
    reconcileRefreshedSelected,
    openTicketLinkMatch,
    presentTicketReaderDialog,
    beginDetailsEdit,
    revealTicketInspector: revealInspectorOverlay,
    activeTicketSurface,
    draftScope,
    ago,
    composerOpened: (projectId) => {
      minimizedComposerControls.opened(projectId);
    },
    beginBulkUpdateProgress: bulkUpdateActivities.begin,
    feedbackSessionTitle: (projectId, session) => {
      const owner = projects.value.find((item) => item.id === projectId);
      if (!owner) return session.tool ? aiToolLabel(session.tool) : undefined;
      return feedbackSessionLabel(session, feedbackSessionContext(owner)).title || undefined;
    },
  });
  // Minimizing ticket readers without closing them (HS2-Q8WF64).
  const minimizedReaderControls = createMinimizedReaders({
    noteWindows,
    minimizedReaders,
    linkedReaderStack,
    linkedReaderAutosaves,
    selectedProjectId,
    projects,
    project: () => project(),
    selectedTicket,
    readerOpen,
    readerTab,
    workspaceReaderEdit: () => ({
      detailsMode: readerDetailsMode.value,
      detailsDraft: readerDetailsDraft.value,
      detailsBase: readerDetailsDraftBase,
      detailsGeneration: 0,
      editingNoteId: readerEditingNoteId.value,
      noteDraft: readerNoteDraft.value,
      noteBase: readerNoteDraftBase,
      noteGeneration: 0,
      blockedReasonEditing: readerBlockedReasonEditing.value,
      blockedReasonDraft: readerBlockedReasonDraft.value,
      blockedReasonBase: readerBlockedReasonDraftBase,
      blockedReasonGeneration: 0,
      composingNote: composingNote.value,
      newNoteDraft: composingNote.value ? newNoteDraft.value : '',
      inlineFeedbackReplies: readerInlineFeedbackReplies.value,
      feedbackChoiceSelections: readerFeedbackChoiceSelections.value,
    }),
    resetWorkspaceReader: () => {
      const ticket = selectedTicket.value;
      readerDetailsAutosave.cancel();
      readerNoteAutosave.cancel();
      readerBlockedReasonAutosave.cancel();
      readerDetailsEditGeneration += 1;
      readerDetailsMode.value = 'preview';
      readerDetailsDraft.value = ticket?.details ?? '';
      readerDetailsDraftBase = ticket?.details ?? '';
      readerEditingNoteId.value = undefined;
      readerNoteDraft.value = '';
      readerNoteDraftBase = '';
      readerBlockedReasonEditing.value = false;
      readerBlockedReasonDraft.value = ticket?.blocked_reason ?? '';
      readerBlockedReasonDraftBase = ticket?.blocked_reason ?? '';
      readerInlineFeedbackReplies.value = {};
      readerFeedbackChoiceSelections.value = {};
      readerFeedbackChoiceAnchors.clear();
      // The composer moved to the minimized frame, so the workspace never submits it a second time.
      composingNote.value = false;
      newNoteDraft.value = '';
      if (titleEditingSurface.value === 'reader') titleEditingSurface.value = undefined;
      scheduleProjectSessionPersistence();
    },
    flushDraftInputs,
    flushWorkspaceReader: async () => {
      const results = await Promise.all([
        titleAutosave.flush(),
        readerDetailsAutosave.flush(),
        readerNoteAutosave.flush(),
        readerBlockedReasonAutosave.flush(),
      ]);
      return results.every(Boolean);
    },
    flushLinkedReader,
    replaceLinkedReaderFrame,
    feedbackResponseDrafts,
    capabilitiesFor,
    fetchTicket: async (owner, qualifiedId) =>
      (await new Api(owner.apiPath).checkoutTicket(owner.id, qualifiedId)).ticket,
    presentTicketReaderDialog,
    readerDialog,
    confirm: (options) => confirmation.request(options),
    showToast,
    storage: () => (typeof localStorage === 'undefined' ? undefined : localStorage),
    newId: browserRandomId,
    openMinimizedMenu: () => {
      const menu = document.querySelector<HTMLElement>('[data-minimized-tickets-control="menu"]');
      if (menu) openPopupMenu(menu);
    },
  });
  // Minimizing the new-ticket composer into the same control (HS2-3JR0ZH).
  const minimizedComposerControls = createMinimizedComposer({
    minimizedComposers,
    selectedProjectId,
    composerExpanded,
    submitting: () => composerSubmitting.value,
    draft: () => ({
      title: composerTitle.value,
      details: composerDetails.value,
      milestone: composerMilestone.value,
      attachmentCount: composerAttachments.value.length + composerUnrestoredAttachments.value.length,
    }),
    flushDraftInputs,
    openComposer: () => {
      openTicketComposer();
    },
    discardComposer: () => {
      resetTicketComposer();
    },
    persistSession: persistProjectSessionNow,
    composerPanel: () => quickTicketComposerPanel(document),
    composerHidden: () => quickTicketComposerHidden(document),
    storage: () => (typeof localStorage === 'undefined' ? undefined : localStorage),
  });
  // Every minimized dialog kind behind the one Minimized control (HS2-3JR0ZH, HS2-Y1MACR).
  const minimizedDialogs = createMinimizedDialogs({
    kinds: [
      minimizedReaderControls.kind,
      minimizedComposerControls.kind,
      createMinimizedPromptsKind({
        questions: haltedSessionsController.minimized,
        restoreQuestions: haltedSessionsController.restore,
        permissions: () => {
          trackReactiveRead(permissionRevision.value);
          return permissionInbox.minimized();
        },
        restorePermissions: (keys) => {
          let restored = false;
          for (const key of keys) restored = permissionInbox.restoreMinimized(key) || restored;
          if (!restored) return false;
          updatePermissionTimer();
          permissionRevision.value += 1;
          return true;
        },
      }),
    ],
    selectedProjectId,
    confirm: (options) => confirmation.request(options),
    openMinimizedMenu: () => {
      const menu = document.querySelector<HTMLElement>('[data-minimized-tickets-control="menu"]');
      if (menu) openPopupMenu(menu);
    },
    // Workspace Grid, Stats and Systems list every open project's minimized items (HS2-G5AD9Z).
    crossProject: () => shellMode.value !== 'project',
    projects: () => minimizedProjectHeadings(projects.value),
    openProject: async (projectId) => {
      if (!projects.value.some((item) => item.id === projectId)) return false;
      // Leave the dashboard first: from a project's Stats, selecting another tab would keep Stats.
      setShellMode('project');
      if (minimizedProjectIds.value.includes(projectId)) restoreMinimizedProject(projectId);
      else selectProjectTab(projectId);
      if (shellMode.value !== 'project' || selectedProjectId.value !== projectId) return false;
      // The project page renders before its dialog presents over it.
      await new Promise<void>((resolve) => {
        nextFrames(resolve);
      });
      return true;
    },
  });
  /** The Minimized control's commands and the minimize shortcut across every kind. */
  const minimizedControls = {
    minimize: minimizedReaderControls.minimize,
    restore: minimizedDialogs.restore,
    restoreAll: minimizedDialogs.restoreAll,
    closeAll: minimizedDialogs.closeAll,
    toggle: (activeReaderId: string | undefined, composerOpen = false) => {
      // A phone has no Minimize: Back closes a pushed reader and its drafts stay in the draft store
      // (HS2-AZTESX decision 2). The shortcut still restores readers minimized on a desktop.
      if (activeReaderId && !viewportMobile.value) void minimizedReaderControls.minimize(activeReaderId);
      else if (activeReaderId) return;
      // A composer still animating closed after a minimize is not open; the command restores it.
      else if (composerOpen && composerExpanded.value) void minimizedComposerControls.minimize();
      else minimizedDialogs.restoreOrList();
    },
  };
  // A linked reader frame's own ticket, project, and Code Review for reader edits (HS2-NXSMC7).
  const linkedReaderSubject = createLinkedReaderSubjects({
    linkedReaderStack: () => linkedReaderStack.value,
    projects: () => projects.value,
    refreshCodeReview: refreshLinkedCodeReview,
    replaceFrame: replaceLinkedReaderFrame,
  });
  /** The app-level Choose/Start an AI Session prompt for a saved human note (HS2-6RXBS9, HS2-5MCAKY). */
  /** How a project's AI sessions are named: tab titles, project, and claimed tickets (HS2-5MCAKY). */
  function feedbackSessionContext(owner: Project) {
    const rows = owner.id === selectedProjectId.value ? tickets.value : (ticketRowsByProject.value[owner.id] ?? []);
    return {
      projectName: owner.name,
      terminals: terminalGroups.value.find((group) => group.projectId === owner.id)?.sessions ?? [],
      chats: terminalDrawerChatsByProject.value[owner.id] ?? [],
      claims: rows.flatMap((ticket) =>
        ticket.claimed_by ? [{ worker: ticket.claimed_by, slug: ticket.slug, title: ticket.title }] : [],
      ),
      toolLabel: aiToolLabel,
    };
  }
  /** HS2-XG3RP6: the inspector's "Sent to …" notice for the ticket's last delivered note. */
  function noteDeliveryNotice(ticket: Pick<WireTicketRow, 'qualified_id'>) {
    const delivered = deliveredNotes.value[ticket.qualified_id],
      owner = delivered && projects.value.find((item) => item.id === delivered.projectId);
    if (!delivered || !owner || (delivered.delivery.status !== 'sent' && delivered.delivery.status !== 'queued'))
      return undefined;
    const { delivery } = delivered;
    return feedbackDeliveryNotice(
      delivery,
      feedbackSessionLabel(
        { id: delivery.connection_id, tool: delivery.tool ?? '', worker: delivery.worker },
        feedbackSessionContext(owner),
      ).title || 'the AI session',
    );
  }
  function noteDeliveryPopup(): SafeHtml | undefined {
    const pending = feedbackDelivery.value,
      owner = pending && projects.value.find((item) => item.id === pending.projectId);
    if (!pending || !owner || (pending.delivery.status !== 'choose' && pending.delivery.status !== 'start')) return;
    const context = feedbackSessionContext(owner);
    return (
      <NoteDeliveryPopup
        prompt={{
          key: `note-delivery:${pending.delivery.note_id}`,
          ticketId: pending.ticketId,
          slug: pending.slug,
          title: pending.title,
          projectName: owner.name,
          kind: pending.delivery.status,
          lastSessionGone: Boolean(pending.delivery.fallback_from),
          sessions:
            pending.delivery.status === 'choose'
              ? pending.delivery.sessions.map((session) => ({
                  id: session.id,
                  ...feedbackSessionLabel(session, context),
                }))
              : [],
        }}
      />
    );
  }
  /** Start an AI session in the note's own project; the prompt can be answered from any tab (HS2-6RXBS9). */
  function startFeedbackSession() {
    const owner = feedbackDelivery.value?.projectId;
    dismissFeedbackDelivery();
    if (owner && owner !== selectedProjectId.value) selectProjectTab(owner);
    void toggleSidebarDrive();
  }
  const projectTeardown = createProjectTeardown({
    projects,
    selectedProjectId,
    statsProjectId,
    projectRestoreFailures,
    selectedProjectRestoreRoot,
    terminalDrawerVisible,
    commandDialogId,
    commandSettingsEditingId,
    commandDefinitions,
    commandRuns,
    readerOpen,
    linkedReaderStack,
    disposeMinimizedReaders: (ids) => {
      minimizedDialogs.disposeProjects(ids);
    },
    disposeTicketNoteWindow: (id) => {
      noteWindows.close(id);
    },
    projectRecords: [
      ticketRowsByProject,
      ticketCursorsByProject,
      boardPagesByProject,
      ticketCountsByProject,
      ticketTrendByProject,
      projectProjectionById,
      customViewsByProject,
      terminalDrawerChatsByProject,
      terminalDrawerPendingByProject,
      terminalDrawerClosingByProject,
      commandSettingsDraftsByProject,
      commandSettingsMessagesByProject,
      commandSettingsExtraGroupsByProject,
    ],
    connectionRecords: [defaultProviders, driveConnectionsByProject, drivePendingByProject],
    histories,
    linkedReaderAutosaves,
    readerReturnFocus,
    readerClosing,
    readerApprovedClose,
    readerDetailsAutosave,
    readerNoteAutosave,
    readerBlockedReasonAutosave,
    projectTabRefresh,
    pendingCreatedTickets,
    projectsPendingActivation,
    warmProjects,
    forgetAiConfiguration: (id) => {
      aiConfigurationController.forgetAiConfiguration(id);
    },
    project: () => project(),
    resetTicketComposer: () => {
      resetTicketComposer();
    },
    activateOpenProject,
    refreshActivatedProject,
    currentRememberedProjectRoots,
    syncProjectChangeStreams,
    refreshProject: () => refreshProject(),
    refreshCommands,
    refreshCustomViews,
    refreshDriveConnections,
  });
  // A hoisted entry point: the project-close owner built earlier receives it as its teardown callback.
  function closeProjectIds(ids: readonly string[]) {
    const remainingMinimized = minimizedProjectIds.value.filter((id) => !ids.includes(id));
    if (remainingMinimized.length !== minimizedProjectIds.value.length) {
      minimizedProjectIds.value = remainingMinimized;
      saveMinimizedProjects(localStorage, remainingMinimized);
    }
    const placeholderTabs = ids.filter((id) => remotePlaceholderProjectId(id) !== undefined);
    for (const tabId of placeholderTabs) {
      // Closing a remote tab that is not open yet is the explicit forget (HS2-WNK73S).
      const placeholder = remoteReconnect.forget(remotePlaceholderProjectId(tabId)!);
      if (placeholder) void desktopRemoteForget(placeholder.bindingId, placeholder.checkoutId).catch(() => undefined);
      if (selectedProjectRestoreRoot.value === tabId) {
        selectedProjectRestoreRoot.value = '';
        const next = remoteReconnect.placeholders.value.at(0);
        if (!selectedProjectId.value && next) selectedProjectRestoreRoot.value = remotePlaceholderTabId(next.id);
      }
    }
    const projectIds = ids.filter((id) => !placeholderTabs.includes(id));
    for (const id of projectIds) {
      const remote = parseRemoteProjectId(id);
      if (remote) void desktopRemoteForget(remote.bindingId, remote.checkoutId);
    }
    if (projectIds.length) projectTeardown.closeProjectIds(projectIds);
  }

  async function queueAiCommand(command: CommandDefinition, current: Project) {
    if (!(defaultProvider()?.capabilities.create ?? true)) {
      error.value = 'The default ticket source does not support ticket creation.';
      return;
    }
    const client = new Api(current.apiPath),
      projectDefaults = aiDefaults.value,
      tools = aiTools.value,
      finishLocalCreation = beginLocalTicketCreation();
    try {
      const created = await client.createCheckoutTicket(current.id, customAiCommandTicket(command));
      localTicketChangeAcknowledgements.acknowledge(current.id, {
        store: created.connection_id,
        id: created.id,
        kind: 'created',
      });
      pendingCreatedTickets.register(current.id, created);
      if (project()?.id === current.id) {
        tickets.value = prependCreatedTicketRow(tickets.value, created);
        publishOptimisticTicketRows(current.id);
      }
      const notification = customAiCommandSignal(
        driveConnectionsByProject.value[current.id] ?? [],
        command,
        projectDefaults,
        tools,
      );
      const recordLaunch = (tool?: string) => {
        void recordCommandLaunch(current, command.id, {
          kind: 'ai',
          ticket_id: created.id,
          ticket_slug: created.slug,
          ...(tool ? { tool } : {}),
        });
      };
      if (!notification) {
        recordLaunch();
        showToast(`Queued ${created.slug}.`);
        return;
      }
      const { connection, selection } = notification;
      const start = beginConversation(connection.id, HOTSHEET_SKILL_SIGNAL);
      let notifiedTool: string | undefined;
      try {
        const updated = await client.sendToolTurn(
          connection.id,
          HOTSHEET_SKILL_SIGNAL,
          connection.session_id,
          selection,
          start.turnId,
        );
        notifiedTool = updated.tool;
        if (project()?.id === current.id)
          driveConnectionsByProject.value = {
            ...driveConnectionsByProject.value,
            [current.id]: (driveConnectionsByProject.value[current.id] ?? [])
              .filter((item) => item.id !== updated.id)
              .concat(updated),
          };
        showToast(`Queued ${created.slug} and notified ${aiToolLabel(updated.tool)}.`);
      } catch (reason) {
        const message = errorText(reason);
        updateConversation(connection.id, (state) => ({
          ...state,
          activeAssistantId: undefined,
          progress: undefined,
          error: message,
          messages: state.messages.map((item) =>
            item.id === state.activeAssistantId
              ? { ...item, status: 'failed', content: item.content || 'The Hot Sheet signal could not be sent.' }
              : item,
          ),
        }));
        showToast(`Queued ${created.slug}; ${aiToolLabel(connection.tool)} could not be notified.`);
      } finally {
        start.finish();
        recordLaunch(notifiedTool);
      }
    } catch (reason) {
      error.value = errorText(reason);
    } finally {
      await finishLocalCreation();
    }
  }
  /**
   * Run an AI command's configured action on the host (HS2-17Y2EC): it creates the command ticket and, for a
   * session action, claims it under the selected session and hands it off, recording the launch itself.
   */
  async function runAiCommandAction(command: CommandDefinition, current: Project) {
    if (!(defaultProvider()?.capabilities.create ?? true)) {
      error.value = 'The default ticket source does not support ticket creation.';
      return;
    }
    const finishLocalCreation = beginLocalTicketCreation();
    try {
      const result = await new Api(current.apiPath).runAiCommand(current.id, command.id),
        created = result.ticket;
      localTicketChangeAcknowledgements.acknowledge(current.id, {
        store: created.connection_id,
        id: created.id,
        kind: 'created',
      });
      pendingCreatedTickets.register(current.id, created);
      if (project()?.id === current.id) {
        tickets.value = prependCreatedTicketRow(tickets.value, created);
        publishOptimisticTicketRows(current.id);
        localRunStarts.record(result.run.id);
        commandRuns.value = seedAiCommandRun(commandRuns.value, result.run);
      }
      showToast(aiCommandRunMessage(result, aiToolLabel));
    } catch (reason) {
      error.value = errorText(reason);
    } finally {
      await finishLocalCreation();
    }
  }
  const projectStillOpen = (current: Project) =>
    projects.peek().some((item) => item.id === current.id && item.apiPath === current.apiPath);

  function selectCommandJob(current: Project, id: string) {
    if (project()?.id !== current.id || !projectStillOpen(current)) return;
    const page = jobs.resources.peek()[current.id]?.state.peek().page;
    if (!page?.jobs.some((job) => job.id === id)) return;
    if (viewportMobile.peek()) setSidebarVisible(false);
    selectJob(current.id, id);
  }

  function confirmCommandStart(command: CommandDefinition) {
    // Command titles are verb phrases ("Run checks", "Deploy"), so the title is the question.
    return command.confirmation
      ? confirmation.request({ title: `${command.title}?`, message: command.confirmation, confirmLabel: 'Run Command' })
      : Promise.resolve(true);
  }

  async function runProgramJob(command: CommandDefinition, current: Project, jobKey: string) {
    const requestKey = commandJobRequestKey(current.id, command.id);
    if (pendingCommandJobs.peek().has(requestKey)) return;
    pendingCommandJobs.value = new Set([...pendingCommandJobs.peek(), requestKey]);
    try {
      // A project may have opened before its first Jobs page has arrived. Read once before deciding
      // whether this click starts a program or acts on an already running Job (HS2-YT619Z).
      const previous = jobs.resources.peek()[current.id]?.state.peek();
      if (!previous?.page || previous.error) await jobs.resync(current);
      if (!projectStillOpen(current)) return;
      const resource = jobs.resources.peek()[current.id];
      const page = resource?.state.peek().page;
      if (!resource || !page || resource.state.peek().error)
        throw new Error(resource?.state.peek().error ?? 'The project Jobs could not be loaded.');
      const active = commandJobFor(command, page);
      if (active && active.liveness !== 'finished') {
        if (!active.capabilities.cancel || active.cancel_requested_ms != null) {
          selectCommandJob(current, active.id);
          return;
        }
        if (
          await confirmation.request({
            title: `Stop ${command.title}?`,
            message: 'The command is still running. Stop it now?',
            confirmLabel: 'Stop Command',
            cancelLabel: 'Keep Running',
            tone: 'danger',
          })
        ) {
          if (projectStillOpen(current)) {
            const failure = await resource.act(active.id, 'cancel');
            if (failure) showToast(failure);
          }
        }
        return;
      }
      if (!(await confirmCommandStart(command)) || !projectStillOpen(current)) return;
      const receipt = await new Api(current.apiPath).runCommand(command.id);
      if (!('kind' in receipt) || !isProjectCommandJob(receipt) || receipt.job_key !== jobKey)
        throw new Error('The server returned a different command Job.');
      if (projectStillOpen(current)) await resource.recordStarted(receipt);
    } catch (reason) {
      error.value = errorText(reason);
    } finally {
      const next = new Set(pendingCommandJobs.peek());
      next.delete(requestKey);
      pendingCommandJobs.value = next;
    }
  }

  async function runCommand(commandId: string) {
    const command = commandDefinitions.value.find((item) => item.id === commandId),
      current = project();
    if (!command || !current) return;
    const jobKey = commandJobKey(command);
    if (jobKey !== undefined) return runProgramJob(command, current, jobKey);
    const active = commandRunFor(commandId);
    if (active?.state === 'running') {
      commandDialogId.value = commandId;
      commandStopConfirmation.value = true;
      return;
    }
    if (!(await confirmCommandStart(command))) return;
    if (command.kind === 'shell') {
      const terminalId = await createShellCommandTerminal(command, current);
      if (terminalId)
        await recordCommandLaunch(current, commandId, {
          kind: 'shell',
          terminal_id: terminalId,
          terminal_label: command.title,
        });
      return;
    }
    if (command.kind === 'ai') {
      // A command without an action keeps the legacy click; any explicit action runs on the host (HS2-17Y2EC).
      if (command.action) await runAiCommandAction(command, current);
      else await queueAiCommand(command, current);
      return;
    }
    try {
      const run = await new Api(current.apiPath).runCommand(commandId);
      // The server may have upgraded since the legacy command definition was loaded. The receipt
      // is still authoritative; reconcile the same Jobs resource and read definitions once.
      if ('kind' in run) {
        if (!isProjectCommandJob(run)) throw new Error('The server returned a different command Job.');
        if (projectStillOpen(current)) await jobs.recordStarted(current, run);
        if (project()?.id === current.id) await refreshCommands(current, true);
        return;
      }
      if (project()?.id === current.id) {
        localRunStarts.record(run.id);
        commandRuns.value = [run, ...commandRuns.value.filter((item) => item.id !== run.id)];
      }
    } catch (reason) {
      error.value = errorText(reason);
    }
  }
  /** Add a shell or AI launch to the command's run history; the launch itself already happened (HS2-PWNPM2). */
  async function recordCommandLaunch(current: Project, commandId: string, launch: CommandLaunch) {
    try {
      const run = await new Api(current.apiPath).recordCommandLaunch(commandId, launch);
      if (project()?.id === current.id) {
        localRunStarts.record(run.id);
        commandRuns.value = [run, ...commandRuns.value.filter((item) => item.id !== run.id)];
      }
    } catch (reason) {
      // An older server without launch records keeps the launch working. Any other failure is shown:
      // a silently dropped record left the history saying Never run (HS2-PWNPM2).
      if (reason instanceof ApiHttpError && reason.status === 404) return;
      error.value = errorText(reason);
    }
  }
  async function openCommandHistory(commandId: string) {
    const current = project(),
      command = commandDefinitions.value.find((item) => item.id === commandId);
    if (current && command && commandJobKey(command) !== undefined) {
      if (!jobs.resources.peek()[current.id]?.state.peek().page) await jobs.resync(current);
      if (project()?.id !== current.id) return;
      const job = commandJobFor(command, jobs.resources.peek()[current.id]?.state.peek().page);
      if (job) selectCommandJob(current, job.id);
      return;
    }
    const run = commandRunFor(commandId);
    commandDialogId.value = commandId;
    commandStopConfirmation.value = false;
    // A shell or AI launch record has no captured output to fetch (HS2-PWNPM2).
    if (!current || !run || run.launch) return;
    try {
      const full = await new Api(current.apiPath).commandRun(run.id);
      if (project()?.id !== current.id) return;
      if ('kind' in full) {
        if (!isProjectCommandJob(full)) throw new Error('The server returned a different command Job.');
        commandDialogId.value = undefined;
        await jobs.recordStarted(current, full);
        selectCommandJob(current, full.id);
      } else commandRuns.value = commandRuns.value.map((item) => (item.id === full.id ? full : item));
    } catch (reason) {
      error.value = errorText(reason);
    }
  }
  // Unread AI chat messages per conversation; a chat is read while its dialog or drawer tab shows (HS2-59CXAC)
  // and the page itself is showing, so replies settling in a hidden window stay unread (HS2-1ZPD4A).
  const pageVisibility = trackDocumentVisibility(document);
  const conversationUnread = createConversationUnreadTracker({
    conversationStates,
    documentVisible: () => pageVisibility.visible.value,
    visibleConnectionIds: () => {
      const visible: string[] = [];
      if (conversationOpen.value && conversationConnectionId.value) visible.push(conversationConnectionId.value);
      const current = project();
      if (
        current &&
        shellMode.value === 'project' &&
        terminalDrawerVisible.value &&
        !['settings', 'notifications'].includes(viewMode.value)
      ) {
        const chat = (terminalDrawerChatsByProject.value[current.id] ?? []).find(
          (item) => item.id === terminalDrawerSelected.value,
        );
        if (chat) visible.push(chat.connectionId);
      }
      return visible;
    },
    storage: localStorage,
  });
  const projectConversationUnread = (projectId: string) =>
    conversationUnread.projectUnreadCount([
      ...(driveConnectionsByProject.value[projectId] ?? []).map((connection) => connection.id),
      ...(terminalDrawerChatsByProject.value[projectId] ?? []).map((chat) => chat.connectionId),
    ]);
  const { sidebarSurfaceProps, selectProjectSidebarPage } = createSidebarSurface({
    settingsOrchestration: () => Boolean(orchestrationSurfaceRef.current?.orchestrationProject(project()?.id)),
    searchScope,
    viewMode,
    notificationView,
    clientNotifications,
    notificationsPaused,
    partialSourcesByProject,
    sidebarSearchCounts,
    repository,
    repositoryError,
    tickets,
    selectedView,
    corruptTickets,
    driveConnectionsByProject,
    terminalGroups,
    drivePendingByProject,
    commandDefinitions,
    commandGroupExpanded,
    commandGroupsCollapsed,
    driveOptionsOpen,
    driveOptionsAnchor,
    aiTools,
    aiSettingsLoading,
    aiSettingsMessage,
    driveOverridesByProject,
    aiDefaults,
    conversationOpen,
    conversationConnectionId,
    projectConversationUnread,
    storage: localStorage,
    project: () => project(),
    settingsCategory: () => settingsCategory(),
    pairingRequestCount: () => pairingRequests.waiting.value.length + pairingRequests.renewals.value.length,
    projectPermissionHistory,
    projectPendingPermissions,
    projectTicketCounts,
    searchBarActive,
    searchSignature,
    customViewsFor,
    effectiveDriveSelection,
    commandRunFor,
    commandJobFor: (projectId, command) => commandJobFor(command, jobs.resources.value[projectId]?.state.value.page),
    commandJobPending: (projectId, commandId) =>
      pendingCommandJobs.value.has(commandJobRequestKey(projectId, commandId)),
    commandSchedules: (projectId) => commandSchedules.viewsByProject.value[projectId] ?? [],
    commandIcon,
    aiToolLabel,
    liveStates: sidebarLiveStates,
    liveClock,
    hostHealth: sidebarHostHealth.forProject,
    hostGauges: sidebarHostGauges,
    providerAllowances: sidebarProviderAllowances,
    driveLaunchAvailability: (projectId) => ({
      reading: launchAvailability.reading(projectId),
      now: launchAvailability.clock.value,
    }),
  });
  /**
   * Settings → Permissions lays the pending request's popup out above its automation controls instead of
   * floating it over them, so a pointer reaches those controls while a request waits (HS2-84XE8Q). A chat
   * keeps hosting its own sidecar, and an open Permissions modal returns the popup to the top layer.
   */
  const permissionPopupInSettings = () => {
    const current = project();
    return Boolean(
      current &&
      shellMode.value === 'project' &&
      viewMode.value === 'settings' &&
      settingsCategory() === 'permissions' &&
      !conversationOpen.value &&
      !permissionSettingsModalOpen(current.id),
    );
  };
  /** This project's own ticket sources — never another project's (HS2-3SCH1K, HS2-SM9PM8). */
  // Project Settings → General → Project Type and Settings → Orchestration (HS2-W27N1D).
  const orchestrationSurface = createOrchestrationSettingsSurface({
    projects,
    project,
    viewMode,
    selectedSettingsCategory,
    confirm: confirmation.request,
    choose: confirmation.choose,
    openProjectPicker: () => {
      openProjectPicker('form');
    },
    openFlowBusy: () =>
      projectSourceChoiceOpen.value ||
      projectDialogOpen.value ||
      desktopRemoteDialogOpen.value ||
      remoteProjectDialogOpen.value ||
      desktopRemoteBusy.value ||
      loading.value,
    selectProjectTab,
    showSettings: () => {
      if (viewMode.value !== 'settings') switchWorkspaceView('settings');
    },
    openTerminalInProject,
    hasTerminal: (key) => Boolean(terminalSession(key)),
    aiTools: () => aiTools.value,
    toolLabel: aiToolLabel,
    showInspector: () => {
      setInspectorVisible(true);
    },
    remoteServerLabels: async () =>
      Object.fromEntries((await listDesktopRemoteServers()).map((server) => [server.id, server.label])),
    showToast,
    personId: () => orchestrationPersonId(localStorage),
  });
  // HS2-H9ZRQM: what Settings › Orchestration's toolbar "…" acts on: the chosen project, else the templates.
  const orchestrationSettingsSelection = (projectId: string) =>
    orchestrationToolbarSelection(
      orchestrationSurface.settings.selected.value[projectId],
      settingsSelectionOf(projectId, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE).ids,
    );
  // HS2-0HST1D: Settings › Orchestration's template ids, in display order (active first, by name).
  const orchestrationTemplateIds = (projectId: string): readonly string[] =>
    templateSettingsRows(orchestrationSurface.templates.lists.value[projectId]?.templates ?? []).map(
      (row) => row.templateId,
    );
  // HS2-0HST1D: templates that leave the checked-in list leave the Templates selection.
  effect(() => {
    const current = project();
    if (!current) return;
    setSettingsSelection(
      current.id,
      ORCHESTRATION_TEMPLATES_SETTINGS_PAGE,
      pruneSettingsSelection(
        settingsSelectionOf(current.id, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE),
        orchestrationTemplateIds(current.id),
      ),
    );
  });
  orchestrationSurfaceRef.current = orchestrationSurface;
  const milestoneInspector = (projectId: string) => {
    const milestone = milestoneWorkspace.selectedMilestone(projectId);
    return milestoneInspectorPanel(milestone, {
      rows: milestone && milestoneMemberRows.rowsFor(projectId, milestone.id),
      row,
      // Until the inspected milestone's read settles its signals wait for their cards (HS2-F4GWJY).
      loading: milestone !== undefined && !milestoneMemberRows.settledFor(projectId, milestone.id),
    });
  };
  const { settingsWorkspace } = createSettingsSurface({
    settingsCategory: () => settingsCategory(),
    // The shared milestone cards draw registry summaries; the selected card fills the inspector (HS2-0QGM8S).
    milestoneSettings: (current) => ({
      ...milestoneSettings.view(current),
      workFocus: milestoneWorkFocus.view(current, workFocusMilestones(current)),
      summaries: milestoneRegistry.listing(current.id)?.milestones,
      selectedId: milestoneWorkspace.selectedMilestone(current.id)?.id,
      closedExpanded: milestoneWorkspace.closedExpanded.value,
      publication: milestoneRegistry.listing(current.id)?.registrySync,
      operationError: milestoneWorkspace.operationError.value,
    }),
    remoteChange: (current) => ({
      ...remoteChange.view(current.id),
      now: Date.now(),
      dialog: {
        state: remoteChange.dialog.value?.projectId === current.id ? remoteChange.dialog.value : undefined,
        list: remoteChange.view(current.id).list,
        compact: viewportMobile.value,
      },
    }),
    claimBackends: (current) => ({
      ...claimBackends.view(current.id),
      dialog: {
        state: claimBackends.dialog.value?.projectId === current.id ? claimBackends.dialog.value : undefined,
        list: claimBackends.view(current.id).list,
        compact: viewportMobile.value,
      },
    }),
    automation: (current) => {
      const rules = automationRules.view(current.id),
        builtIns = automationBuiltIns.view(current.id);
      return {
        ...rules,
        // HS2-FK6PBA: the built-in rules' failure shows in the same banner when the rules have none.
        ...(rules.error ? {} : { error: builtIns.error, failed: builtIns.failed }),
        builtInRules: builtIns.rules,
        builtInsSaving: builtIns.saving,
        // HS2-549969: the rules' selection and its open menu.
        selectedIds: settingsSelectionOf(current.id, AUTOMATION_SETTINGS_PAGE).ids,
        menu: settingsSelectionMenuOf(current.id, AUTOMATION_SETTINGS_PAGE),
        commands: automationCommandChoices(commandDefinitions.value),
        dialog: {
          state: automationRules.dialog.value?.projectId === current.id ? automationRules.dialog.value : undefined,
          commands: automationCommandChoices(commandDefinitions.value),
          aiTools: aiTools.value,
          compact: viewportMobile.value,
        },
      };
    },
    ticketGuidance: (current) => {
      const open = ticketGuidance.dialog.value,
        machine = hostHealth.state.value.snapshot?.host.name;
      return {
        ...ticketGuidance.view(current.id),
        rows: ticketGuidance.rows(current.id),
        ...(machine ? { machine } : {}),
        dialog: {
          state: open?.projectId === current.id ? open : undefined,
          compact: viewportMobile.value,
          ...(machine ? { machine } : {}),
        },
      };
    },
    projectGeneral: (projectId) => orchestrationSurface.projectGeneral(projectId),
    orchestration: (current) => orchestrationSurface.orchestration(current),
    pendingPermissionRequest: () => (permissionPopupInSettings() ? permissionPopupSurface('flow') : undefined),
    developmentStrategy: (projectId) => {
      const current = projects.value.find((item) => item.id === projectId),
        gitSources =
          defaultProviders.value[projectId]?.sources.filter(isNativeStoreSource).map((source) => source.connectionId) ??
          [],
        sourceIds = new Set(gitSources),
        currentStream = current && workerStreamKey === `${current.id}:${current.apiPath}:${gitSources.join(',')}`;
      return {
        report: developmentReports.value[projectId],
        integration: integrationReports.value[projectId],
        draft: developmentDrafts.value[projectId],
        loading: developmentLoading.value[projectId] ?? false,
        saving: developmentSaving.value[projectId] ?? false,
        message: developmentMessages.value[projectId] ?? '',
        customDialog: developmentCustomDialogs.value[projectId] !== undefined,
        integrationEdit: {
          busy: integrationBusy.value[projectId] ?? false,
          message: integrationMessages.value[projectId] ?? '',
          allow: integrationAllowDrafts.value[projectId],
        },
        cadence: currentStream
          ? Object.entries(workerViews.value)
              .filter(([source, view]) => sourceIds.has(source) && view.cadence)
              .map(([source, view]) => ({ source, value: view.cadence! }))
          : [],
      };
    },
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
    guidance: () => ({
      overview: guidanceOverview.value,
      updates: guidanceUpdates.value,
      updatesCheckedAt: guidanceUpdatesCheckedAt.value,
      updatesLoading: guidanceUpdatesLoading.value,
      updatesError: guidanceUpdatesError.value,
      updatesOpen: guidanceUpdatesOpen.value,
      review: guidanceReview.value,
      reviewLoading: guidanceReviewLoading.value,
      reviewError: guidanceReviewError.value,
      rulePreview: guidanceRulePreview.value,
      recommendations: guidanceRecommendations.value,
      recommendationsLoading: guidanceRecommendationsLoading.value,
      recommendationsError: guidanceRecommendationsError.value,
      recommendationDecisionBusy: recommendationDecisionBusy.value,
      recommendationsOpen: guidanceRecommendationsOpen.value,
      interview: guidanceInterview.value,
      interviewLoading: guidanceInterviewLoading.value,
      interviewError: guidanceInterviewError.value,
      interviewBusy: guidanceInterviewBusy.value,
      interviewAnswerDraft: guidanceInterviewAnswerDraft.value,
      rulesyncUpdateReport: rulesyncUpdateReport.value,
      bundledGuidanceBlocked: project()?.bundledGuidanceBlocked,
      loading: guidanceLoading.value,
      message: guidanceMessage.value,
      search: guidanceSearchModel.state.value,
      repository: guidanceRepository.value,
      sourceRef: guidanceRef.value,
      batchRows: guidanceBatchRows.value,
      batchReview: guidanceBatchReview.value,
      batchLoading: guidanceBatchLoading.value,
      batchError: guidanceBatchError.value,
      olderCommitDrafts: guidanceOlderCommitDrafts.value,
      sourceId: guidanceSourceId.value,
      ownerFilter: guidanceOwnerFilter.value,
      tagFilter: guidanceTagFilter.value,
    }),
    commandSettingsDefinitions,
    commandSettingsExtraGroups,
    commandSettingsEditingId,
    commandSelection,
    commandIconSearch,
    commandSettingsMessage,
    commandSettingsLoadState,
    commandSchedules: (projectId) => commandSchedules.viewsByProject.value[projectId] ?? [],
    commandScheduleDialog: () => {
      const command = commandSettingsDefinitions().find((item) => item.id === commandSchedules.openCommandId.value);
      return {
        commandTitle: command?.title,
        commandAction: command?.action,
        // HS2-8J7ZRF: shell and program commands schedule too; the dialog offers their actions and confirmation.
        commandKind: command?.kind ?? 'program',
        commandConfirmation: command?.confirmation,
        draft: commandSchedules.draft.value,
        saved: commandSchedules.currentView(),
        preview: commandSchedules.preview.value,
        previewBusy: commandSchedules.previewBusy.value,
        busy: commandSchedules.busy.value,
        error: commandSchedules.error.value,
      };
    },
    commandSettingsLoadError,
    trashCleanupDaysByProject,
    trashSettingsFeedbackByProject,
    trashRetentionDraftsByProject,
    autoGroupSetting: autoGroupSetting.view,
    projectTimeZone: (projectId: string) => projectTimeZoneSettings.view(projectId),
    settingScopes: (projectId: string) => ({
      provenance: (key: string) => settingScopes.provenance(projectId, key),
      busy: settingScopes.busy,
      ...(hostHealth.state.value.snapshot ? { machine: hostHealth.state.value.snapshot.host.name } : {}),
    }),
    terminalHistorySetting: terminalHistorySetting.view,
    terminalMemorySettings: () => ({
      limits: terminalLimitsSettings.limits.value,
      readError: terminalLimitsSettings.readError.value,
      saveError: terminalLimitsSettings.saveError.value,
      deviceDefaults: terminalLimitsSettings.deviceDefaults(),
    }),
    notificationSettings: () => ({
      notifiers: notificationSettings.notifiers.value,
      config: notificationSettings.config.value,
      deliveries: notificationSettings.deliveries.value,
      message: notificationSettings.message.value,
      busyChannels: notificationSettings.busyChannels.value,
      channelEditor: notificationSettings.channelEditor.value,
      ruleEditor: notificationSettings.ruleEditor.value,
      viewChoices: notificationSettings.viewChoices.value,
      selectedIds: settingsSelectionOf('', NOTIFICATION_SETTINGS_PAGE).ids,
      menu: settingsSelectionMenuOf('', NOTIFICATION_SETTINGS_PAGE),
    }),
    remoteDevices: () => ({
      state: remoteDevices.state.value,
      list: remoteDevices.list.value,
      readError: remoteDevices.readError.value,
      writeError: remoteDevices.writeError.value,
      busy: remoteDevices.busy.value,
      renewalDownload: remoteDevices.renewalDownload.value,
      enrollment: remoteDevices.enrollment.value,
      selectedIds: settingsSelectionOf('', REMOTE_DEVICES_SETTINGS_PAGE).ids,
      menu: settingsSelectionMenuOf('', REMOTE_DEVICES_SETTINGS_PAGE),
    }),
    registeredProjects: () => ({
      state: registeredProjects.state.value,
      list: registeredProjects.list.value,
      message: registeredProjects.message.value,
      busy: registeredProjects.busy.value,
      selectedIds: settingsSelectionOf('', REGISTERED_PROJECTS_SETTINGS_PAGE).ids,
      menu: settingsSelectionMenuOf('', REGISTERED_PROJECTS_SETTINGS_PAGE),
    }),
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
    revokingPermissionRules,
    hideVerifiedColumn,
    showLoadingActivity,
    themePreference,
    standbySettings: () => ({
      settings: standby.settings.value,
      readError: standby.settingsReadError.value,
      saveError: standby.settingsSaveError.value,
    }),
    featureSettings: () => ({ settings: featureSettings.value, message: featureAreas.settingsMessage.value }),
    // App Settings → General → Host health disks (HS2-KBVZV1), from the pushed host-health snapshot.
    hostDiskSettings: () => {
      const snapshot = hostHealth.state.value.snapshot;
      return {
        ...(snapshot?.disks === undefined ? {} : { disks: snapshot.disks }),
        ...(snapshot === undefined ? {} : { hostName: snapshot.host.name }),
        ...(hostDisks.dialog.value === undefined ? {} : { dialog: hostDisks.dialog.value }),
        ...(hostDisks.message.value === undefined ? {} : { message: hostDisks.message.value }),
      };
    },
    keyboardShortcutOverrides,
    capturingShortcutId,
    appleShortcutPlatform,
  });
  // The Stats page's live glance surfaces and their local display clock (HS2-ERTNJ7).
  const statsGlance = createStatsGlanceController({
    projects,
    shellMode,
    statsProjectId,
    liveStates,
    analyticsByProject,
    terminalGroups,
    hostHealth,
    hostCpu: {
      apiPath: () => localHostTarget(projects.value, statsProjectId.value)?.apiPath ?? '',
      createFeed: createProjectCpuFeed,
    },
    hostHealthFeed: {
      channel: () => {
        const target = localHostTarget(projects.value, statsProjectId.value);
        return target ? realtimeChannels.get(target.apiPath, 'host') : undefined;
      },
      followLatest: hostHealth.followLatest,
    },
    // HS2-0TRWE1: Stats scoped to a remote tab shows that tab's server, read and followed through
    // the tab's bridge path exactly as its sidebar callouts are (HS2-K4DY5G).
    remoteHostHealth: {
      reading: (projectId) => remoteHostHealth.reading(projectId),
      follow: (projectId, apiPath) =>
        remoteHostHealth
          .resourceFor(projectId, () => new Api(apiPath))
          .followLatest(realtimeChannels.get(apiPath, 'host')),
    },
    hostLiveState: (apiPath) => realtimeChannels.get(apiPath, 'host'),
    pageVisible,
    hostDiskMessage: hostDisks.message,
    // The Overnight timeline (HS2-9AN4DN) reads the recorded history through the Stats project's server.
    liveHistory: (sinceMs) => {
      const target = projects.peek().find((item) => item.id === statsProjectId.peek()) ?? projects.peek().at(0);
      return new Api(target?.apiPath ?? '', '', { trackBusy: false }).liveHistory(sinceMs);
    },
    standbyEnteredAtMs: () => standby.enteredAtMs.value,
  });
  statsOvernight.resync = () => (shellMode.peek() === 'stats' ? statsGlance.refreshOvernight() : Promise.resolve());
  const systemsHostChannel = (projectId: string) => {
    const target = projects.peek().find((item) => item.id === projectId);
    return target ? realtimeChannels.get(target.apiPath, 'host') : undefined;
  };
  // HS2-DR0ZSQ: the Systems screen's machines and their live reads, which run only while it shows.
  const systems = createSystemsController({
    showing: () => shellMode.value === 'systems',
    pageVisible: () => pageVisible.value,
    projects: () => projects.value,
    remoteServers: () => desktopRemoteServers.value,
    localHealth: () => hostHealth.state.value,
    remoteHealth: (projectId) => sidebarHostHealth.forProject(projectId),
    api: (projectId) => {
      const target = projects.peek().find((item) => item.id === projectId);
      return target ? new Api(target.apiPath, '', { trackBusy: false }) : undefined;
    },
    projectCpuChannel: systemsHostChannel,
    projectCapacityChannel: systemsHostChannel,
    // HS2-CMXKK2: a paired remote with no open tab is read through the bridge's machine path.
    machineApi: (bindingId) =>
      new Api(`/__hotsheet/remotes/${encodeURIComponent(bindingId)}/machine`, '', { trackBusy: false }),
    orchestrationProject: (projectId) => orchestrationView.isOrchestrationProject(projectId),
    terminals: () =>
      terminalGroups.value.flatMap((group) =>
        group.sessions.map((session) => ({
          id: session.id,
          ...(session.title ? { title: session.title } : {}),
          projectName: group.projectName,
        })),
      ),
    toolLabel: aiToolLabel,
    // HS2-5H8R0N: a policy listing no tools is Auto, so admission asks about every known tool.
    knownTools: () => aiTools.value.map((tool) => tool.id),
    diskMessage: () => hostDisks.message.value,
  });
  type NoteRepairSession = {
    note: Note;
    ticket: FullTicket;
    projectId: string;
    frameId?: string;
    connectionId: string;
    firstResponseIndex: number;
    report: NoteDoctorReport;
    /** The transcript length when the person chose Discuss; the question waits for the next reply. */
    discussFrom?: number;
    applying?: boolean;
    message?: string;
  };
  const noteRepairSession = signal<NoteRepairSession | undefined>(undefined);
  const noteRepairProblem = signal<
    | {
        ticket: FullTicket;
        note: Note;
        projectId: string;
        frameId?: string;
        problem: string;
        details: string;
      }
    | undefined
  >(undefined);
  const noteMetadataDialog = signal<NoteMetadataDialogState | undefined>(undefined);
  function beginNoteMetadataEdit(noteId: string, mode: NoteMetadataMode, frame?: TicketReaderFrame) {
    const ticket = frame?.ticket ?? selectedTicket.peek(),
      note = ticket?.notes.find((item) => item.id === noteId),
      owner = frame ? projects.peek().find((item) => item.id === frame.projectId) : project();
    if (!ticket || !note || !owner || !ticket.concurrency_token) return;
    const capabilities = frame ? frame.capabilities : capabilitiesFor(ticket.connection_id);
    if (mode === 'response') {
      // HS2-J4G9GB: link this existing note itself; the picker offers only earlier requests.
      if (responseLinkUnavailable(ticket.notes, noteId, capabilities)) return;
      const targets = responseLinkTargets(ticket.notes, noteId).map((request) => ({
        value: request.id,
        label: responseLinkLabel(request),
      }));
      if (note.response_to && !targets.some((target) => target.value === note.response_to))
        targets.push({ value: note.response_to, label: 'Unavailable request' });
      noteMetadataDialog.value = {
        noteId,
        ticketId: ticket.qualified_id,
        projectId: owner.id,
        frameId: frame?.id,
        token: ticket.concurrency_token,
        mode,
        kind: note.kind,
        hasResponses: false,
        responseTo: note.response_to,
        responseTargets: targets,
      };
      return;
    }
    if (
      !capabilities?.note_edit ||
      (mode === 'confidence' ? !capabilities.note_confidence : !capabilities.note_kind_edit)
    )
      return;
    const hasResponses = ticket.notes.some((item) => item.response_to === noteId);
    if (mode === 'kind' && hasResponses) return;
    if (mode === 'summary' && note.kind !== 'activity' && note.kind !== 'status') return;
    noteMetadataDialog.value = {
      noteId,
      ticketId: ticket.qualified_id,
      projectId: owner.id,
      frameId: frame?.id,
      token: ticket.concurrency_token,
      mode,
      kind: note.kind,
      summary: note.summary,
      confidence: note.confidence,
      hasResponses,
    };
  }
  async function saveNoteMetadata(form: HTMLFormElement) {
    const state = noteMetadataDialog.peek();
    if (!state || state.submitting) return;
    const ticket = state.frameId
      ? linkedReaderStack.peek().find((frame) => frame.id === state.frameId)?.ticket
      : selectedTicket.peek();
    if (!ticket || ticket.qualified_id !== state.ticketId || ticket.concurrency_token !== state.token) {
      noteMetadataDialog.value = { ...state, error: 'The ticket changed. Close and reopen this editor.' };
      return;
    }
    const patch: Record<string, unknown> = {
      note_id: state.noteId,
      expected_token: state.token,
      actor: { role: 'human' },
    };
    if (state.mode === 'kind') {
      const kind = form.querySelector<HTMLSelectElement>('[name="note-metadata-kind"]')?.value;
      if (!kind || !['regular', 'activity', 'status', 'feedback_needed'].includes(kind)) return;
      if (kind === state.kind) {
        noteMetadataDialog.value = undefined;
        return;
      }
      patch.note_kind = kind;
    } else if (state.mode === 'summary') {
      const summary = form.querySelector<HTMLInputElement>('[name="note-metadata-summary"]')?.value.trim() ?? '';
      if (summary === (state.summary ?? '')) {
        noteMetadataDialog.value = undefined;
        return;
      }
      patch.note_summary = summary || null;
    } else if (state.mode === 'response') {
      const choice = form.querySelector<HTMLSelectElement>('[name="note-metadata-response"]')?.value;
      if (!choice) return;
      const responseTo = choice === NO_RESPONSE_LINK ? undefined : choice;
      if (responseTo === state.responseTo) {
        noteMetadataDialog.value = undefined;
        return;
      }
      patch.response_to = responseTo ?? null;
    } else {
      const raw = form.querySelector<HTMLInputElement>('[name="note-metadata-confidence"]')?.value.trim() ?? '';
      if (raw && (!/^\d{1,3}$/u.test(raw) || Number(raw) > 100)) {
        noteMetadataDialog.value = { ...state, error: 'Enter a whole number from 0 to 100.' };
        return;
      }
      if ((raw ? Number(raw) : undefined) === state.confidence) {
        noteMetadataDialog.value = undefined;
        return;
      }
      patch.note_confidence = raw ? Number(raw) : null;
    }
    noteMetadataDialog.value = { ...state, submitting: true, error: undefined };
    try {
      if (state.frameId) {
        const frame = linkedReaderStack.peek().find((item) => item.id === state.frameId);
        if (!frame) throw new Error('The ticket reader closed.');
        const result = await new Api(frame.apiPath).updateCheckoutTicket(state.projectId, state.ticketId, patch);
        replaceLinkedReaderFrame(state.frameId, (current) => ({ ...current, ticket: result.ticket }));
      } else if (!(await updateSelected(patch))) throw new Error('The note could not be saved.');
      noteMetadataDialog.value = undefined;
      showToast('Note details updated.');
    } catch (reason) {
      noteMetadataDialog.value = { ...state, error: errorText(reason) };
    }
  }
  function beginNoteRepair(noteId: string, frame?: TicketReaderFrame) {
    const ticket = frame?.ticket ?? selectedTicket.peek(),
      owner = frame ? projects.peek().find((item) => item.id === frame.projectId) : project(),
      note = ticket?.notes.find((item) => item.id === noteId);
    if (!ticket || !note || !owner) return;
    noteRepairProblem.value = { ticket, note, projectId: owner.id, frameId: frame?.id, problem: '', details: '' };
  }
  async function continueNoteRepair() {
    const draft = noteRepairProblem.peek();
    if (!draft) return;
    const description = noteRepairProblemDescription(draft.problem, draft.details);
    if (!description) return;
    const { ticket, note, projectId, frameId } = draft;
    const owner = projects.peek().find((item) => item.id === projectId);
    const stillCurrent = () => {
      const frame = linkedReaderStack.peek().at(-1);
      const current = frameId ? (frame?.id === frameId ? frame.ticket : undefined) : selectedTicket.peek();
      return Boolean(
        current &&
        (frameId ? frame?.projectId : project()?.id) === projectId &&
        current.qualified_id === ticket.qualified_id &&
        current.concurrency_token === ticket.concurrency_token,
      );
    };
    noteRepairProblem.value = undefined;
    if (!owner || !stillCurrent()) {
      error.value = 'The ticket changed. Start a fresh repair.';
      return;
    }
    try {
      const report = await new Api(owner.apiPath).checkoutTicketNoteDoctor(owner.id, ticket.slug, note.id);
      if (!stillCurrent()) throw new Error('The ticket changed. Start a fresh repair.');
      await openSidebarConversation();
      if (!stillCurrent()) throw new Error('The ticket changed. Start a fresh repair.');
      const connectionId = conversationConnectionId.peek();
      if (!conversationOpen.peek() || !connectionId) throw new Error('The configured AI conversation could not open.');
      const firstResponseIndex = Object.hasOwn(conversationStates.peek(), connectionId)
        ? (conversationStates.peek()[connectionId]?.messages.length ?? 0)
        : 0;
      noteRepairSession.value = {
        note,
        ticket,
        projectId: owner.id,
        frameId,
        connectionId,
        firstResponseIndex,
        report,
      };
      const context = {
        ticket: { slug: ticket.slug, title: ticket.title, status: ticket.status, details: ticket.details },
        note: {
          id: note.id,
          kind: note.kind,
          text: note.text,
          summary: note.summary,
          confidence: note.confidence,
          response_to: note.response_to,
        },
        nearby_notes: ticket.notes
          .filter((item) => item.id !== note.id)
          .slice(-12)
          .map((item) => ({
            id: item.id,
            kind: item.kind,
            text: item.text,
            response_to: item.response_to,
          })),
        reported_problem: description,
        doctor_findings: report.findings,
      };
      setConversationDraft(
        `Use the note-repair skill to inspect one Hot Sheet note. Do not call tools or change any data. Return one JSON proposal only, with note_id and changed note-level fields, for human review. Do not answer a feedback prompt or change the person's decision. If the person then discusses the proposal, answer briefly in prose; when they ask for a different change, reply with a new JSON proposal only.\n\n${JSON.stringify(context)}`,
      );
      await sendConversationTurn();
    } catch (reason) {
      error.value = errorText(reason);
      noteRepairSession.value = undefined;
    }
  }
  function currentNoteRepairTicket(session: NoteRepairSession) {
    return session.frameId
      ? linkedReaderStack.peek().find((frame) => frame.id === session.frameId)?.ticket
      : selectedTicket.peek();
  }
  /** The repair conversation's question state and its applicable preview (HS2-YP9WXV). */
  function noteRepairResult(session: NoteRepairSession) {
    const state = Object.hasOwn(conversationStates.value, session.connectionId)
        ? conversationStates.value[session.connectionId]
        : undefined,
      connection = (driveConnectionsByProject.value[session.projectId] ?? []).find(
        (item) => item.id === session.connectionId,
      ),
      turn = noteRepairTurn({
        messages: state?.messages ?? [],
        noteId: session.note.id,
        firstResponseIndex: session.firstResponseIndex,
        discussFrom: session.discussFrom,
        busy: Boolean(connection?.busy),
        error: state?.error,
      });
    if (!turn.show) return { turn, preview: undefined, issue: undefined, tool: connection?.tool };
    if (!turn.proposal) return { turn, preview: undefined, issue: turn.issue, tool: connection?.tool };
    const capabilities = session.frameId
      ? linkedReaderStack.peek().find((frame) => frame.id === session.frameId)?.capabilities
      : capabilitiesFor(session.ticket.connection_id);
    return {
      turn,
      preview: previewNoteRepair(
        turn.proposal,
        session.note,
        capabilities ?? ({} as Capabilities),
        session.ticket.concurrency_token,
        session.ticket.notes,
      ),
      issue: session.message,
      tool: connection?.tool,
    };
  }
  function noteRepairPrompt() {
    const session = noteRepairSession.value;
    if (!session || !conversationOpen.value || conversationConnectionId.value !== session.connectionId)
      return undefined;
    const { turn, preview, issue, tool } = noteRepairResult(session);
    if (!turn.show) return undefined;
    const current = currentNoteRepairTicket(session),
      stale =
        !current ||
        current.qualified_id !== session.ticket.qualified_id ||
        current.concurrency_token !== session.ticket.concurrency_token;
    return (
      <NoteRepairReview
        noteId={session.note.id}
        tool={tool ? aiToolLabel(tool) : 'AI'}
        projectName={projects.value.find((item) => item.id === session.projectId)?.name ?? ''}
        before={session.note.text}
        beforeKind={session.note.kind}
        preview={preview}
        issue={issue}
        stale={stale}
        applying={session.applying}
      />
    );
  }
  /** Discuss: the question steps aside until the AI answers the person's next message. */
  function discussNoteRepair() {
    const session = noteRepairSession.peek();
    if (!session) return;
    const state = Object.hasOwn(conversationStates.peek(), session.connectionId)
      ? conversationStates.peek()[session.connectionId]
      : undefined;
    noteRepairSession.value = { ...session, discussFrom: state?.messages.length ?? 0, message: undefined };
    queueMicrotask(() => {
      conversationComposers(document, session.connectionId)[0]?.focus();
    });
  }
  /** End the repair: the note keeps its text, and the discussion closes with it. */
  function closeNoteRepair() {
    noteRepairSession.value = undefined;
    if (conversationOpen.peek()) closeSidebarConversation();
  }
  async function applyNoteRepair() {
    const session = noteRepairSession.peek();
    if (!session || session.applying) return;
    const current = currentNoteRepairTicket(session),
      top = linkedReaderStack.peek().at(-1);
    if (
      !current ||
      current.qualified_id !== session.ticket.qualified_id ||
      current.concurrency_token !== session.ticket.concurrency_token ||
      (session.frameId && top?.id !== session.frameId)
    ) {
      noteRepairSession.value = { ...session, message: 'The ticket changed. Start a fresh repair.' };
      return;
    }
    const { preview } = noteRepairResult(session);
    if (!preview?.changed || preview.unavailable.length) return;
    noteRepairSession.value = { ...session, applying: true };
    const saved = await updateSelected(preview.patch);
    if (saved) {
      closeNoteRepair();
      showToast('Note repair applied.');
    } else
      noteRepairSession.value = {
        ...session,
        message: 'The repair could not be saved. Review the current ticket and retry.',
      };
  }
  const { workspaceTerminalGroups, globalWorkspaceSurfaceProps, projectTerminalDrawerProps, aiConversationSurface } =
    createTerminalPresentation({
      projects,
      project,
      driveContextReading: (projectId, connectionId) => driveContext.reading(projectId, connectionId),
      chatContinue,
      shellMode,
      statsProjectId,
      confidenceReportByProject,
      phaseReportByProject,
      analyticsByProject,
      repositorySizeByProject,
      compactionByProject,
      statsGlance,
      canGiveFeedback: () => Boolean(selectedTicket.value && noteCapabilities()?.ai_feedback),
      drawerAccessNotice: remoteDrawerAccessNotice,
      terminals: {
        terminalGroups,
        terminalGridFullscreen,
        drawerTabOrder,
        terminalDashboardSize,
        terminalFitAcross,
        terminalFitHigh,
        terminalFitPhone,
        magnifiedTerminalKey,
        terminalHiddenKeys,
        terminalVisibleTypes,
        terminalScopeGroups,
        terminalDashboardLoading,
        terminalDashboardMessage,
        terminalContextMenu,
        terminalDrawerBounds,
        terminalDrawerFitAcross,
        terminalDrawerFitHigh,
        terminalDrawerSelected,
        terminalDrawerPendingByProject,
        terminalDrawerClosingByProject,
        terminalDrawerMaximized,
        mobileTerminalFocus,
        mobileMagnifiedTerminal,
        viewportMobile,
        coarsePointer,
        terminalSearch: {
          model: terminalSearchModel,
          open: terminalSearchOpen,
          results: terminalSearchResults,
          countCompact: terminalSearchCountCompact,
        },
      },
      conversations: {
        conversationStates,
        driveConnectionsByProject,
        terminalDrawerChatsByProject,
        conversationDrafts,
        conversationOpen,
        conversationConnectionId,
        conversationSelectedMessages,
        turnClockText,
      },
      ai: aiConfigurationController,
      permissions: permissionsController,
      noteRepairPrompt,
    });
  const { ticketViewTitle, ticketViewActionSpec, ticketContextMenuSurface } = createTicketViewSurface({
    canStageNewTicketAttachments,
    capabilitiesFor,
    sourceNameFor: ticketSourceName,
    isGitSource: (connectionId) =>
      Boolean(
        defaultProviders.value[project()?.id ?? '']?.sources.some(
          (source) => source.connectionId === connectionId && isNativeStoreSource(source),
        ),
      ),
    customViewFor,
    priority,
    selectedTicketKeys,
    status,
    ticketCloseDialog,
    ticketContextMenu,
    tickets,
    contextTicketRows: () => {
      const current = project();
      return current ? ticketActionContextRows(current.id) : [];
    },
    ticketGroups: () => ticketGroups.groups(),
    ticketGroupName: (group) => ticketGroups.displayName(group),
    ticketGroupMergeable: (group) => ticketGroups.hasDuplicates(group),
    automaticGroupBusy: () => automaticGroupBusy.value !== undefined,
    hideVerifiedColumn,
  });
  const terminalOperationsSurface = createTerminalOperationsSurface({
    partialSourcesByProject,
    projects,
    projectTicketCounts,
    selectedProjectId,
    ticketRowsByProject,
    tickets,
    // The grid sidebar's gauge and triage pages include peer project tabs (HS2-0YFJ1C).
    liveStates: workspaceLiveStates,
    hostGauges: sidebarHostGauges,
    // HS2-0WVTWP: the grid's Host Stats page gets the Project sidebar's callouts and allowances.
    hostCallouts: (current) => hostCallouts(sidebarHostHealth.forProject(current.id)),
    providerAllowances: sidebarProviderAllowances,
    storage: localStorage,
    minimizedProjectIds,
  });
  const { terminalOperationsSurfaceProps } = terminalOperationsSurface;
  const disposeSidebarCpu = effect(() => {
    const current = project();
    const onProject =
      shellMode.value === 'project' && viewMode.value !== 'settings' && viewMode.value !== 'notifications';
    const onGrid =
      shellMode.value === 'terminals' &&
      !terminalGridFullscreen.value &&
      // HS2-0WVTWP: Host Stats reads the same selected-host feeds as the Gauges page's readout.
      (terminalOperationsSurface.gridSidebarPage.value === 'gauges' ||
        terminalOperationsSurface.gridSidebarPage.value === 'host-stats');
    const visible = !sidebarCollapsed.value && pageVisible.value && featureOn('live-activity') && current !== undefined;
    hostGaugesShown.value =
      visible && (onProject || onGrid || (shellMode.value === 'stats' && Boolean(statsProjectId.value)));
    const hostPath = visible && (onProject || onGrid) ? current.apiPath : undefined;
    sidebarCpu.select(hostPath, current && sidebarCpuHostKey(current.id));
    sidebarHardware.select(hostPath);
    remoteHostHealth.selectSidebar(
      hostPath && current && isRemoteProjectId(current.id)
        ? {
            projectId: current.id,
            transport: () => new Api(hostPath),
            channel: realtimeChannels.get(hostPath, 'host'),
          }
        : undefined,
    );
  });
  const ticketSchedule = createTicketScheduleEditor({
    activeTicket: () => {
      const frame = linkedReaderStack.peek().at(-1);
      if (frame)
        return {
          projectId: frame.projectId,
          ticket: frame.ticket,
          capabilities: frame.capabilities,
          editable: frame.open && frame.capabilities.update,
          save: updateSelectedTracked,
        };
      const current = project(),
        ticket = selectedTicket.peek();
      if (current && ticket)
        return {
          projectId: current.id,
          ticket,
          capabilities: capabilitiesFor(ticket.connection_id),
          editable: canUpdateSelected(),
          save: updateSelectedTracked,
        };
    },
    bulkTargets: (keys) => {
      const current = project();
      if (current)
        return {
          projectId: current.id,
          tickets: knownTicketRows(current.id, tickets.peek()).filter((ticket) => keys.includes(ticket.qualified_id)),
        };
    },
    capabilitiesFor,
    listing: milestoneRegistry.listing,
    saveBulk: (keys, milestone) => executeBulkTicketAction({ kind: 'milestone', milestone }, keys),
  });
  const milestoneFields = (
    projectId: string,
    ticket: FullTicket,
    editable: boolean,
    capabilities = capabilitiesFor(ticket.connection_id),
  ) =>
    ticketMilestoneFields(
      projectId,
      ticket,
      capabilities,
      milestoneRegistry.listing(projectId)?.milestones ?? [],
      editable,
    );
  const composerMilestoneChoices = (current: string) =>
    milestoneAssignmentChoices(milestoneRegistry.listing(selectedProjectId.value)?.milestones ?? [], current);
  const openBulkMilestone = (keys: string[]) => {
    const current = project();
    if (current) void milestoneRegistry.refresh(current);
    ticketSchedule.openBulk(keys);
  };
  const milestoneSurfaceProject = computed(() => {
    const current = project();
    const linked = linkedReaderStack.value.at(-1);
    if (linked?.open && linked.activeTab === 'timeline')
      return projects.value.find((candidate) => candidate.id === linked.projectId);
    if (
      composerExpanded.value ||
      (!inspectorCollapsed.value && inspectorTab.value === 'timeline' && selectedTicket.value !== null) ||
      (readerOpen.value && readerTab.value === 'timeline')
    )
      return current;
    return undefined;
  });
  const disposeMilestoneSurface = effect(() => {
    const current = milestoneSurfaceProject.value;
    if (current) void milestoneRegistry.refresh(current);
  });
  const supportsDetailsAutosize = CSS.supports('field-sizing', 'content');
  const detailsSourceSizing = (presentation: TicketEditorPresentation) => ({
    height:
      coarsePointer.value && supportsDetailsAutosize
        ? undefined
        : manuallyResizedTicketEditorHeight(
            document.documentElement.style.getPropertyValue(ticketEditorSizeVariable('details', presentation)),
          ),
    finePointerResize: supportsDetailsAutosize,
  });
  const { notWorkingSurfaceProps, attachmentItems, selectedInspectorProps, previewInspectorProps } =
    createInspectorSurface({
      ago,
      api,
      attachmentContext,
      attachmentLabelEditing,
      attachmentLabelConflict,
      attachmentFilenameEditing,
      attachmentMessage,
      attachmentsEditableFor,
      blockers: () => ticketBlockersController.sectionProps(),
      blockedReasonDraft,
      blockedReasonEditing,
      canAddNotes,
      canDeleteNotes,
      canEditAttachments,
      canRemoveAttachments,
      canEditNotes,
      canEditStartedPhaseSelected,
      canUpdateSelected,
      canUseAttachments,
      capabilitiesFor,
      codeReview,
      codeReviewLoading,
      codeReviewMessage,
      composingNote,
      defaultProviders,
      detailsDraft,
      detailsMode,
      detailsSourceSizing: () => detailsSourceSizing('sidebar'),
      duplicateBacklinkState,
      duplicateTargetFor,
      editingNoteId,
      expandedCodeReviewCommits,
      fieldConflict,
      fieldConflictResolution,
      feedbackChoiceSelections: readerFeedbackChoiceSelections,
      inspectorTab,
      milestoneFields,
      liveClaimNotice,
      ticketJobs,
      advisoryClaimNotice,
      noteDeliveryNotice,
      newNoteDraft,
      noteDraft,
      noteWindows,
      notes,
      pendingOperationsFor,
      priority,
      project,
      readerOpen,
      selectedTicket,
      status,
      tagSuggestions,
      timeline,
      timelineUsage,
      titleDraft,
      titleEditingSurface,
    });
  const { gallerySourceFor, readerLayersSurfaceProps, phoneReaderViews } = createReaderLayersSurface({
    pendingTicketReader,
    upNextDisabledReasonFor,
    ago,
    attachmentContext,
    attachmentItems,
    attachmentLabelEditing,
    attachmentLabelConflict,
    attachmentFilenameEditing,
    attachmentMenuSurfaceProps,
    attachmentMessage,
    canAddNotes,
    canDeleteNotes,
    canEditAttachments,
    canRemoveAttachments,
    canEditNotes,
    canEditStartedPhaseFor,
    canEditStartedPhaseSelected,
    canUpdateSelected,
    canUseAttachments,
    changeEvidenceSurfaceProps,
    codeReview,
    codeReviewLoading,
    codeReviewMessage,
    composingNote,
    duplicateTargetFor,
    expandedCodeReviewCommits,
    followUpLinkFor: (projectId, connectionId) =>
      followUpLinkAvailability(
        defaultProviders.value[projectId]?.sources.find((source) => source.connectionId === connectionId),
      ),
    followUpLinkDialogFor: (readerScope) => followUpLinkController.dialogFor(readerScope),
    blockersFor: (readerScope) => ticketBlockersController.sectionProps(readerScope),
    blockerDialogFor: (readerScope) => ticketBlockersController.dialogFor(readerScope),
    milestoneFields,
    fieldConflict,
    fieldConflictResolution,
    linkedReaderStack,
    liveClaimNotice,
    ticketJobs,
    advisoryClaimNotice,
    noteDeliveryNotice,
    newNoteDraft,
    noteWindows,
    notes,
    pendingOperationsFor,
    priority,
    project,
    projects,
    readerBlockedReasonDraft,
    readerBlockedReasonEditing,
    readerDetailsDraft,
    readerDetailsMode,
    detailsSourceSizing: () => detailsSourceSizing('reader'),
    readerEditingNoteId,
    readerFeedbackChoiceSelections,
    readerInlineFeedbackReplies,
    feedbackResponseDrafts,
    readerLargeText,
    readerNoteDraft,
    readerOpen,
    phone: () => viewportMobile.value,
    readerTab,
    selectedTicket,
    status,
    tagSuggestions,
    timeline,
    timelineUsage,
    titleDraft,
    titleEditingSurface,
  });
  const ticketGroups = createTicketGroupsController({
    project,
    api,
    tickets,
    selectedView,
    capabilitiesFor,
    executeBulkTicketAction,
    refreshProject: (options) => refreshProject(options),
    showToast,
  });
  // Project Settings › Claim backends (HS2-VXGJTD): both scopes' claim backends and bindings.
  const claimBackends = createClaimBackendSettings<Project>({
    project,
    transport: (current) => new Api(current.apiPath, ''),
    confirm: (options) => confirmation.request(options),
    notify: showToast,
  });
  // Project Settings › Remote changes (HS2-9DHKTF): machine connections and this project's bindings.
  const remoteChange = createRemoteChangeSettings<Project>({
    project,
    transport: (current) => new Api(current.apiPath, ''),
    confirm: (options) => confirmation.request(options),
    notify: showToast,
  });
  // Its connection health and last hints follow the host channel while the page shows, never a timer.
  let remoteChangeFollow: { key: string; stop: () => void } | undefined;
  const disposeRemoteChangeFollow = effect(() => {
    const current = viewMode.value === 'settings' && settingsCategory() === 'remote-change' ? project() : undefined,
      key = current ? `${current.id}\u0000${current.apiPath}` : undefined;
    if (remoteChangeFollow?.key === key) return;
    remoteChangeFollow?.stop();
    remoteChangeFollow = undefined;
    if (!current || key === undefined) return;
    const projectId = current.id;
    remoteChangeFollow = {
      key,
      stop: remoteChange.followHealth(projectId, realtimeChannels.get(current.apiPath, 'host'), () => {
        if (project()?.id === projectId) void remoteChange.refresh();
      }),
    };
  });
  // Project Settings › Automation (HS2-Q60S9A): the project's ordered automation rules.
  const automationRules = createAutomationRulesSettings<Project>({
    project,
    read: async (current) => (await new Api(current.apiPath, '').automationRules(current.id)).rules,
    write: async (current, rules) => (await new Api(current.apiPath, '').saveAutomationRules(current.id, rules)).rules,
    confirm: (options) => confirmation.request(options),
  });
  // Project Settings › Automation's built-in rules (HS2-FK6PBA), each off until the project turns it on.
  const automationBuiltIns = createAutomationBuiltInsSettings<Project>({
    project,
    read: async (current) => (await new Api(current.apiPath, '').automationBuiltIns(current.id)).rules,
    write: async (current, enabled) =>
      (await new Api(current.apiPath, '').saveAutomationBuiltIns(current.id, enabled)).rules,
  });
  /** HS2-549969: Settings › Automation's selectable ids, in display order. */
  const automationItemIds = (projectId: string): string[] =>
    automationSelectionIds(automationBuiltIns.view(projectId).rules, automationRules.view(projectId).rules);
  // HS2-549969: rules that leave Settings › Automation (deleted here, elsewhere, or by the CLI) leave its selection.
  effect(() => {
    const current = project();
    if (!current) return;
    setSettingsSelection(
      current.id,
      AUTOMATION_SETTINGS_PAGE,
      pruneSettingsSelection(settingsSelectionOf(current.id, AUTOMATION_SETTINGS_PAGE), automationItemIds(current.id)),
    );
  });
  // Project Settings › Ticket guidance (HS2-6HNKGA): `auto_context` per category and tag, in every scope.
  const ticketGuidance = createTicketGuidanceSettings({
    client: (projectId, quiet) => {
      const current = project();
      return current?.id === projectId ? new Api(current.apiPath, '', { trackBusy: !quiet }) : undefined;
    },
    categories: () => DEFAULT_TICKET_CATEGORIES,
    machine: () => hostHealth.state.value.snapshot?.host.name,
    confirm: (options) => confirmation.request(options),
    sharedWrite: () => {
      showToast(SHARED_SETTING_WRITE_TOAST);
    },
  });
  // Project Settings › Ticket groups (HS2-GXKX1Q): every group, with rename, merge, and delete.
  const ticketGroupSettings = createTicketGroupSettingsController({
    project,
    api,
    confirm: (options) => confirmation.request(options),
    refreshProject: () => refreshProject({ showLoading: false }),
    refreshTicketGroups: () => ticketGroups.refreshGroups(),
    openNewGroup: () => {
      ticketGroups.openNewGroup([], true);
    },
    openRenameGroup: (group, name) => {
      ticketGroups.openRenameGroup(group, name);
    },
    viewGroupTickets: (group) => {
      // The project's tickets in this group: the ticket view with a group chip, across All Tickets.
      // A name several groups share is filtered by id.
      switchWorkspaceView(ticketViewMode.value);
      replaceTicketSearch(
        workspaceSearchModel,
        `group:"${(group.duplicate ? group.id : group.name).replaceAll('"', '')}" `,
      );
      searchOpen.value = true;
      setAllTicketsSearch(true);
    },
    selectedIds: (projectId) => settingsSelectionOf(projectId, 'groups').ids,
    pruneSelection: (projectId, listed) => {
      setSettingsSelection(
        projectId,
        'groups',
        pruneSettingsSelection(settingsSelectionOf(projectId, 'groups'), listed),
      );
    },
    showToast,
  });
  // Add to Group › Automatic asks the project's default AI tool (ai.defaults) in a private one-shot
  // drive connection; the corner status shows it running and the result is an ordinary group write
  // (HS2-4C32A0).
  const automaticTicketGrouping = createAutomaticTicketGrouping({
    project,
    driveClient: (current) => new Api(current.apiPath),
    // HS2-G86TV3: the default tool, then its Backup AI Providers, skipping any not installed.
    selections: () => {
      const order = configuredAiToolOrder(aiDefaults.value);
      return (order.length > 0 ? order : [normalizedAiSelection().tool])
        .filter((id) => aiTools.value.some((tool) => tool.id === id))
        .map((tool) => normalizedAiSelection({ tool }));
    },
    toolLabel: aiToolLabel,
    groups: () => ticketGroups.groups(),
    rowsFor: (keys) => tickets.value.filter((ticket) => keys.includes(ticket.qualified_id)),
    disabledReason: (slugs) => ticketGroups.disabledReason(slugs),
    assignExisting: (slugs, group) => ticketGroups.setGroup(slugs, group),
    assignNew: (name, slugs) => ticketGroups.createAndAssignGroup(name, slugs),
    showToast,
    busy: automaticGroupBusy,
  });
  // Load the project's group summaries on project load, and again when loaded tickets store a
  // group id they do not name; this follows ticket changes and never polls (HS2-9KZSD4). The read
  // waits for the next frame so a warm project switch paints from cache first (HS2-8YHY6V).
  effect(() => {
    void project();
    trackReactiveRead(tickets.value);
    requestAnimationFrame(() => {
      ticketGroups.syncGroups();
    });
  });
  const { workspaceSurfaceProps } = createWorkspaceSurface({
    ticketGroups,
    searchScope,
    boardColumnLoading,
    boardColumnPages,
    continueProgressiveTicketRendering,
    corruptRecovery,
    corruptTickets,
    error,
    hideVerifiedColumn,
    loading,
    notificationView,
    targetedPermission,
    clientNotifications,
    partialSourcesByProject,
    project,
    projectPendingPermissions,
    projectPermissionHistory,
    renderedTicketLimit,
    row,
    searchMatchKeys,
    searchQuery,
    searchTokens,
    selectedCorruptKey,
    selectedProjectId,
    selectedView,
    settingsWorkspace,
    ticketCollectionState,
    ticketCountsByProject,
    ticketNextCursor,
    ticketPageLoading,
    tickets,
    ticketViewTitle,
    viewMode,
    viewportMobile,
    visibleTickets,
    workspaceSearchActive,
    workerViews,
    workerFocusMilestones: () => {
      const current = project();
      return current ? workFocusMilestones(current) : undefined;
    },
    workerDetails,
    workerSort: () => ({ sort: sort.value, sortDirection: sortDirection.value }),
    workerErrors,
    workerSources,
    workerLoading,
    workerShowPast: () => {
      const current = project();
      return current !== undefined && workerShowPast.value === current.id;
    },
    providerQueue: () => {
      const current = project();
      if (!current) return;
      const sources = providerQueueSources(current.id);
      if (sources.length === 0) return;
      const selected = providerQueueSelection.value;
      const selection =
        selected?.projectId === current.id && sources.some((source) => source.connectionId === selected.connectionId)
          ? selected.connectionId
          : '';
      return { sources, selection, state: selection ? providerQueueState.value : { kind: 'idle' } };
    },
    selectedTicketQualifiedId: () => selectedTicket.value?.qualified_id,
    milestoneFocus: milestoneFocusFor,
    pagedBoardStart: () => pagedBoardStart.value,
    systemJobs: () => {
      trackReactiveRead(jobsClock.value);
      return systemJobColumns(
        projects.value,
        Object.fromEntries(Object.entries(jobs.resources.value).map(([id, resource]) => [id, resource?.state.value])),
        (id) => serverClocks.now(id),
      );
    },
    jobs: () => {
      const projectId = selectedProjectId.value;
      const resource = jobs.resources.value[projectId];
      trackReactiveRead(jobsClock.value);
      const state = resource?.state.value;
      return state && collectionShowsJobs(state) ? { projectId, state, now: serverClocks.now(projectId) } : undefined;
    },
    orchestrationView: () => ({
      timeline: orchestrationView.timeline.value,
      loading: orchestrationView.loading.value,
      error: orchestrationView.error.value,
      planHealth: orchestrationView.planHealth.value,
      stepName: orchestrationView.stepName,
      busy: orchestrationView.busy.value,
      layout: viewportMobile.value ? 'paged' : 'grid',
      selectedStep: orchestrationView.selectedStep.value,
      collapsedGroups: orchestrationView.collapsedGroups(),
      propose: orchestrationView.proposeAvailability(),
      planning: orchestrationView.planning.value,
      defaultGoal: orchestrationView.defaultGoal.value,
      showPlanner: orchestrationView.plannerShowable(),
      templates: true,
    }),
  });
  const { terminalRailSurfaceProps } = createTerminalRailSurface({
    sourceNameFor: ticketSourceName,
    ticketGroups,
    activeWorkspaceSort,
    allTicketsSearchAvailable,
    capabilitiesFor,
    customViewsFor,
    hideVerifiedColumn,
    pendingPermissions,
    permissionHistory,
    project,
    projects,
    projectTicketCounts,
    row,
    searchHelpOpen,
    searchMatchKeys,
    searchOpen,
    searchScope,
    searchQuery,
    searchTokens,
    previewInspectorProps,
    selectedInspectorProps,
    selectedRows,
    selectedTicket,
    selectedTicketKeys,
    selectedView,
    sort,
    sortDirection,
    terminalRailScreen,
    tickets,
    ticketSearchKey,
    ticketViewActionSpec,
    ticketViewTitle,
    viewMode,
    workspaceSearchModel,
  });
  const { HotSheetShell } = createHotSheetShell({
    systems,
    sourceNameFor: ticketSourceName,
    minimizedTickets: () => minimizedDialogs.items(),
    minimizedTicketGroups: () =>
      minimizedDialogs.groups().map((group) => ({ label: group.label, tickets: group.items })),
    // HS2-0HST1D: New Template… waits for the template list's first read.
    orchestrationTemplateAddDisabledReason: (projectId) => {
      const list = orchestrationSurface.templates.lists.value[projectId];
      return (list?.loading ?? true) && !list?.templates.length ? 'Templates are loading.' : undefined;
    },
    // HS2-H9ZRQM: Add Project… waits for the projects' first read, and says why projects cannot be added.
    orchestrationProjectAddDisabledReason: (projectId) => {
      const current = project();
      return current?.id === projectId
        ? orchestrationSurface.projectAddDisabledReason(current)
        : 'Projects are loading.';
    },
    // HS2-S0AC2V: Milestones' one selected card, which the inspector shows, is the toolbar "…"'s selection.
    // HS2-H9ZRQM: Orchestration's chosen project or else its selected templates.
    ownedSettingsSelection: (projectId, page) =>
      page === MILESTONE_SETTINGS_PAGE
        ? { ids: milestoneSettingsSelectedIds(projectId) }
        : page === ORCHESTRATION_TEMPLATES_SETTINGS_PAGE
          ? orchestrationSettingsSelection(projectId)
          : undefined,
    settingsInspector: (current) =>
      settingsCategory() === 'milestones'
        ? milestoneInspector(current.id)
        : orchestrationSurfaceRef.current?.inspector(current),
    desktopRemoteServers,
    announcerTrigger: announcerController.trigger,
    announcerPanel: announcerController.panel,
    searchScope,
    allTicketsSearchAvailable,
    appRegionSize,
    capabilitiesFor,
    conversationOpen,
    corruptRecovery,
    corruptTickets,
    customViewsFor,
    globalWorkspaceSurfaceProps,
    haltedSessionsController,
    noteDeliveryPopup,
    hs1MigrationProject,
    hs1SourceIdentity,
    initialProjectRestorePending,
    inspectorCollapsed,
    inspectorSize,
    magnifiedTerminalKey,
    migrationConnectionErrors,
    migrationJobDetails,
    migrationJobsByRoot,
    mobileTerminalFocus,
    notificationsPaused,
    notificationView,
    partialSourcesByProject,
    pendingPermissions,
    pendingRestoreEntries,
    pairingRequestCount: () => pairingRequests.waiting.value.length + pairingRequests.renewals.value.length,
    permissionCount: (projectId?: string) =>
      permissionCount(projectId) + clientNotifications.pending(projectId ?? selectedProjectId.value).length,
    // HS2-VA5MGY: a tab badge counts its own requests; machine-scope requests show on the toolbar bell only.
    projectTabNotificationCount: (projectId: string) =>
      projectTabPermissionCount(projectId) + clientNotifications.pending(projectId).length,
    workersLive: (projectId: string) =>
      workersLive(projectLiveSummary(sidebarLiveStates.forProject(projectId), liveClock.value)),
    jobInspector: () => {
      const current = selectedJob.value;
      if (!current) return;
      trackReactiveRead(jobsClock.value);
      return jobInspectorPanel(current.group, {
        projectId: current.projectId,
        now: serverClocks.now(current.projectId),
        details: current.details,
      });
    },
    orchestration: {
      available: (projectId: string) => orchestrationView.isOrchestrationProject(projectId),
      pageHeader: () => {
        const timeline = orchestrationView.timeline.value;
        // The first-run empty state says it all; no status header repeats it.
        return timeline && timeline.phase !== 'no_projects' ? (
          <OrchestrationToolbar
            timeline={timeline}
            propose={orchestrationView.proposeAvailability()}
            update={orchestrationView.updateAvailability()}
            question={orchestrationView.question.value?.slug}
            defaultGoal={orchestrationView.defaultGoal.value}
            busy={orchestrationView.busy.value}
            planning={orchestrationView.planning.value}
            showPlanner={orchestrationView.plannerShowable()}
            showOverview={viewportMobile.value}
            templates
            triggers
          />
        ) : undefined;
      },
      inspector: () =>
        orchestrationInspectorPanel({
          compact: viewportMobile.value,
          item: orchestrationView.selected(),
          timeline: orchestrationView.timeline.value,
          details: orchestrationView.details.value,
          busy: orchestrationView.busy.value,
          overview: orchestrationView.overview.value,
          projectName: project()?.name,
        }),
    },
    permissionPopupSurface,
    permissionPopupInSettings,
    project,
    projectRestoreFailures,
    projectRestoreRank,
    projects,
    minimizedProjectIds,
    remotePlaceholders: remoteReconnect.placeholders,
    remoteApprovalReminder: (projectId: string | undefined) => {
      const bindingId = projectId ? parseRemoteProjectId(projectId)?.bindingId : undefined;
      return (
        (bindingId ? approvalReminders.reminder(bindingId) : undefined) ??
        approvalReminders.reminder(BROWSER_APPROVAL_SCOPE)
      );
    },
    deviceCertificateBanner: () => {
      const notice = deviceCertificateNotice(deviceCertificate.status.value, Date.now() / 1000, (seconds) =>
        deviceTime(seconds),
      );
      return notice && <DeviceCertificateBanner notice={notice} busy={deviceCertificate.busy.value} />;
    },
    remoteStreamsDown,
    incompatibleServerName: (target) => {
      if (!serverProtocolNotices.requiresRebuild(target.apiPath)) return undefined;
      if (isRemoteProjectId(target.id)) return target.remoteHost ?? target.name;
      return hostHealth.state.value.snapshot?.host.name ?? 'This Computer';
    },
    projectTabClaimClock,
    projectTerminalDrawerProps,
    projectTicketCounts,
    repositorySizeReport,
    ticketStoreSyncReport,
    ticketStoreSyncRepairState: ticketStoreSync.repairState,
    searchHelpOpen,
    searchOpen,
    guidanceSearchOpen,
    previewInspectorProps,
    selectedCorruptKey,
    selectedInspectorProps,
    selectedProjectId,
    selectedProjectRestoreRoot,
    selectedRows,
    selectedTicket,
    selectedTicketKeys,
    selectedView,
    settingsCategory,
    commandSettingsReady,
    // HS2-6348BN: App Settings › Devices' "+ Device…" pill.
    deviceEnrollmentDisabledReason: () =>
      deviceEnrollmentDisabledReason(
        remoteDevices.list.value,
        remoteDevices.busy.value.includes(DEVICE_ENROLLMENT_ID),
        remoteDevices.state.value === 'forbidden',
      ),
    // HS2-Q10YY2: App Settings › Notifications' Add Channel… and Add Rule… pills.
    // HS2-ZXPBRX: Project Settings › AI tools' Add Backup Provider… pill.
    backupProviderAddDisabledReason,
    notificationSettingsAdd: () => ({
      ready: Boolean(notificationSettings.config.value && notificationSettings.notifiers.value),
      hasChannels: Boolean(notificationSettings.config.value?.channels.length),
    }),
    shellMode,
    statsProjectId,
    sidebarCollapsed,
    sidebarSize,
    sidebarSurfaceProps,
    sort,
    sortDirection,
    terminalDrawerMax,
    terminalDrawerMin,
    terminalDrawerMounted,
    terminalDrawerSelected,
    terminalDrawerTransitioning,
    terminalDrawerVisible,
    terminalGridFullscreen,
    terminalGroups,
    terminalHiddenCount,
    terminalOperationsSurfaceProps,
    terminalRailSurfaceProps,
    terminalVisibility,
    ticketContextMenuSurface,
    ticketViewActionSpec,
    ticketViewTitle,
    viewMode,
    viewportMobile,
    railMotion: breakpointRailMotion.motion,
    phoneEntries,
    phoneReaderViews,
    phoneEntryName: (entry) =>
      entry.kind === 'inspector'
        ? 'Details'
        : entry.kind === 'loading'
          ? entry.slug
          : entry.frameId === PHONE_WORKSPACE_READER
            ? (selectedTicket.value?.slug ?? selectedRows().at(0)?.slug ?? 'Ticket')
            : (linkedReaderStack.value.find((frame) => frame.id === entry.frameId)?.ticket.slug ?? 'Ticket'),
    projectTabActionCompact,
    projectDashboardsFolded,
    workspaceSearchModel,
    guidanceSearchModel,
    workspaceSurfaceProps,
  });

  const appRoot = document.querySelector<HTMLElement>('#app')!;
  // The workspace grid's ticket rail is a Workbench navigation panel (HS2-FY06N4): Kerf's
  // `wireNavStack` animates its push/pop, moves focus into each new view, and reports the back
  // control, which pops the app-owned rail screen. The stack mounts with the terminals shell, so it is
  // (re)wired after any render that mounted a new one.
  let railNavStack: { section: Element; dispose: () => void } | undefined;
  function syncTerminalRailNavStack() {
    const section = appRoot.querySelector(`#app-right-rail [data-component="nav-stack"]`);
    if (section === (railNavStack?.section ?? null)) return;
    railNavStack?.dispose();
    railNavStack = section
      ? {
          section,
          dispose: wireNavStack(section, {
            onBack: () => {
              terminalRailScreen.value = 'root';
            },
          }),
        }
      : undefined;
  }
  // The compact Repository Status drill-down (HS2-3B8345): its back control pops to the list.
  let repositoryNavStack: { section: Element; dispose: () => void } | undefined;
  function syncRepositoryNavStack() {
    const section = appRoot.querySelector('#repository-status-popover [data-component="nav-stack"]');
    if (section === (repositoryNavStack?.section ?? null)) return;
    repositoryNavStack?.dispose();
    repositoryNavStack = section
      ? {
          section,
          dispose: wireNavStack(section, {
            onBack: () => {
              repositoryController.repositoryDetailActive.value = false;
            },
          }),
        }
      : undefined;
  }
  const renderMetrics = import.meta.env.DEV ? createRenderMetrics(appRoot) : undefined;
  const activeTicketCollectionKey = () => `${selectedProjectId.value}:${selectedView.value}`;
  const ticketScrollRoot = () => appRoot.querySelector<HTMLElement>('.app-shell__workspace') ?? appRoot;
  const ticketScrollScope = () => ({
    project: selectedProjectId.value,
    mode: `${shellMode.value}:${viewMode.value}`,
    view:
      viewMode.value === 'notifications'
        ? notificationView.value
        : viewMode.value === 'settings'
          ? settingsCategory()
          : selectedView.value,
  });
  const initialRenderedTicketCollectionKey = activeTicketCollectionKey();
  let initialProjectRestoreComplete = false;
  if (renderMetrics)
    (window as typeof window & { __hotsheetRenderMetrics?: typeof renderMetrics }).__hotsheetRenderMetrics =
      renderMetrics;
  const { HotSheetApp } = createHotSheetApp({
    activeTicketCollectionKey,
    aiConversationSurface,
    aiFeedbackDialog,
    noteMetadataDialog,
    noteRepairProblemDraft: () => noteRepairProblem.value,
    confirmation,
    appRoot,
    appTabContextMenu,
    attachmentMenuSurfaceProps,
    bulkTicketDialog,
    ticketScheduleDialog: ticketSchedule.presentation,
    composerMilestoneChoices,
    bulkUpdateProgress,
    aiTaskStatus: automaticGroupBusy,
    canStageNewTicketAttachments,
    changeEvidenceSurface,
    commandDialogSurface,
    attachmentRepairDialog: () => <AttachmentRepairDialog state={attachmentRepair.presentation()} />,
    workerGitStatusDialog: () => (
      <WorkerGitStatusDialog state={workerGitStatus.dialog.value} compact={viewportMobile.value} />
    ),
    deviceCertificateDialog: () => {
      const dialog = deviceCertificate.dialog.value,
        status = deviceCertificate.status.value;
      return (
        dialog &&
        status && (
          <DeviceCertificateDialog
            name={status.name}
            dialog={dialog}
            downloading={deviceCertificate.busy.value}
            error={deviceCertificate.error.value}
          />
        )
      );
    },
    milestoneDialog: () => (
      <MilestoneDialog
        state={milestoneWorkspace.dialog.value}
        milestones={milestoneRegistry.listing(selectedProjectId.value)?.milestones ?? []}
        compact={viewportMobile.value}
      />
    ),
    orchestrationDecisionsDialog: () => (
      <>
        <OrchestrationDecisionsDialog
          state={orchestrationView.decisionsDialog.value}
          timeline={orchestrationView.timeline.value}
        />
        <OrchestrationTemplateDialog state={orchestrationView.templateDialog.value} compact={viewportMobile.value} />
        <OrchestrationTemplateEditor {...orchestrationSurface.templateEditor()} compact={viewportMobile.value} />
        <OrchestrationTriggerDialog state={orchestrationView.triggerDialog.value} compact={viewportMobile.value} />
      </>
    ),
    composerAttachmentError,
    composerAttachmentMessage,
    composerAttachments,
    composerUnrestoredAttachments,
    composerCategory,
    composerDetails,
    composerExpanded,
    composerClosing,
    composerScreening,
    composerSubmitting,
    composerTitle,
    followUpSource,
    composerUpNext,
    composerPriority,
    composerMilestone,
    composerBacklog,
    composerLastDestination,
    composerDestinationOptionsOpen,
    conversationExportDialog,
    conversationOpen,
    conversationRenderRevision,
    syncConversationStreams,
    turnClockText,
    corruptTickets,
    createdGitTicketStore,
    customViewsFor,
    defaultProvider,
    defaultProviders,
    deferContainedListScrollRestore,
    error,
    refreshError,
    gallerySurface,
    githubAuth,
    HotSheetShell,
    hs1MigrationBusy,
    hs1MigrationError,
    hs1MigrationProject,
    loading,
    manualModelDialog,
    aiLaunchDialog: aiLaunchDialog.state,
    newTicketSource,
    notWorkingError,
    notWorkingFiles,
    notWorkingUnrestoredFiles,
    notWorkingNote,
    notWorkingScreening,
    notWorkingSubmitting,
    notWorkingSurfaceProps,
    notWorkingTarget,
    permissionRevision,
    project,
    projectCloseDialog,
    projectDialogError,
    projectDialogOpen,
    projectSourceChoiceOpen,
    desktopRemoteDialogOpen,
    desktopRemoteFormOpen,
    desktopRemoteServers,
    desktopRemoteEditing,
    desktopRemoteDiscovery,
    desktopRemotePairing,
    desktopRemoteBundle,
    desktopRemoteFormDraft,
    desktopRemoteBusy,
    desktopRemoteError,
    providerAccountChoice,
    providerAccounts,
    providerConnections,
    providerEditingId,
    providerRemovingId,
    providerSettingsBusy,
    providerSettingsError,
    providerSetupKind,
    readerLayersSurfaceProps,
    remoteProjectCheckouts,
    remoteProjectDialogOpen,
    remoteProjectError,
    remoteProjectLoading,
    initialRenderedTicketCollectionKey,
    renderMetrics,
    repositoryStatusSurface,
    savedViewBusy,
    savedViewDeleteBusy,
    savedViewDeleteError,
    savedViewDeleteTargetId,
    savedViewDialogMode,
    savedViewDialogOpen,
    savedViewDialogSession,
    savedViewError,
    savedViewHelpOpen,
    savedViewName,
    savedViewSearchModel,
    searchMatchKeys,
    shellMode,
    consumeSkipNextTicketMotion: () => {
      const skip = skipNextTicketMotion;
      skipNextTicketMotion = false;
      return skip;
    },
    syncAttachmentGalleryMeasurement,
    syncRepositoryNavStack,
    syncRepositoryPaginationObserver,
    syncTerminalDrawerMaximum,
    syncTerminalRailNavStack,
    syncTerminalViewportMounts,
    syncRowFocus: () => {
      ticketRowFocus.sync();
      conversationRowFocus.sync();
    },
    terminalBulkInput,
    terminalCopy,
    terminalDashboardLoading,
    terminalDashboardSizeObserver,
    terminalDrawerSizeObserver,
    terminalDrawerVisible,
    terminalEditMenu,
    terminalPaste,
    terminalRename,
    terminalVisibility,
    terminalVisibilityContextMenu,
    terminalVisibilityDialogScope,
    terminalVisibilityNamePrompt,
    followUpLinkDialog: followUpLinkController.dialog,
    ticketBlockerDialog: ticketBlockersController.dialog,
    ticketCloseDialog,
    ticketCollectionState,
    ticketLinkChoice,
    ticketRenderScheduled: () => ticketRenderScheduled,
    tickets,
    ticketScrollMemory,
    ticketScrollRoot,
    ticketScrollScope,
    ticketSourceRemoteBusy,
    ticketSourceRemoteError,
    ticketSourceSetupError,
    ticketSourceSetupNavigation,
    ticketSourceSetupProject,
    unhealthyServerRecovery,
    unhealthyServerRecoveryBusy,
    viewMode,
    workspaceSearchActive,
    terminalScopeGroups,
    minimizedProjectIds: () => minimizedProjectIds.value,
  });
  mount(appRoot, withControlledOpen(appRoot, HotSheetApp));
  const disposeTicketScrollClamps = wireTicketScrollClampGuard(appRoot, ticketScrollClamps);
  const disposeStandby = standby.wire();
  // Kerf drives the shell rails' resizing and persistence (HS2-P289N2) and, through their `collapsed`
  // signals, the phone overlays' exclusivity, Escape/outside-press dismissal, focus trap, and focus
  // return (HS2-Y1B1Y1); the terminal drawer keeps the app's own drag for its measured maximum and
  // drag-past-minimum collapse.
  // The phone work area is Kerf's compact navigation stack (HS2-AZTESX, KF-CD05D5). The app's own
  // viewport breakpoint decides it (`viewportMobile`, rendered as `compactNavigation.active`), so it
  // never disagrees with the rest of the phone layout; Kerf measures into a signal of its own and wires
  // the stack's push/pop motion, focus, and Back, which goes through the browser history.
  const phoneHistory = createPhoneNavigationHistory({
    history: window.history,
    depth: () => phoneEntries.peek().length,
    popTo: (depth) => {
      void popPhoneNavigation(depth);
    },
  });
  window.addEventListener('popstate', (event) => {
    phoneHistory.popState(event.state);
  });
  effect(() => {
    const depth = phoneEntries.value.length;
    queueMicrotask(() => {
      phoneHistory.sync(depth);
    });
  });
  // Back keeps the list's scroll position (HS2-AZTESX decision 6). The stack keeps the root view mounted,
  // but WebKit resets the scroll of a hidden scroller, so the root's scroll offsets are recorded on the
  // first push and restored once the root shows again.
  let phoneRootScroll: [Element, number][] = [],
    phoneDepth = 0;
  effect(() => {
    const depth = phoneEntries.value.length;
    if (phoneDepth === 0 && depth > 0) {
      const main = appRoot.querySelector('.app-shell__main');
      phoneRootScroll = main
        ? [main, ...main.querySelectorAll('*')].flatMap((node): [Element, number][] =>
            node.scrollTop > 0 ? [[node, node.scrollTop]] : [],
          )
        : [];
    } else if (phoneDepth > 0 && depth === 0) {
      const saved = phoneRootScroll;
      phoneRootScroll = [];
      const restore = () => {
        for (const [node, top] of saved) if (node.isConnected && node.scrollTop !== top) node.scrollTop = top;
      };
      requestAnimationFrame(() => {
        restore();
        requestAnimationFrame(restore);
      });
    }
    phoneDepth = depth;
  });
  // Escape steps back like Kerf's Back, unless an editor, menu, or dialog owns it.
  document.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape' || event.defaultPrevented || phoneEntries.peek().length === 0) return;
    const target = event.target instanceof Element ? event.target : null;
    if (
      target?.closest(
        'input, textarea, select, kui-select, [contenteditable]:not([contenteditable="false"]), [role="menu"], [role="listbox"], dialog, wa-dialog',
      ) ||
      document.querySelector('dialog:modal, wa-dialog[open], #change-evidence-dialog:popover-open')
    )
      return;
    event.preventDefault();
    phoneHistory.back();
  });
  const compactNavigationMeasured = signal(viewportMobile.peek());
  wireWorkbench(appRoot, {
    id: APP_WORKBENCH_ID,
    compactNavigation: {
      at: MOBILE_BREAKPOINT - 1,
      active: compactNavigationMeasured,
      onBack: () => {
        phoneHistory.back();
      },
    },
    panels: {
      // Menus and dialogs a phone overlay launches keep it open (HS2-5APX20, Kerf `keepOpenOn`).
      leftRail: {
        size: sidebarSize,
        storageKey: 'hotsheet.layout.app-left-rail.size',
        collapsed: sidebarCollapsed,
        keepOpenOn: isSidePanelPortal,
      },
      rightRail: {
        size: inspectorSize,
        storageKey: 'hotsheet.layout.app-right-rail.size',
        collapsed: inspectorCollapsed,
        keepOpenOn: isSidePanelPortal,
      },
    },
  });
  const disposeSidebarPages = wirePagedViews(appRoot, {
    onPageChange: (page, view) => {
      if (view === GRID_SIDEBAR_PAGED_VIEW_ID) terminalOperationsSurface.selectGridSidebarPage(page);
      if (view === PROJECT_SIDEBAR_PAGED_VIEW_ID) selectProjectSidebarPage(page);
    },
  });
  const disposeToolbarVisibility = wireWorkspaceToolbarVisibility(appRoot);
  const disposeTicketSchedule = wireTicketSchedule(document.body, ticketSchedule);
  // Project Settings › Automation (HS2-Q60S9A): New Rule…, each rule's menu, and its dialog.
  // Project Settings › Claim backends (HS2-VXGJTD): Add Backend…, the bindings' buttons, row menus, dialog.
  const disposeClaimBackendSettings = wireClaimBackendSettings(document.body, {
    open: claimBackends.open,
    test: (id) => {
      void claimBackends.test(id);
    },
    generateKey: (id) => {
      void claimBackends.generateKey(id);
    },
    remove: (scope, id) => {
      void claimBackends.remove(scope, id);
    },
    unbindNamespace: (scope, namespace) => {
      void claimBackends.unbindNamespace(scope, namespace);
    },
    unbindSource: (scope, source) => {
      void claimBackends.unbindSource(scope, source);
    },
    changeDraft: claimBackends.changeDraft,
    submit: (form) => {
      void claimBackends.submit(form);
    },
    cancel: claimBackends.cancel,
    retry: () => {
      void claimBackends.retry();
    },
  });
  // Project Settings › Remote changes (HS2-9DHKTF): Add Connection…, Bind Source…, row menus, dialog.
  const disposeRemoteChangeSettings = wireRemoteChangeSettings(document.body, {
    open: remoteChange.open,
    test: (id) => {
      void remoteChange.test(id);
    },
    remove: (id) => {
      void remoteChange.remove(id);
    },
    unbind: (key) => {
      void remoteChange.unbind(key);
    },
    changeDraft: remoteChange.changeDraft,
    submit: (form) => {
      void remoteChange.submit(form);
    },
    cancel: remoteChange.cancel,
    retry: () => {
      void remoteChange.retry();
    },
  });
  const disposeAutomationSettings = wireAutomationSettings(document.body, {
    newRule: automationRules.openNew,
    // HS2-549969: Turn On / Turn Off write the project's rules and the built-in rules apart. A write
    // re-renders the list, which would render the chosen selection menu open again, so every verb
    // closes the menu it came from first.
    setEnabled: (selectionIds, enabled) => {
      settingsSelectionMenu.value = undefined;
      const { builtIns, rules } = automationIdsByKind(selectionIds);
      if (rules.length > 0) void automationRules.setEnabled(rules, enabled);
      if (builtIns.length > 0) void automationBuiltIns.setEnabled(builtIns, enabled);
    },
    edit: (rule) => {
      settingsSelectionMenu.value = undefined;
      automationRules.edit(rule);
    },
    reorder: (sourceIds, target) => {
      void automationRules.reorder(sourceIds, target);
    },
    remove: (rule) => {
      settingsSelectionMenu.value = undefined;
      void automationRules.remove(rule);
    },
    changeDraft: automationRules.changeDraft,
    submit: (form) => {
      void automationRules.submit(form);
    },
    cancel: automationRules.cancel,
    removeFromDialog: () => {
      void automationRules.removeFromDialog();
    },
    retry: () => {
      void automationRules.retry();
      void automationBuiltIns.refresh();
    },
    customize: (rule) => {
      settingsSelectionMenu.value = undefined;
      const builtIn = automationBuiltIns.rule(rule);
      if (builtIn) automationRules.openNew(automationDraftFromBuiltIn(builtIn));
    },
  });
  // Project Settings › Ticket guidance (HS2-6HNKGA): Add Tag Guidance…, each row's menu, and its dialog.
  const guidanceProject = () => project()?.id;
  const disposeTicketGuidanceSettings = wireTicketGuidanceSettings(document.body, {
    addTag: () => {
      const id = guidanceProject();
      if (id) ticketGuidance.addTag(id);
    },
    edit: (kind, key) => {
      const id = guidanceProject();
      if (id) ticketGuidance.edit(id, kind, key);
    },
    turnOff: (kind, key) => {
      const id = guidanceProject();
      if (id) void ticketGuidance.turnOff(id, kind, key);
    },
    reset: (kind, key) => {
      const id = guidanceProject();
      if (id) void ticketGuidance.reset(id, kind, key);
    },
    remove: (key) => {
      const id = guidanceProject();
      if (id) void ticketGuidance.remove(id, key);
    },
    changeDraft: ticketGuidance.changeDraft,
    submit: (form) => {
      void ticketGuidance.submit(form);
    },
    cancel: ticketGuidance.cancel,
    resetFromDialog: () => {
      void ticketGuidance.resetFromDialog();
    },
    retry: () => {
      const id = guidanceProject();
      if (id) void ticketGuidance.refresh(id);
    },
  });
  // Project Settings › Ticket groups (HS2-GXKX1Q); its menus and Merge dialog render in the top layer.
  const disposeTicketGroupSettings = wireTicketGroupSettings(document.body, {
    newGroup: ticketGroupSettings.newGroup,
    viewTickets: ticketGroupSettings.viewTickets,
    rename: ticketGroupSettings.rename,
    merge: ticketGroupSettings.openMerge,
    remove: (group) => {
      void ticketGroupSettings.remove(group);
    },
    mergeSelected: ticketGroupSettings.openMergeSelected,
    migrate: () => {
      void ticketGroupSettings.migrate();
    },
    removeSelected: () => {
      void ticketGroupSettings.removeSelected();
    },
    chooseMergeDestination: ticketGroupSettings.chooseMergeDestination,
    submitMerge: () => {
      void ticketGroupSettings.submitMerge();
    },
    cancelMerge: ticketGroupSettings.cancelMerge,
  });
  // Selectable settings lists (HS2-BR75V8): row selection, the selection menu from right-click or the
  // keyboard menu key (HS2-CK4088), and the workspace toolbar's "…" (HS2-D66S3D).
  const shownSettingsPage = () => {
    const page = viewMode.value === 'settings' ? settingsCategory() : undefined;
    return page && SELECTABLE_SETTINGS_PAGES[page] ? page : undefined;
  };
  const disposeSettingsSelection = wireSettingsSelection(document.body, {
    items: (page) => {
      const current = project();
      if (page === REGISTERED_PROJECTS_SETTINGS_PAGE)
        return (registeredProjects.list.value ?? []).map((item) => item.id);
      if (page === REMOTE_DEVICES_SETTINGS_PAGE) return remoteDevicesItemIds(remoteDevices.list.value);
      if (page === NOTIFICATION_SETTINGS_PAGE) return notificationItemIds(notificationSettings.config.value);
      // HS2-ZXPBRX: the project's backup AI providers, in the order tried.
      if (current && page === AI_BACKUP_SETTINGS_PAGE) return backupProviderIds();
      // HS2-PWVG2Q: the project's ticket sources, in display order.
      if (current && page === TICKET_SOURCES_SETTINGS_PAGE) return ticketSourceIds(current.id);
      // HS2-549969: Settings › Automation's built-in rules, then the project's own.
      if (current && page === AUTOMATION_SETTINGS_PAGE) return automationItemIds(current.id);
      // HS2-0HST1D: Settings › Orchestration's templates, in display order.
      if (current && page === ORCHESTRATION_TEMPLATES_SETTINGS_PAGE) return orchestrationTemplateIds(current.id);
      // HS2-KEMJYW: the recent remembered answers, or the all-answers dialog's rows.
      const answers = permissionRulesSurfaceOf(page);
      if (current && answers) return permissionRuleItems(current.id, answers);
      // HS2-8VAEM7: the project's commands, in display order.
      if (current && page === COMMAND_SETTINGS_PAGE)
        return commandSettingsDefinitions(current.id).map((command) => command.id);
      return current && page === 'groups' ? ticketGroupSettings.listedIds(current.id) : [];
    },
    selection: (page) => {
      const current = project();
      // HS2-S0AC2V: Milestones keeps its one selected card in the milestone workspace.
      if (current && page === MILESTONE_SETTINGS_PAGE) return { ids: milestoneSettingsSelectedIds(current.id) };
      // HS2-H9ZRQM: a chosen project is the page's selection until a template is selected.
      const chosenProject =
        current && page === ORCHESTRATION_TEMPLATES_SETTINGS_PAGE
          ? orchestrationSurface.settings.selected.value[current.id]
          : undefined;
      if (chosenProject) return { ids: [chosenProject] };
      return current ? settingsSelectionOf(current.id, page) : { ids: [] };
    },
    select: (page, next) => {
      const current = project();
      if (!current) return;
      // HS2-KEMJYW: remembered answers refuse a change while a bulk change runs.
      const answers = permissionRulesSurfaceOf(page);
      if (answers) {
        selectPermissionRules(current.id, answers, next);
        return;
      }
      if (page === ORCHESTRATION_TEMPLATES_SETTINGS_PAGE) {
        // HS2-H9ZRQM: selecting a template closes the chosen project, and only templates stay selected.
        const templates = pruneSettingsSelection(next, orchestrationTemplateIds(current.id));
        if (templates.ids.length > 0) orchestrationSurface.settings.closeDetail(current.id);
        setSettingsSelection(current.id, page, templates);
        return;
      }
      setSettingsSelection(current.id, page, next);
    },
    openMenu: (page, at) => {
      const current = project();
      // HS2-S0AC2V: the toolbar "…" opens the selected milestone card's own menu below itself.
      const milestone = current && page === MILESTONE_SETTINGS_PAGE ? milestoneSettingsSelectedIds(current.id) : [];
      if (current && milestone[0] !== undefined)
        openMilestoneCardMenu(appRoot, milestoneSettingsKey(current), milestone[0], at);
      else if (current && page !== MILESTONE_SETTINGS_PAGE)
        settingsSelectionMenu.value = { ...at, projectId: current.id, page };
    },
    currentPage: shownSettingsPage,
    open: (page, id) => {
      if (page === 'groups') ticketGroupSettings.viewTickets(id);
      // HS2-Q10YY2: double-click edits a channel or rule.
      const notification = page === NOTIFICATION_SETTINGS_PAGE ? notificationItemOf(id) : undefined;
      if (notification?.kind === 'channel') notificationSettings.openChannelEditor(notification.id);
      else if (notification) notificationSettings.openRuleEditor(notification.id);
      // HS2-0HST1D: double-click opens a template in the editor.
      const current = project();
      // HS2-549969: double-click edits one of the project's own automation rules.
      const automation = page === AUTOMATION_SETTINGS_PAGE ? automationSelectionItem(id) : undefined;
      if (automation?.kind === 'rule') automationRules.edit(automation.id);
      if (current && page === ORCHESTRATION_TEMPLATES_SETTINGS_PAGE)
        orchestrationSurface.templates.openEdit(current.id, id);
    },
  });
  const disposeMilestoneSettings = wireMilestoneSettings(appRoot, {
    projectKey: () => {
      const current = settingsMilestoneProject();
      return current && milestoneSettingsKey(current);
    },
    pin: (id, pinned) => {
      const current = settingsMilestoneProject();
      if (current) milestoneSettings.pin(current, id, pinned);
    },
    move: (change) => {
      const current = settingsMilestoneProject();
      if (current) milestoneSettings.move(current, change);
    },
    retry: () => {
      const current = settingsMilestoneProject();
      if (current) milestoneSettings.retry(current);
    },
    workFocus: {
      edit: (ids) => {
        const current = settingsMilestoneProject();
        if (current) milestoneWorkFocus.edit(current, ids);
      },
      apply: () => {
        const current = settingsMilestoneProject();
        if (current) void milestoneWorkFocus.apply(current, workFocusMilestones(current));
      },
      discard: () => {
        const current = settingsMilestoneProject();
        if (current) milestoneWorkFocus.discard(current);
      },
      repair: () => {
        const current = settingsMilestoneProject();
        if (current) milestoneWorkFocus.repair(current, workFocusMilestones(current));
      },
      retry: () => {
        const current = settingsMilestoneProject();
        if (!current) return;
        void milestoneRegistry.refresh(current);
        void milestoneWorkFocus.refresh(current);
      },
    },
    select: (id) => {
      milestoneWorkspace.select(id);
      setInspectorVisible(true);
    },
    edit: (id) => {
      milestoneWorkspace.open('edit', id);
    },
  });
  const disposeMilestoneFocus = wireMilestoneFocus(appRoot, {
    projectId: () => project()?.id,
    view: () => selectedView.value,
    choose: chooseMilestoneFocus,
  });
  const disposeMilestones = wireMilestones(document.body, {
    workspace: milestoneWorkspace,
    showTickets: (id) => {
      if (viewportMobile.peek()) setInspectorVisible(false);
      switchWorkspaceView(ticketViewMode.peek());
      replaceTicketSearch(workspaceSearchModel, `milestone:"${id.replaceAll('"', '')}" `);
      searchOpen.value = true;
      setAllTicketsSearch(true);
    },
    // A linked reader by source-qualified identity: inspector members need not be in the loaded list (HS2-Q4BW16).
    openTicket: (member, trigger) => {
      const current = project();
      if (!current) return;
      ticketLinkReturnFocus = trigger;
      void openTicketLinkMatch(milestoneMemberLink(current, member));
    },
    // HS2-9WXBGF: the ticket menu for this one card's ticket; the workspace selection stays as it is.
    openTicketMenu: (member, x, y, trigger) => {
      ticketContextMenu.value = {
        ...viewportSafePointerPosition(x, y, window.innerWidth, window.innerHeight),
        ...(trigger ? { trigger } : {}),
        ticketKey: `${member.connection_id}:${member.id}`,
        qualifiedId: `${member.connection_id}:${member.id}`,
        hideUpNext: true,
      };
    },
  });
  const disposeRailToolbarVisibility = wireTicketRailToolbarVisibility(appRoot);
  const projectTabFit = projectTabActionFit((fit) => {
    projectDashboardsFolded.value = fit.dashboardsFolded;
    projectTabActionCompact.value = fit.actionCompact;
  });
  // The desktop project strip unmounts on mobile; the next one starts from the full label (HS2-YATB6S).
  const disposeProjectTabFitReset = effect(() => {
    if (viewportMobile.value) projectTabFit.reset();
  });
  // The drawer rail's search count yields its room at narrow widths (HS2-HPDX81).
  const disposeTerminalSearchCountFit = wireTerminalSearchCountFit(appRoot, (compact) => {
    terminalSearchCountCompact.value = compact;
  });

  const savedViewMenuRoot = document.createElement('div');
  document.body.append(savedViewMenuRoot);
  mount(savedViewMenuRoot, () => (savedViewMenu.value ? <SavedViewContextMenu {...savedViewMenu.value} /> : <></>));
  // HS2-7PSBHQ, HS2-D3JJ49: the Live section's context menu clears a shown CI run, through the selected
  // project's server; its live-state push then removes the chip or row.
  const liveCiMenu = signal<LiveCiMenuState | undefined>(undefined);
  const liveCiMenuRoot = document.createElement('div');
  document.body.append(liveCiMenuRoot);
  mount(liveCiMenuRoot, () => (liveCiMenu.value ? <LiveCiContextMenu {...liveCiMenu.value} /> : <></>));
  wireLiveCiMenu(document.body, {
    menu: liveCiMenu,
    clear: async ({ checkout, reportedAtMs, branch, workflow }) => {
      try {
        await api().clearCiStatus(checkout, reportedAtMs, {
          ...(branch === undefined ? {} : { branch }),
          ...(workflow === undefined ? {} : { workflow }),
        });
      } catch {
        showToast('Could not clear the CI status');
      }
    },
  });

  // Decorative top-of-app "server busy" bars (HS2-MW1V3M). Bar count fills the viewport width and
  // is only recomputed on an actual (debounced) window resize; the strip itself is a fixed overlay.
  const serverBusyBarCount = signal(computeServerBusyBarCount(window.innerWidth));
  let serverBusyResizeTimer: number | undefined;
  window.addEventListener('resize', () => {
    if (serverBusyResizeTimer !== undefined) window.clearTimeout(serverBusyResizeTimer);
    serverBusyResizeTimer = window.setTimeout(() => {
      serverBusyResizeTimer = undefined;
      serverBusyBarCount.value = computeServerBusyBarCount(window.innerWidth);
    }, 150);
  });
  const serverBusyRoot = document.createElement('div');
  document.body.append(serverBusyRoot);
  mount(serverBusyRoot, () => (
    <>
      <ServerBusyBars count={serverBusyBarCount.value} busy={serverBusy.value} />
      <ServerBusyMessage message={serverBusyMessage.value} visible={showLoadingActivity.value && serverBusy.value} />
    </>
  ));
  document.addEventListener(
    'pointerdown',
    (event) => {
      if (
        savedViewMenu.value &&
        !(event.target as Element).closest('[data-context-menu="saved-view"], [data-action="open-saved-view-menu"]')
      )
        savedViewMenu.value = undefined;
    },
    { capture: true },
  );
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') savedViewMenu.value = undefined;
  });

  function beginDetailsEdit(reader = false, frame?: TicketReaderFrame) {
    if (frame) {
      if (!frame.capabilities.update) return;
      const restored = restoreTicketDraft('details', frame.ticket.details, undefined, frame);
      replaceLinkedReaderFrame(frame.id, (current) => ({
        ...current,
        edit: {
          ...current.edit,
          detailsMode: 'write',
          detailsDraft: restored?.draft ?? current.ticket.details,
          detailsBase: restored?.base ?? current.ticket.details,
          detailsGeneration: current.edit.detailsGeneration + 1,
        },
      }));
      if (restored) linkedReaderSaves(frame.id).details.schedule(restored.draft);
      queueMicrotask(() =>
        document.querySelector<HTMLElement>(`[data-reader-frame-id="${frame.id}"] [name="markdown-source"]`)?.focus(),
      );
      return;
    }
    if (!selectedTicket.value || !canUpdateSelected()) return;
    const mode = reader ? readerDetailsMode : detailsMode,
      draft = reader ? readerDetailsDraft : detailsDraft;
    // A crash or reload mid-edit leaves a local recovery copy; continue it on its original base (HS2-RE1PS6).
    const restored = restoreTicketDraft('details', selectedTicket.value.details),
      base = restored?.base ?? selectedTicket.value.details;
    if (reader) {
      readerDetailsEditGeneration += 1;
      readerDetailsDraftBase = base;
    } else {
      detailsEditGeneration += 1;
      detailsDraftBase = base;
    }
    draft.value = restored?.draft ?? selectedTicket.value.details;
    mode.value = 'write';
    if (restored) (reader ? readerDetailsAutosave : detailsAutosave).schedule(draft.value);
    queueMicrotask(() => activeTicketSurface().querySelector<HTMLElement>('[name="markdown-source"]')?.focus());
  }

  let pointerDetailsReader: boolean | undefined,
    pointerDetailsFinish: DetailsFinishTask | undefined,
    pointerDetailsTimer: number | undefined;
  function beginDetailsFinish(reader = false): DetailsFinishTask {
    const autosave = reader ? readerDetailsAutosave : detailsAutosave;
    // A focus loss after a failed save (blur or page hide) resends the open edit (HS2-SJ5TCW, HS2-Y0VRXR).
    if ((reader ? readerDetailsMode : detailsMode).value === 'write')
      autosave.retryFailedSave((reader ? readerDetailsDraft : detailsDraft).value);
    return {
      reader,
      ticketId: selectedTicket.value?.id,
      generation: reader ? readerDetailsEditGeneration : detailsEditGeneration,
      saved: autosave.flush(),
    };
  }
  async function settleDetailsFinish(task: DetailsFinishTask) {
    const saved = await task.saved,
      mode = task.reader ? readerDetailsMode : detailsMode;
    // The user went back into the editor (or typed) while this save ran: keep it open (HS2-7D3MPP).
    const focused = document.activeElement;
    if (
      saved &&
      !(task.reader ? readerDetailsAutosave : detailsAutosave).pending() &&
      !(
        focused instanceof HTMLTextAreaElement &&
        focused.name === 'markdown-source' &&
        Boolean(focused.closest('[data-component="ticket-reader"], [data-reader-part="header"]')) === task.reader
      ) &&
      selectedTicket.value?.id === task.ticketId &&
      (task.reader ? readerDetailsEditGeneration : detailsEditGeneration) === task.generation
    )
      mode.value = 'preview';
    return saved;
  }
  async function finishDetailsEdit(reader = false) {
    return settleDetailsFinish(beginDetailsFinish(reader));
  }
  function completePointerDetailsFinish() {
    if (pointerDetailsTimer !== undefined) window.clearTimeout(pointerDetailsTimer);
    pointerDetailsTimer = undefined;
    const reader = pointerDetailsReader,
      task = pointerDetailsFinish;
    pointerDetailsReader = undefined;
    pointerDetailsFinish = undefined;
    if (task) void settleDetailsFinish(task);
    else if (reader !== undefined) void finishDetailsEdit(reader);
  }
  function schedulePointerDetailsFinish() {
    if (pointerDetailsReader === undefined) return;
    if (pointerDetailsTimer !== undefined) window.clearTimeout(pointerDetailsTimer);
    pointerDetailsTimer = window.setTimeout(completePointerDetailsFinish, 0);
  }
  function activeTicketSurface(): ParentNode {
    // A phone's pushed reader splits into a pinned header and content; editors live in the content.
    return (readerOpen.value ? document.querySelector('[data-component="ticket-reader"]') : null) ?? document;
  }

  const interactionBindingsPort: InteractionBindingsPort = {
    ticketRowFocus,
    conversationRowFocus,
    ticketGroups,
    settingScopes,
    refreshProviderQueue: () => {
      providerQueue.refresh();
    },
    workerGitStatus: {
      open: (worker) => {
        if (viewMode.value === 'workers') workerGitStatus.open(worker);
      },
      refresh: () => {
        workerGitStatus.refresh();
      },
      close: () => {
        workerGitStatus.close();
      },
    },
    togglePastWorkers: () => {
      const current = project();
      if (!current || viewMode.value !== 'workers') return;
      workerShowPast.value = togglePastWorkersFor(workerShowPast.value, current.id);
    },
    // HS2-15VJSS: confirm, then record a commanded departure; the Workers long poll shows it open.
    departReleaseTrain: (source) => {
      // The block names its view's source id; the stream keys each view by its linked connection id.
      const current = project(),
        [connectionId, view] = Object.entries(workerViews.value).find(([, item]) => item.source_id === source) ?? [],
        train = view?.train;
      if (!current || viewMode.value !== 'workers' || !connectionId || !train || train.open_departure || trainDeparting)
        return;
      trainDeparting = true;
      void (async () => {
        try {
          if (!(await confirmation.request(departConfirmation(train)))) return;
          await new Api(current.apiPath).departReleaseTrain(current.id, connectionId);
          showToast('Release train departure open.');
        } catch (error) {
          showToast(`Could not depart the release train. ${errorText(error)}`);
        } finally {
          trainDeparting = false;
        }
      })();
    },
    selectProviderQueueSource: (connectionId) => {
      const current = project();
      if (!current || viewMode.value !== 'workers') return;
      providerQueueSelection.value =
        connectionId && providerQueueSources(current.id).some((source) => source.connectionId === connectionId)
          ? { projectId: current.id, connectionId }
          : undefined;
    },
    orchestrationView: {
      select: (stepId, moved) => {
        orchestrationView.select(stepId);
        // A phone pushes the inspector when a card is chosen, as the ticket views do;
        // an arrow-key move keeps the board in view so the next arrow continues from it (HS2-T4V1TX).
        if (viewportMobile.value && !moved) setInspectorVisible(true);
      },
      showOverview: () => {
        orchestrationView.select();
        setInspectorVisible(true);
      },
      toggleGroup: (group) => {
        orchestrationView.toggleGroup(group);
      },
      start: () => void orchestrationView.start(),
      pause: () => void orchestrationView.pause(),
      propose: () => void orchestrationView.propose(),
      updatePlan: () => void orchestrationView.updatePlan(),
      cancelPlanUpdate: () => void orchestrationView.cancelPlanUpdate(),
      answerQuestion: () => void orchestrationView.answerQuestion(),
      showPlanner: () => {
        orchestrationView.showPlanner();
      },
      chooseProjects: () => {
        orchestrationView.chooseProjects();
      },
      runControl: (control, state) => void orchestrationView.runControl(control, state),
      showRequest: (requestId) => {
        void orchestrationView.showRequest(requestId);
      },
      openGoal: () => void orchestrationView.openGoal(),
      acceptPlan: (operationId) => void orchestrationView.acceptPlan(operationId),
      acceptAllPlans: () => void orchestrationView.acceptAllPlans(),
      runValidation: () => void orchestrationView.runValidation(),
      linkGate: (gateId) => void orchestrationView.linkGate(gateId),
      reopen: (reason) => void orchestrationView.reopen(reason),
      showDecisions: () => {
        orchestrationView.showDecisions();
      },
      loadEarlierDecisions: () => {
        orchestrationView.loadEarlierDecisions();
      },
      closeDecisions: () => {
        orchestrationView.closeDecisions();
      },
      keepCheckedInPlan: () => void orchestrationView.keepCheckedInPlan(),
      templates: {
        open: () => void orchestrationView.openTemplates(),
        select: (templateId) => {
          orchestrationView.selectTemplate(templateId);
        },
        editInput: (key, value, commit) => {
          orchestrationView.editTemplateInput(key, value, commit);
        },
        chooseStep: (step, create) => {
          orchestrationView.chooseTemplateStep(step, create);
        },
        apply: () => void orchestrationView.applyTemplate(),
        openSave: () => {
          orchestrationView.openSaveTemplate();
        },
        editSave: (change) => {
          orchestrationView.editSaveTemplate(change);
        },
        cancelSave: () => {
          orchestrationView.cancelSaveTemplate();
        },
        submitSave: () => void orchestrationView.submitSaveTemplate(),
        openGoal: () => void orchestrationView.openTemplateGoal(),
        back: () => {
          orchestrationView.backToTemplates();
        },
        close: () => {
          orchestrationView.closeTemplates();
        },
      },
      triggers: {
        open: () => void orchestrationView.openTriggers(),
        select: (triggerId) => {
          orchestrationView.selectTrigger(triggerId);
        },
        create: () => {
          orchestrationView.newTrigger();
        },
        edit: () => {
          orchestrationView.editTrigger();
        },
        editField: (field, value, commit) => {
          orchestrationView.editTriggerField(field, value, commit);
        },
        save: () => void orchestrationView.saveTrigger(),
        cancel: () => {
          orchestrationView.cancelTriggerSetup();
        },
        turnOn: () => void orchestrationView.turnOnTrigger(),
        pause: () => void orchestrationView.pauseTrigger(),
        resume: () => void orchestrationView.resumeTrigger(),
        openGoal: () => void orchestrationView.openTriggerGoal(),
        back: () => {
          orchestrationView.backToTriggers();
        },
        close: () => {
          orchestrationView.closeTriggers();
        },
      },
    },
    runAutomaticTicketGroup: (keys) => {
      void automaticTicketGrouping.run(keys);
    },
    openProjectPicker,
    chooseLocalProject,
    chooseDesktopRemoteProject,
    beginDesktopRemotePair,
    chooseDesktopRemoteBundle,
    clearDesktopRemoteBundle,
    updateDesktopRemoteDraft,
    closeDesktopRemoteDialog,
    finishDesktopRemotePair,
    discoverDesktopRemoteServer,
    editDesktopRemoteServer,
    showDesktopRemoteForm,
    cancelDesktopRemoteForm,
    openDesktopRemoteCheckout,
    removeDesktopRemoteServer,
    projectSourceChoiceOpen,
    openRemoteProjectDialog,
    chooseAndOpenProject,
    unhealthyServerRecovery,
    projectDialogOpen,
    openRemoteCheckout,
    remoteProjectDialogOpen,
    importHs1Project,
    chooseHs1TicketStore,
    hs1MigrationProject,
    hs1MigrationBusy,
    hs1SourceIdentity,
    project,
    migrationJobDetails,
    migrationJobs,
    migrationConnectionErrors,
    migrationJobsByRoot,
    ticketSourceSetupProject,
    createdGitTicketStore,
    ticketSourceSetupNavigation,
    removeOldHs1Data,
    projects,
    projectRestoreFailures,
    providerSetupKind,
    providerEditingId,
    requestProjectSourceRemoval,
    refreshProviderAccounts,
    signOutProviderAccount,
    requestUnusedAccountSourceRemoval,
    cancelUnusedAccountSourceRemoval,
    removeUnusedAccountSource,
    useGithubAccount,
    providerAccountChoice,
    useProviderAccount,
    setProjectDefaultSource,
    setProjectSourceColor,
    relinkProjectGitSource,
    setProjectGitTicketPrefix,
    retryProviderOutbox,
    discardProviderOutbox,
    providerSettingsError,
    ticketSourceRemoteError,
    connectCreatedGitRemote,
    createProjectGitSource,
    chooseProjectPath,
    recoverUnhealthyProjectServer,
    previewRepositoryCompaction,
    setPhaseReportRange: (range: PhaseReportRange) => {
      const target = projects.peek().find((item) => item.id === statsProjectId.peek());
      if (target) void loadPhaseReport(target, range);
    },
    executeRepositoryCompaction,
    reloadForClientUpdate,
    repository,
    repositoryView,
    repositoryDetailActive: repositoryController.repositoryDetailActive,
    repositorySetupStep,
    repositorySetupError,
    repositoryFileMenu,
    repositorySelectedFiles,
    repositoryComparison,
    expandedCodeReviewCommits,
    loadRepositoryDetail,
    selectRepositoryMilestone,
    refreshRepositoryStatus,
    initializeRepository,
    connectRepositoryRemote,
    skipRepositoryRemote,
    repositoryDetail,
    showToast,
    error,
    refreshError,
    codeReview,
    changeEvidenceView,
    changeEvidenceReader,
    selectedTicket,
    codeReviewMessage,
    followUpLink: followUpLinkController,
    attachmentRepair,
    ticketStoreSyncReport,
    repairTicketStoreSync: ticketStoreSync.repair,
    ticketBlockers: ticketBlockersController,
    openProject,
    currentRememberedProjectRoots,
    currentProjectTabOrder,
    reorderProjectTabs,
    persistDrawerTabOrder,
    currentDrawerTabIds,
    focusDrawerTab,
    revealCorruptTicket,
    queueCorruptTicketRepair,
    repairCorruptAttachmentNames,
    corruptTickets,
    selectedCorruptKey,
    selectedTicketKeys,
    setInspectorVisible,
    statsProjectId,
    setShellMode,
    selectSystemsMachine: (machineId: string | undefined) => {
      batch(() => {
        if (machineId) {
          systems.select(machineId);
          // A phone machine row takes the selected machine from the sidebar into the Workbench stack.
          if (shellMode.peek() === 'systems' && viewportMobile.peek()) {
            setSidebarVisible(false);
            setInspectorVisible(true);
          }
        }
        setShellMode('systems');
      });
    },
    selectTerminalRailProject,
    toggleGridSidebarMinimizedProjects: () => {
      terminalOperationsSurface.toggleMinimizedProjects();
    },
    selectTicketView,
    terminalRailScreen,
    selectProjectTab,
    retryProjectRestore,
    retryRemoteProject: (projectId: string) => {
      void remoteReconnect.retryNow(projectId);
    },
    renewRemoteApproval: (scope: string) => {
      void approvalReminders.renew(scope).then((ok) => {
        if (!ok) showToast(approvalReminders.message.peek());
        else if (scope !== BROWSER_APPROVAL_SCOPE) remoteReconnect.renewalRequested(scope);
      });
    },
    dismissRemoteApprovalReminder: (scope: string) => {
      approvalReminders.dismiss(scope);
    },
    reviewRemoteServer: (bindingId: string) => {
      void reviewDesktopRemoteServer(bindingId);
    },
    onTabBarFit: projectTabFit.onFit,
    terminalDrawerBounds,
    terminalDashboardSize,
    terminalGridFullscreen,
    terminalDrawerFitHigh,
    terminalFitAcross,
    terminalFitHigh,
    terminalFitPhone,
    terminalSession,
    clearTerminalHalt,
    setFeedbackPrimary,
    magnifiedTerminalKey,
    openTerminalInProject,
    terminalContextMenu,
    terminalVisibilityScopeFor,
    terminalVisibility,
    persistTerminalVisibility,
    terminalVisibilityContextMenu,
    terminalVisibilityDialogScope,
    terminalVisibilityNamePrompt,
    terminalKeysForVisibilityDialog,
    terminalAvailableTypes,
    terminalVisibleTypes,
    openGridAIChat,
    setTerminalDrawerVisible,
    terminalDrawerVisible,
    toggleTerminalDrawerMaximized,
    selectDrawerItem,
    enterMobileTerminalFocus,
    exitMobileTerminalFocus,
    setMobileTerminalSearch,
    mobileTerminalFocus,
    cycleMobileTerminalColumns,
    terminalModifiers,
    terminalFunctionRow,
    terminalBulkInput,
    terminalCopy,
    terminalPaste,
    terminalEditMenu,
    createProjectTerminal,
    retryFailedDrawerTab: terminalDrawer.retryFailedDrawerTab,
    closeFailedDrawerTab: terminalDrawer.closeFailedDrawerTab,
    aiLaunchConfiguration,
    createDrawerAIChat,
    openSavedConversation,
    requestProjectClose,
    minimizeProjectTab,
    restoreMinimizedProject,
    minimizedProjectIds,
    projectCloseDialog,
    restoreBorrowedProjectCloseTerminal,
    cancelProjectClose,
    confirmProjectClose,
    closeAllProjectResources,
    closeTerminalIds,
    closeDrawerAIChat,
    takeOverHostedSession,
    handBackHostedSession,
    appTabContextMenu,
    terminalGroups,
    terminalRename,
    closeDrawerTabIds,
    terminalsLocked: (projectId: string) => remoteDrawerAccessNotice(projectId)?.detail,
    saveTerminalName,
    resetTerminalName,
    viewportMobile,
    sidebarCollapsed,
    inspectorCollapsed,
    revealInspectorOverlay,
    selectTickets,
    selectionOrder,
    rangeOrder,
    visibleTickets,
    selectedView,
    cancelTicketDrafts,
    openTicketReader,
    ticketContextMenu,
    selectedRows,
    executeBulkTicketAction,
    tickets,
    contextTicketRows: () => {
      const current = project();
      return current ? ticketActionContextRows(current.id) : [];
    },
    openNotWorking,
    openTicketClose,
    copySelection,
    pasteSelection,
    openBulkTicketDialog,
    openBulkMilestone,
    restoreTrashedTickets,
    bulkTicketDialog,
    openEmptyTrash,
    emptyTrash,
    setTicketCloseReason,
    searchTicketCloseTargets,
    ticketCloseDialog,
    submitTicketClose,
    closeTicketCloseDialog,
    openDuplicateTarget,
    openFollowUpComposer,
    notWorkingNote,
    scheduleProjectSessionPersistence,
    presentNotWorkingDialog,
    addNotWorkingFiles,
    draftScope,
    notWorkingTarget,
    notWorkingFiles,
    notWorkingUnrestoredFiles,
    submitNotWorking,
    closeNotWorking,
    notWorkingSubmitting,
    keyboardShortcutOverrides,
    appleShortcutPlatform,
    isEditableEvent,
    openSavedViewDialog,
    savedViewMenu,
    openSavedViewRename,
    openSavedViewDelete,
    savedViewName,
    savedViewError,
    focusSavedViewQuery,
    savedViewSearchModel,
    savedViewSearchTokenOffset,
    saveSavedView,
    closeSavedViewDialog,
    savedViewBusy,
    deleteSavedView,
    restoreTicketDraft,
    clearConflictRecoveryCopy,
    cancelConflictedFieldSave,
    resolveLinkedReaderConflict,
    savedViewHelpOpen,
    closeSavedViewDelete,
    savedViewDeleteBusy,
    commandGroupExpanded,
    persistWorkspacePreferences,
    commandGroupsCollapsed,
    guidanceOverview,
    guidanceLoading,
    guidanceOwnerFilter,
    guidanceTagFilter,
    guidanceRepository,
    guidanceSourceId,
    guidanceRef,
    guidanceBatchRows,
    invalidateGuidanceBatchReview,
    reviewGuidanceBatch,
    registerGuidanceBatch,
    guidanceOlderCommitDrafts,
    updateGuidance,
    previewGuidanceRule,
    checkGuidanceUpdates,
    guidanceUpdatesOpen,
    reviewGuidanceSource,
    refreshReviewedGuidance,
    refreshGuidanceRecommendations,
    guidanceRecommendationsOpen,
    decideGuidanceRecommendation,
    openGuidanceInterview,
    copyGuidanceInterviewPrompt,
    submitGuidanceInterview,
    guidanceInterviewAnswerDraft,
    toggleSidebarDrive,
    driveOptionsOpen,
    driveOptionsAnchor,
    aiTools,
    aiSettingsLoading,
    refreshAiConfiguration,
    driveOverridesByProject,
    normalizedAiSelection,
    selectDriveModel,
    openManualModel,
    effectiveDriveSelection,
    openSidebarConversation,
    closeSidebarConversation,
    openConversationExport,
    pickConversationMessage,
    contextMessageIds,
    copyConversationMessages,
    downloadConversationMessages,
    downloadConversationSelection,
    copyConversationSelection,
    clearConversationSelection,
    conversationExportDialog,
    finishConversationExport,
    updateConversationExportDraft,
    setConversationDraft,
    conversationDraftIsBlank,
    recallConversationHistory,
    sendConversationTurn,
    stopConversation,
    selectConversationProvider,
    continueConversation,
    selectConversationModel,
    selectConversationEffort,
    selectConversationPermissionMode,
    canAddNotes,
    feedbackResponseDrafts,
    canGiveFeedback: () => Boolean(noteCapabilities()?.ai_feedback),
    aiFeedbackDialog,
    confirmation,
    updateSelected,
    beginNoteRepair,
    continueNoteRepair,
    cancelNoteRepairProblem: () => {
      noteRepairProblem.value = undefined;
    },
    changeNoteRepairProblem: (field, value) => {
      const draft = noteRepairProblem.peek();
      if (draft) noteRepairProblem.value = { ...draft, [field]: value };
    },
    applyNoteRepair,
    dismissNoteRepair: closeNoteRepair,
    discussNoteRepair,
    beginNoteMetadataEdit,
    saveNoteMetadata,
    dismissNoteMetadata: () => {
      noteMetadataDialog.value = undefined;
    },
    chooseNoteResponseLink: (value: string) => {
      const state = noteMetadataDialog.peek();
      if (state?.mode === 'response') noteMetadataDialog.value = { ...state, responseChoice: value };
    },
    chooseNoteKind: (value: string) => {
      const state = noteMetadataDialog.peek(),
        kindChoice = (['regular', 'activity', 'status', 'feedback_needed'] as const).find((kind) => kind === value);
      if (state?.mode === 'kind' && kindChoice) noteMetadataDialog.value = { ...state, kindChoice };
    },
    changeNoteMetadataDraft: (mode, value) => {
      const state = noteMetadataDialog.peek();
      if (state?.mode === mode && state.textDraft !== value) {
        noteMetadataDialog.value = { ...state, textDraft: value };
      }
    },
    dismissFeedbackRequest,
    runCommand,
    commandDialogId,
    commandStopConfirmation,
    commandRuns,
    commandSettingsEditingId,
    commandSchedules,
    commandIconSearch,
    addCommandSetting,
    manualModelDialog,
    aiLaunchDialog,
    deleteCommandSetting,
    deleteCommandSettings,
    addCommandGroup,
    commandGroupDialog,
    deleteCommandGroup,
    retryCommandSettingsLoad: (projectId: string) => {
      retryCommandSettingsLoad(projectId);
      const current = project();
      if (current?.id === projectId) void refreshCommands(current);
    },
    commandSelection,
    commandSettingsDefinitions,
    selectCommandSetting,
    reorderCommandSettings,
    updateCommandSetting,
    updateCommandAiSelection,
    effectiveCommandAiSelection,
    showLoadingActivity,
    themePreference,
    saveTerminalHistory,
    trashSettingsFeedbackByProject,
    trashCleanupDaysByProject,
    trashRetentionDraftsByProject,
    resetProgressiveTicketRendering,
    viewMode,
    setSettingsCategory,
    updateDevelopmentStrategyField,
    saveDevelopmentStrategy,
    openDevelopmentCustom,
    cancelDevelopmentCustom,
    openIntegrationAllow,
    updateIntegrationAllowField,
    cancelIntegrationAllow,
    saveIntegrationAllow,
    makeIntegrationDefault,
    withdrawIntegration,
    refreshProviderConnections,
    refreshTerminalSettings,
    terminalLimitsSettings,
    notificationSettings,
    remoteDevices,
    deviceCertificate,
    orchestrationSettings: orchestrationSurface.settings,
    projectTimeZoneSettings,
    orchestrationTemplates: orchestrationSurface.templates,
    orchestrationTemplateFirstProject: (projectId: string) =>
      orchestrationSurface.declaredProjects(projectId)[0]?.target_id,
    registeredProjects,
    refreshTrashSettings,
    refreshTicketCreationSettings,
    refreshTicketGroupSettings: (current?: Project) => ticketGroupSettings.refresh(current),
    refreshAutomationRules: (current?: Project) =>
      Promise.all([automationRules.refresh(current), automationBuiltIns.refresh(current)]).then(() => undefined),
    refreshTicketGuidance: (projectId: string) => ticketGuidance.refresh(projectId),
    refreshClaimBackends: (current?: Project) => claimBackends.refresh(current),
    refreshRemoteChange: (current?: Project) => remoteChange.refresh(current),
    capturingShortcutId,
    saveAiDefaults,
    selectDefaultModel,
    selectDefaultEffort,
    selectDefaultPermissionMode,
    selectDefaultProvider,
    removeBackupProvider,
    removeBackupProviders,
    placeBackupProvider,
    openAddBackupDialog,
    chooseAddBackup,
    closeAddBackupDialog,
    confirmAddBackup,
    restoreCommandEditorAfterManualModel,
    aiDefaults,
    providerConnections,
    githubAuth,
    cancelGitHubSignIn,
    startGitHubSignIn,
    saveExternalProvider,
    providerRemovingId,
    requestProviderRemoval,
    cancelProviderRemoval,
    removeExternalProvider,
    toggleProviderDisabled,
    refreshGitHubRepositories,
    loadEditingGitHubRepositories,
    chooseGitHubEnterprise,
    copyGitHubCode,
    reopenGitHubSignIn,
    notificationView,
    clientNotifications,
    permissionTimer,
    permissionAutomationByProject,
    updatePermissionTimer,
    permissionRevision,
    permissionInbox,
    pendingPermissions,
    setNotificationsPaused,
    resolvePermission,
    reviewAfterAuto,
    rememberPermissionAfterAuto,
    dismissReviewAfterAuto,
    revokePermissionRule,
    changePermissionRuleDecision,
    changePermissionRuleScope,
    changePermissionRulePattern,
    openPermissionRuleEditor,
    closePermissionRuleEditor,
    changePermissionRuleEditorKind,
    changePermissionRuleEditorExpression,
    savePermissionRuleEditor,
    openPermissionRules,
    retryPermissionRules,
    openLegacyPermissionDiscard,
    closeLegacyPermissionDiscard,
    applyLegacyPermissionDiscard,
    closePermissionRules,
    searchPermissionRules,
    filterPermissionRules,
    loadMorePermissionRules,
    togglePermissionRuleAction,
    selectVisiblePermissionRules,
    permissionRuleActionsToCopy,
    clearPermissionRuleSelection,
    requestDeleteSelectedPermissionRules,
    applySelectedPermissionRules,
    selectedProjectId,
    hideVerifiedByProject,
    saveAutoGroupNewTickets,
    selectLinkedTicket,
    ticketLinkChoice,
    openTicketLinkMatch,
    cancelTicketLinkChoice,
    handleAdvisoryAction,
    chooseFeedbackSession,
    dismissFeedbackDelivery,
    startFeedbackSession,
    searchOpen,
    guidanceSearchOpen,
    terminalSearchOpen,
    terminalSearchModel,
    terminalSearchResults,
    workspaceSearchModel,
    guidanceSearchModel,
    guidanceSearchActive: () => viewMode.value === 'settings' && settingsCategory() === 'guidance',
    workspaceSearchTokenOffset,
    searchHelpOpen,
    focusWorkspaceSearch,
    flushWorkspaceSearch,
    openWorkspaceSearchShortcut,
    searchQuery,
    searchTokens,
    scheduleTicketSearch,
    setAllTicketsSearch,
    sort,
    sortDirection,
    openTicketComposer,
    composerSubmitting,
    composerExpanded,
    composerClosing,
    resetTicketComposer,
    minimizeTicketComposer: () => {
      void minimizedComposerControls.minimize();
    },
    composerTitle,
    composerDetails,
    composerCategory,
    composerUpNext,
    composerPriority,
    composerMilestone,
    composerBacklog,
    composerLastDestination,
    composerDestinationOptionsOpen,
    composerSource,
    addNewTicketFiles,
    composerAttachments,
    composerUnrestoredAttachments,
    composerAttachmentMessage,
    composerAttachmentError,
    submitNewTicket,
    history,
    addAttachments,
    api,
    attachmentMessage,
    attachmentLabelEditing,
    attachmentLabelConflict,
    attachmentFilenameEditing,
    refreshProject,
    galleryImages,
    resetAttachmentGallery,
    gallerySourceFor,
    activeGallerySource,
    shiftGallery,
    attachmentGalleryGeometry,
    attachmentGalleryScale,
    attachmentGalleryUrl,
    attachmentMenu,
    syncAttachmentGalleryMeasurement,
    activeAttachmentGalleryVideo,
    attachmentGalleryDuration,
    attachmentGalleryMarkup,
    attachmentGallerySaveState,
    finishGalleryAnnotationSession,
    discardGalleryAnnotationSession,
    beginGalleryAnnotationSession,
    attachmentGalleryDrawMode,
    attachmentGalleryTool,
    attachmentGallerySelectedAnnotation,
    attachmentGalleryAnnotations,
    attachmentGalleryCropMode,
    attachmentGalleryCrop,
    attachmentGalleryOriginalSize,
    beginGalleryCrop,
    restoreGalleryCrop,
    finishGalleryCrop,
    updateGalleryPlaybackPresentation,
    attachmentGalleryPlayhead,
    attachmentGalleryPlaying,
    gallerySvgClock,
    stopGallerySvgClock,
    attachmentGalleryVolumeOpen,
    attachmentGalleryMuted,
    attachmentGalleryVolume,
    canUseAttachments,
    canEditAttachments,
    canRemoveAttachments,
    updateSelectedTracked,
    readerOpen,
    readerDetailsDraft,
    detailsDraft,
    titleDraft,
    readerBlockedReasonDraft,
    blockedReasonDraft,
    readerNoteDraft,
    noteDraft,
    noteWindows,
    fieldConflictResolution,
    fieldConflict,
    canUpdateSelected,
    canEditStartedPhaseSelected,
    canEditStartedPhaseFor,
    titleEditingSurface,
    activeTicketSurface,
    titleAutosave,
    beginDetailsEdit,
    linkedReaderFrame,
    refreshLinkedCodeReview,
    replaceLinkedReaderFrame,
    linkedReaderSaves,
    readerDetailsAutosave,
    detailsAutosave,
    beginDetailsFinish,
    finishDetailsEdit,
    readerEditingNoteId,
    editingNoteId,
    composingNote,
    newNoteDraft,
    readerNoteAutosave,
    noteAutosave,
    readerInlineFeedbackReplies,
    readerFeedbackChoiceSelections,
    readerFeedbackChoiceAnchors,
    canDeleteNotes,
    workspaceSearchActive,
    loadBoardColumnMore,
    loadNextTicketPage,
    readerBlockedReasonEditing,
    blockedReasonEditing,
    readerBlockedReasonAutosave,
    blockedReasonAutosave,
    presentTicketReaderDialog,
    readerTab,
    codeReviewLoading,
    refreshCodeReview,
    refreshTicketUsage,
    readerDialog,
    approveTicketReaderClose,
    cancelPendingTicketReader: () => {
      pendingTicketReaderControl.cancel();
    },
    finishTicketReaderClose,
    readerLargeText,
    minimizedReaderControls: minimizedControls,
    linkedReaderStack,
    inspectorTab,
    setSidebarVisible,
    sidebarVisible,
    appRegionSize,
    setAppRegionSize,
    terminalDrawerMax,
    terminalDrawerMin,
    syncTerminalDrawerMaximum,
    updateTerminalDrawerBounds,
    copyDraggedTickets,
    inspectorVisible,
    switchWorkspaceView,
    shellMode,
    terminalDrawerSelected,
    ticketWorkAreaFocused,
    ordinaryTextSelected,
    openCommandHistory,
    completePointerDetailsFinish,
    schedulePointerDetailsFinish,
    features: {
      setFeature: (id, on, restore) => {
        void featureAreas.setFeature(id, on, restore);
      },
      restoreDefaults: () => {
        void featureAreas.restoreDefaults();
      },
    },
    standby: {
      enter: standby.enter,
      exit: standby.exit,
      saveSettings: (form) => {
        void standby.saveSettings(form);
      },
      dismissAwayDigest: standby.dismissAwayDigest,
      showWhatNeedsMe: () => {
        standby.dismissAwayDigest();
        statsProjectId.value = undefined;
        setShellMode('stats');
      },
      setOvernightWindow: (window) => {
        statsGlance.setOvernightWindow(window);
      },
      chooseHostDisk: (id, monitor, restore) => {
        void hostDisks.choose(id, monitor, restore);
      },
      forgetHostDisk: (id) => {
        void hostDisks.forget(id);
      },
      addHostDisk: {
        open: () => {
          hostDisks.add.open();
        },
        input: (value) => {
          hostDisks.add.input(value);
        },
        submit: () => {
          void hostDisks.add.submit();
        },
        cancel: () => {
          hostDisks.add.cancel();
        },
      },
      openAwayEvent: (projectId, slug) => {
        standby.dismissAwayDigest();
        void selectLinkedTicket(slug, projectId);
      },
    },
    get repositoryFileSelectionAnchor() {
      return repositoryController.repositoryFileSelectionAnchor;
    },
    set repositoryFileSelectionAnchor(value) {
      repositoryController.repositoryFileSelectionAnchor = value;
    },
    get ticketSelectionAnchor() {
      return ticketSelectionAnchor;
    },
    set ticketSelectionAnchor(value) {
      ticketSelectionAnchor = value;
    },
    get terminalPreviewClickTimer() {
      return terminalPreviewClickTimer;
    },
    set terminalPreviewClickTimer(value) {
      terminalPreviewClickTimer = value;
    },
    get pendingTerminalFocus() {
      return terminalDrawer.pendingTerminalFocus;
    },
    set pendingTerminalFocus(value) {
      terminalDrawer.pendingTerminalFocus = value;
    },
    get bulkTicketKeys() {
      return bulkTicketKeys;
    },
    set bulkTicketKeys(value) {
      bulkTicketKeys = value;
    },
    get ticketLinkReturnFocus() {
      return ticketLinkReturnFocus;
    },
    set ticketLinkReturnFocus(value) {
      ticketLinkReturnFocus = value;
    },
    get permissionCountdown() {
      return permissionsController.permissionCountdown;
    },
    set permissionCountdown(value) {
      permissionsController.permissionCountdown = value;
    },
    get attachmentRangeGesture() {
      return galleryController.attachmentRangeGesture;
    },
    set attachmentRangeGesture(value) {
      galleryController.attachmentRangeGesture = value;
    },
    get attachmentAnnotationGesture() {
      return galleryController.attachmentAnnotationGesture;
    },
    set attachmentAnnotationGesture(value) {
      galleryController.attachmentAnnotationGesture = value;
    },
    get attachmentGalleryLivePlayhead() {
      return galleryController.attachmentGalleryLivePlayhead;
    },
    set attachmentGalleryLivePlayhead(value) {
      galleryController.attachmentGalleryLivePlayhead = value;
    },
    get attachmentGallerySvgPreviousFrame() {
      return galleryController.attachmentGallerySvgPreviousFrame;
    },
    set attachmentGallerySvgPreviousFrame(value) {
      galleryController.attachmentGallerySvgPreviousFrame = value;
    },
    get attachmentGallerySvgFrame() {
      return galleryController.attachmentGallerySvgFrame;
    },
    set attachmentGallerySvgFrame(value) {
      galleryController.attachmentGallerySvgFrame = value;
    },
    get attachmentGalleryLiveVolume() {
      return galleryController.attachmentGalleryLiveVolume;
    },
    set attachmentGalleryLiveVolume(value) {
      galleryController.attachmentGalleryLiveVolume = value;
    },
    get attachmentSwipeGesture() {
      return galleryController.attachmentSwipeGesture;
    },
    set attachmentSwipeGesture(value) {
      galleryController.attachmentSwipeGesture = value;
    },
    get readerDetailsDraftBase() {
      return readerDetailsDraftBase;
    },
    set readerDetailsDraftBase(value) {
      readerDetailsDraftBase = value;
    },
    get detailsDraftBase() {
      return detailsDraftBase;
    },
    set detailsDraftBase(value) {
      detailsDraftBase = value;
    },
    get titleDraftBase() {
      return titleDraftBase;
    },
    set titleDraftBase(value) {
      titleDraftBase = value;
    },
    get readerBlockedReasonDraftBase() {
      return readerBlockedReasonDraftBase;
    },
    set readerBlockedReasonDraftBase(value) {
      readerBlockedReasonDraftBase = value;
    },
    get blockedReasonDraftBase() {
      return blockedReasonDraftBase;
    },
    set blockedReasonDraftBase(value) {
      blockedReasonDraftBase = value;
    },
    get readerNoteDraftBase() {
      return readerNoteDraftBase;
    },
    set readerNoteDraftBase(value) {
      readerNoteDraftBase = value;
    },
    get noteDraftBase() {
      return noteDraftBase;
    },
    set noteDraftBase(value) {
      noteDraftBase = value;
    },
    get pointerDetailsReader() {
      return pointerDetailsReader;
    },
    set pointerDetailsReader(value) {
      pointerDetailsReader = value;
    },
    get pointerDetailsFinish() {
      return pointerDetailsFinish;
    },
    set pointerDetailsFinish(value) {
      pointerDetailsFinish = value;
    },
    get appRegionResizeDrag() {
      return appRegionResizeDrag;
    },
    set appRegionResizeDrag(value) {
      appRegionResizeDrag = value;
    },
    get clipboard() {
      return clipboard;
    },
    set clipboard(value) {
      clipboard = value;
    },
  };
  // One page-lifetime teardown for every delegated and native interaction listener (HS2-NZT3MT).
  const disposeInteractions = wireHotSheetInteractions(createHotSheetInteractionBindings(interactionBindingsPort));
  // Flush the debounced session (including the in-progress new-ticket composer draft) before the page
  // is hidden, reloaded, or restarted, so a background refresh/restart never loses typed text (HS2-D4PB9Y).
  const flushProjectSessionPersistence = () => {
    if (projectSessionTimer !== undefined) {
      window.clearTimeout(projectSessionTimer);
      projectSessionTimer = undefined;
    }
    persistProjectSessionNow();
  };
  const flushConversationRecovery = () => {
    flushDraftInputs();
    return conversationPersistence.flush();
  };
  // Unsaved text edits reach the server when the page hides; their local copies survive either way.
  const flushOnHide = () => {
    flushProjectSessionPersistence();
    void flushConversationRecovery();
    void flushTicketDrafts();
    flushCommandAutosaves();
  };
  window.addEventListener('pagehide', flushOnHide);
  // A page restored from the back/forward cache owns its staged draft files again (HS2-9J99CX).
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) void renewBrowserDraftOwner().catch(() => undefined);
  });
  // The newer-client notice's Reload (HS2-KPJWBK): capture every local recovery copy, send unsaved text
  // edits as page hide does, then reload. A failed save (a restarted host has no project session)
  // still reloads, because the recovery copies restore the drafts when their editors reopen.
  async function reloadForClientUpdate() {
    flushProjectSessionPersistence();
    const savingConversations = flushConversationRecovery();
    flushCommandAutosaves();
    captureTicketDraftRecovery();
    await Promise.all([savingConversations, flushTicketDrafts().catch(() => false)]);
    window.location.reload();
  }
  // HS2-E0H7S0: native shutdown captures recovery before awaiting durable bridge writes.
  listenForDesktopRecovery(window, () => {
    flushProjectSessionPersistence();
    const savingConversations = flushConversationRecovery();
    captureTicketDraftRecovery();
    flushCommandAutosaves();
    return savingConversations;
  });
  document.addEventListener('visibilitychange', () => {
    pageVisible.value = document.visibilityState !== 'hidden';
    if (document.visibilityState === 'hidden') flushOnHide();
  });
  async function openStartupTicketDeepLink(link: TicketDeepLink) {
    try {
      let target = projects.value.find((item) => item.id === link.project || item.root === link.project);
      if (!target) {
        const root = ticketDeepLinkRoot(link.project, await localBridge.checkouts());
        if (!root) throw new Error(`No registered project matches ${link.project}.`);
        target = projects.value.find((item) => item.root === root);
        if (!target) {
          const opened = await openProject(root, undefined, true, false);
          if (!opened) throw new Error(`Could not open project ${root}.`);
          target = projects.value.find((item) => item.id === opened.id);
        }
      }
      if (!target) throw new Error(`Could not open project ${link.project}.`);
      if (selectedProjectId.value !== target.id) await activateOpenedProject(target);
      setShellMode('project');
      scheduleProjectSessionPersistence();
      if (link.ticket) {
        const ticket = (await new Api(target.apiPath).checkoutTicket(target.id, link.ticket)).ticket;
        selectedTicketKeys.value = [ticket.qualified_id];
        presentTicket(ticket);
        presentTicketReaderDialog('workspace-reader', undefined, () => {
          readerOpen.value = true;
        });
      }
    } catch (reason) {
      showToast(`Could not open project link: ${errorText(reason)}`);
    }
  }
  const startupTicketDeepLink = parseTicketDeepLink(window.location.search);
  const rememberedActiveRoot = activeProjectRoot(localStorage);
  // The reviewed bindings and selected checkouts live in this machine's registry, not browser storage.
  // Their tabs appear before any remote open and alongside the local restore; each host opens on its
  // own, so a slow or unreachable host never holds back another tab (HS2-EJ5K09, HS2-WNK73S).
  void restoreRemoteProjectTabs().catch(() => undefined);
  const disposeRemoteReconnectWakeups = wireRemoteReconnectWakeups(remoteReconnect);
  void (async () => {
    // Remembered roots that opened a relocated checkout at its new root (HS2-86ES0B).
    const followedRelocations = new Set<string>();
    try {
      await restoreRememberedProjects({
        roots: rememberedRoots,
        activeRoot: rememberedActiveRoot,
        fetch: (root) => openProjectFetch(root),
        wire: (root, opened, index) => {
          if (opened.project.root !== root) followedRelocations.add(root);
          return wireOpenedProject(root, opened, projectTabRank(root, index));
        },
        retainFailure: (root, failure) => {
          retainProjectRestoreFailure(root, failure.error, failure.recovery?.expected.pid);
        },
        activate: activateOpenedProject,
        selectFailure: (root) => {
          selectedProjectRestoreRoot.value = root;
        },
        // Show the active project as soon as it is ready; the others keep restoring behind it
        // (HS2-X74D4B). Both reconciles are idempotent and run again once every project is registered.
        settled: (root, ready) => {
          projectRestorePendingRoots.value = projectRestorePendingRoots.value.filter((item) => item !== root);
          // The user selected this tab while it was opening: reveal the project now that it is ready (HS2-XGSSK1).
          // A failed restore keeps the selection, so its retained failure panel shows instead.
          if (selectedProjectRestoreRoot.value === root && ready) selectProjectTab(ready.id);
        },
        activeReady: () => {
          initialProjectRestorePending.value = false;
          startPermissionUpdates();
          syncProjectChangeStreams();
        },
      });
      localProjectRestoreSettled = true;
      // Remember the current root, so the next start opens it directly (HS2-86ES0B).
      if (followedRelocations.size > 0)
        localStorage.setItem(REMEMBERED_OPEN_PROJECTS_KEY, JSON.stringify(currentRememberedProjectRoots()));
      revealRemoteTabWhenIdle();
      if (startupTicketDeepLink) await openStartupTicketDeepLink(startupTicketDeepLink);
      startPermissionUpdates();
      syncProjectChangeStreams();
    } finally {
      initialProjectRestoreComplete = true;
      initialProjectRestorePending.value = false;
      projectRestorePendingRoots.value = [];
    }
    // Once per page load, after this tab restored and owned its drafts: collect origin draft
    // records no session or open tab references (HS2-9J99CX). Any doubt keeps every record.
    void collectDraftFiles().catch(() => undefined);
  })();
  // A desktop preference save that fails after mount is shown, not only logged (HS2-2J1VE6).
  options.desktopStorage?.reportFailuresTo(showToast);
  return {
    appRoot,
    disposeInteractions: () => {
      disposeRemoteReconnectWakeups();
      disposeCredentialWatch();
      stopCredentialWatch();
      remoteReconnect.dispose();
      approvalReminders.dispose();
      for (const timer of remoteStreamDownTimers.values()) window.clearTimeout(timer);
      remoteStreamDownTimers.clear();
      disposeToolbarVisibility();
      disposeTicketGroupSettings();
      disposeSettingsSelection();
      disposeAutomationSettings();
      automationRules.reset();
      automationBuiltIns.reset();
      disposeClaimBackendSettings();
      claimBackends.reset();
      disposeRemoteChangeSettings();
      disposeRemoteChangeFollow();
      remoteChangeFollow?.stop();
      remoteChange.reset();
      disposeTicketGuidanceSettings();
      ticketGuidance.clear();
      disposeMilestones();
      disposeMilestoneSettings();
      disposeMilestoneFocus();
      disposeMilestoneFocusPins();
      disposeMilestoneFocusRegistry();
      disposeMilestoneMemberRows();
      disposeTicketSchedule();
      disposeMilestoneSurface();
      noteWindows.reset();
      disposeProjectTabFitReset();
      disposeTerminalSearchCountFit();
      disposeRailToolbarVisibility();
      terminalHistorySetting.reset();
      autoGroupSetting.reset();
      toastPresentation.dispose();
      toastLifetime.dispose();
      toastClearance.stop();
      disposeInteractions();
      disposeAttachmentRepair();
      attachmentRepair.reset();
      haltedSessionsController.dispose();
      permissionsController.dispose();
      disposeClaimClock();
      workerStreamStop?.();
      workerDetailRefresh?.dispose();
      orchestrationView.dispose();
      orchestrationTargetLines.dispose();
      window.removeEventListener('online', wakeChangeStreamsOnline);
      disposeRemoteHostNames();
      wakeChangeStreamRef.current = undefined;
      projectSessionRecovery.dispose();
      remoteHostHealth.reset();
      disposeProjectChangeStreams();
      providerQueue.select();
      statsGlance.dispose();
      disposeSidebarCpu();
      sidebarCpu.dispose();
      sidebarHardware.dispose();
      systems.dispose();
      realtimeChannels.closeAll();
      hostHealth.dispose();
      providerUsage.dispose();
      disposeJobsInteractions();
      disposeJobTicketExclusion();
      disposeDriveContextRetain();
      driveContext.dispose();
      disposeLaunchAvailabilityRetain();
      launchAvailability.dispose();
      disposeJobsClock();
      jobsClockTimer.stop();
      jobs.dispose();
      remoteProviderUsage.reset();
      disposeSidebarPages();
      terminalOperationsSurface.dispose();
      liveStates.reset();
      remoteLiveStates.reset();
      liveClockTimer.stop();
      ciChipClockTimer.stop();
      disposeStandby();
      disposeTicketScrollClamps();
      ticketScrollClamps.forget();
      announcerController.dispose();
      terminalDashboardController.dispose();
    },
  };
}
