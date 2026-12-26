import type { NavStackView } from '@kerfjs/ui/nav-stack';
import type { SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { type ReadonlySignal, type Signal, signal } from 'kerfjs';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import {
  type Capabilities,
  type CheckoutTicketCounts,
  type CorruptTicket,
  type CustomView,
  type FullTicket,
  type RepositorySizeReport,
  type TicketRow as WireTicketRow,
  type TicketStoreSyncReport,
} from '../api';
import { type AppRegionId } from '../app-region-resize';
import type { RailMotion } from '../breakpoint-rail-motion';
import { showsClientUpdateNotice } from '../client-update-notice';
import { AppEmptyState } from '../components/app-empty-state';
import { AppMessageState } from '../components/app-message-state';
import { type AppShellMobileView, type AppShellProps } from '../components/app-shell';
import { ClientUpdateNoticeBanner } from '../components/client-update-notice-banner';
import { CodexHooksNoticeBanner } from '../components/codex-hooks-notice-banner';
import { CodexInstructionBudgetBanner } from '../components/codex-instruction-budget-banner';
import { CompatibilityBannerSurface } from '../components/compatibility-banner-surface';
import type { CorruptTicketRecoveryState } from '../components/corrupt-ticket-row';
import { corruptTicketKey } from '../components/corrupt-ticket-row';
import type { GlobalWorkspaceSurfaceProps } from '../components/global-workspace-surface';
import { GlobalWorkspaceSurface } from '../components/global-workspace-surface';
import { GroupRegistrySyncBanner } from '../components/group-registry-sync-banner';
import { Hs1CleanupBanner } from '../components/hs1-cleanup-banner';
import { Hs1JobBanner } from '../components/hs1-job-banner';
import { Hs1JobDetailsDialog } from '../components/hs1-job-details-dialog';
import { Hs1MigrationBanner } from '../components/hs1-migration-banner';
import { Hs1RegistrationRepairBanner } from '../components/hs1-registration-repair-banner';
import { MainShell } from '../components/main-shell';
import { McpLaunchNoticeBanner } from '../components/mcp-launch-notice-banner';
import {
  type MinimizedTicketGroup,
  MinimizedTicketsControl,
  type MinimizedTicketSummary,
} from '../components/minimized-tickets-control';
import { type NotificationView, notificationViewTitle } from '../components/notification-navigation';
import { NotificationsPausedBanner } from '../components/notifications-paused-banner';
import { ProjectOpeningState } from '../components/project-opening-state';
import type { ProjectRestoreFailure } from '../components/project-restore-error';
import { ProjectRestoreError, projectRestoreTabId } from '../components/project-restore-error';
import { ProjectRestoreState } from '../components/project-restore-state';
import { ProjectSetupWarningBanner } from '../components/project-setup-warning-banner';
import type { ProjectStripMode } from '../components/project-strip-actions';
import { type ProjectTabProps } from '../components/project-tab';
import { ProjectTerminalDrawerSurface } from '../components/project-terminal-drawer-surface';
import { RemoteApprovalReminderBanner } from '../components/remote-approval-reminder-banner';
import { RemoteProjectPlaceholder } from '../components/remote-project-placeholder';
import { RemoteReconnectingBanner } from '../components/remote-reconnecting-banner';
import { RepositorySizeBanner } from '../components/repository-size-banner';
import { SearchScopeToolbar } from '../components/search-scope-toolbar';
import { ServerBuildNoticeBanner } from '../components/server-build-notice-banner';
import { type SettingsCategory, settingsCategoryTitle } from '../components/settings-navigation';
import { isNavigationPanel, type RailPanelParts, type SidebarPanelParts } from '../components/sidebar-panel';
import { SourceStaleNoticeBanner } from '../components/source-stale-notice-banner';
import { systemsInspectorPanel } from '../components/systems-inspector';
import { systemsSidebarPanel } from '../components/systems-sidebar';
import { type TerminalDashboardGroup } from '../components/terminal-dashboard';
import { TerminalDashboardControls } from '../components/terminal-dashboard-controls';
import type { TerminalDrawerProps } from '../components/terminal-drawer';
import { TicketGroupOperationBanner } from '../components/ticket-group-operation-banner';
import type { TicketInspectorProps } from '../components/ticket-inspector';
import {
  corruptInspectorPanel,
  inspectorPanel,
  inspectorPlaceholderPanel,
  inspectorSkeletonPanel,
  notificationInspectorSurfacePanel,
} from '../components/ticket-inspector-surface';
import { panelNavigationView } from '../components/ticket-reader-view';
import { TicketStoreSyncBanner } from '../components/ticket-store-sync-banner';
import type { TicketViewActionSpec } from '../components/ticket-view-action';
import { UnavailableTerminalDrawer } from '../components/unavailable-terminal-drawer';
import type {
  SidebarSurfaceProps,
  TerminalOperationsSurfaceProps,
  TerminalRailSurfaceProps,
  WorkspaceSurfaceProps,
} from '../components/workspace-composition-surfaces';
import {
  sidebarSurfacePanel,
  statsInspectorPanel,
  statsSidebarPanel,
  terminalOperationsSurfacePanel,
  terminalRailSurfacePanel,
  unavailableInspectorPanel,
  unavailableSidebarPanel,
  WorkspaceSurface,
} from '../components/workspace-composition-surfaces';
import {
  TicketViewAction,
  WorkspaceControls,
  WorkspaceIdentity,
  type WorkspaceSort,
  type WorkspaceSortDirection,
  workspaceUpNextState,
  type WorkspaceViewMode,
} from '../components/workspace-header';
import { featureOn } from '../feature-areas';
import { projectAttentionLabel } from '../halted-sessions';
import { type Project } from '../interactions/types';
import { visibleMcpLaunchNotices } from '../mcp-launch-notices';
import type { MigrationJob } from '../migration-progress';
import { migrationPercent, migrationPhaseLabel } from '../migration-progress';
import type { MobileTerminalFocusState } from '../mobile-terminal-focus';
import { mobileViewChoices } from '../mobile-view-choices';
import type { PermissionItem } from '../permission-notifications';
import { PHONE_WORKSPACE_READER, phoneNavigationBackLabel, type PhoneNavigationEntry } from '../phone-navigation';
import type { WorkersLive } from '../project-live-summary';
import { minimizedProjectDescription } from '../project-minimization';
import { projectTabDropKind } from '../project-tab-file-drop';
import { PENDING_PROJECT_TAB_PREFIX } from '../project-tab-order';
import { unavailableProjectKind, unavailableProjectShell } from '../project-unavailable-shell';
import type { DesktopRemoteServer } from '../remote-projects/client';
import { parseRemoteProjectId } from '../remote-projects/identity';
import { remotePlaceholderTabId, type RemoteTabPlaceholder } from '../remote-projects/reconnect';
import { type OwnedSettingsSelection, settingsPageSelection } from '../settings-selection-state';
import { showsStaleSourceNotice } from '../source-stale-notice';
import { interleaveByRank } from '../tab-order';
import type { TerminalVisibilityState } from '../terminal-visibility';
import { activeTerminalVisibilityGroup, TERMINAL_DASHBOARD_VISIBILITY_SCOPE } from '../terminal-visibility';
import { canBulkUpdate, ticketUpNextDisabledReason } from '../ticket-bulk-operations';
import { projectGroupRegistrySync, ticketGroupOperation } from '../ticket-group-state';
import {
  ALL_TICKETS_SCOPE,
  canCreateTicketInView,
  customTicketViewId,
  type TicketScope,
  type TicketView,
} from '../ticket-views';
import { trackReactiveRead } from '../track-reactive-read';
import { hs1CleanupPromptDismissed } from '../workspace-session';
import type { AnnouncerPlacements } from './announcer-controller';
import { attachmentRepairAvailable } from './attachment-repair';
import type { ApprovalReminder } from './remote-approval-reminders';
import type { SystemsController } from './systems';

/** The views whose toolbar search filters tickets: List, Columns, and Workers (HS2-N7T4HV). */
const attentionProps = (attentionLabel: string | undefined) =>
  attentionLabel ? { attention: true, attentionLabel } : {};
const ticketSearchView = (mode: WorkspaceViewMode) => mode === 'list' || mode === 'board' || mode === 'workers';

/** Live application bindings createHotSheetShell reads (HS2-K0VC2C). */
export interface HotSheetShellDependencies {
  announcerTrigger: () => SafeHtml;
  /** The open announcer's placements (HS2-BS0XFK). */
  announcerPanel: () => AnnouncerPlacements | undefined;
  appRegionSize: (id: AppRegionId) => number;
  capabilitiesFor: (connectionId: string) => Capabilities | undefined;
  /** A connection's ticket source display name, for the Up Next disabled reason (HS2-Y32T8A). */
  sourceNameFor?: (connectionId: string) => string | undefined;
  conversationOpen: Signal<boolean>;
  corruptRecovery: Signal<Record<string, CorruptTicketRecoveryState>>;
  corruptTickets: Signal<CorruptTicket[]>;
  customViewsFor: (projectId?: string) => CustomView[];
  globalWorkspaceSurfaceProps: () => GlobalWorkspaceSurfaceProps;
  haltedSessionsController: { popup: () => SafeHtml | undefined; waiting: () => number; dispose: () => void };
  /** A saved note waiting on Choose/Start an AI Session, shown at app level (HS2-6RXBS9). */
  noteDeliveryPopup: () => SafeHtml | undefined;
  hs1MigrationProject: Signal<Project | undefined>;
  hs1SourceIdentity: (value: Project) => string;
  initialProjectRestorePending: Signal<boolean>;
  inspectorCollapsed: Signal<boolean>;
  inspectorSize: Signal<number>;
  magnifiedTerminalKey: Signal<string | undefined>;
  migrationConnectionErrors: Signal<Record<string, string>>;
  migrationJobDetails: Signal<Record<string, boolean>>;
  migrationJobsByRoot: Signal<Partial<Record<string, MigrationJob>>>;
  mobileTerminalFocus: Signal<MobileTerminalFocusState>;
  notificationsPaused: Signal<boolean>;
  notificationView: Signal<NotificationView>;
  partialSourcesByProject: Signal<Record<string, boolean>>;
  pendingPermissions: () => PermissionItem[];
  pendingRestoreEntries: <T>(item: (root: string) => T) => { rank: number; item: T }[];
  permissionCount: (projectId?: string) => number;
  /** HS2-VA5MGY: a project tab's bell count; machine-scope permission requests badge no tab. */
  projectTabNotificationCount?: (projectId: string) => number;
  /** Pairing requests waiting for this host's approval, counted on the Settings choice (HS2-BZHMEV). */
  pairingRequestCount?: () => number;
  /** Live AI workers for the Workers view choice's name and title (HS2-6B9S7P). */
  workersLive?: (projectId: string) => WorkersLive | undefined;
  /** HS2-J89JC7: the Orchestration view's tab, page header and inspector for the current project. */
  orchestration?: {
    available: (projectId: string) => boolean;
    pageHeader: () => SafeHtml | undefined;
    inspector: () => SidebarPanelParts;
  };
  permissionPopupSurface: (layer?: 'flow' | 'top' | 'docked') => SafeHtml | undefined;
  /** Settings → Permissions lays the pending popup out in its own flow, so the shell does not float it (HS2-84XE8Q). */
  permissionPopupInSettings?: () => boolean;
  project: () => Project | undefined;
  projectRestoreFailures: Signal<ProjectRestoreFailure[]>;
  projectRestoreRank: (id: string) => number | undefined;
  projects: Signal<Project[]>;
  minimizedProjectIds: Signal<string[]>;
  desktopRemoteServers: Signal<DesktopRemoteServer[]>;
  /** Remembered remote tabs that are not open yet: loading or reconnecting (HS2-EJ5K09, HS2-WNK73S). */
  remotePlaceholders?: Signal<readonly RemoteTabPlaceholder[]>;
  /** The remote approval reminder for the current workspace, if one is due (HS2-4B0KSD). */
  remoteApprovalReminder?: (projectId: string | undefined) => ApprovalReminder | undefined;
  /** This browser's own mTLS certificate banner, when it needs attention (HS2-9RNVS5). */
  deviceCertificateBanner?: () => SafeHtml | undefined;
  /** Open remote projects whose server stopped answering (HS2-WNK73S). */
  remoteStreamsDown?: Signal<ReadonlySet<string>>;
  incompatibleServerName?: (project: Project) => string | undefined;
  projectTabClaimClock: Signal<number>;
  projectTerminalDrawerProps: () => TerminalDrawerProps | undefined;
  projectTicketCounts: (projectId: string) => CheckoutTicketCounts;
  /** The project's last repository size report, when one has loaded (HS2-P1GYWH). */
  repositorySizeReport: (projectId: string) => RepositorySizeReport | undefined;
  /** The project's last ticket-store sync health report, when one has loaded (HS2-ADHFKZ). */
  ticketStoreSyncReport: (projectId: string) => TicketStoreSyncReport | undefined;
  ticketStoreSyncRepairState?: (projectId: string) => { source: string; busy: boolean; error?: string } | undefined;
  searchHelpOpen: Signal<boolean>;
  searchOpen: Signal<boolean>;
  guidanceSearchOpen: Signal<boolean>;
  selectedCorruptKey: Signal<string | undefined>;
  selectedInspectorProps: () => TicketInspectorProps | undefined;
  previewInspectorProps: (row: WireTicketRow) => TicketInspectorProps | undefined;
  selectedProjectId: Signal<string>;
  selectedProjectRestoreRoot: Signal<string>;
  selectedRows: () => WireTicketRow[];
  selectedTicket: Signal<FullTicket | null>;
  selectedTicketKeys: Signal<string[]>;
  selectedView: Signal<TicketView>;
  settingsCategory: () => SettingsCategory;
  /** Settings → Orchestration's selected project detail, shown in the inspector (HS2-W27N1D). */
  settingsInspector?: (current: Project) => SidebarPanelParts | undefined;
  /** Why Settings › Orchestration's New Template… pill is disabled, or undefined when it may add (HS2-0HST1D). */
  orchestrationTemplateAddDisabledReason?: (projectId: string) => string | undefined;
  /** Why Settings › Orchestration's Add Project… pill is disabled, or undefined when it may add (HS2-H9ZRQM). */
  orchestrationProjectAddDisabledReason?: (projectId: string) => string | undefined;
  /**
   * A settings page's selection that another store owns, such as Milestones' inspected card (HS2-S0AC2V)
   * or Orchestration's chosen project (HS2-H9ZRQM), with the noun it goes by.
   */
  ownedSettingsSelection?: (projectId: string, page: string) => OwnedSettingsSelection | undefined;
  /** Whether a project's command settings have loaded (HS2-A6K8D5). */
  commandSettingsReady: (projectId: string) => boolean;
  /** Why App Settings › Devices' "+ Device…" pill is disabled, or undefined when it may enroll (HS2-6348BN). */
  deviceEnrollmentDisabledReason?: () => string | undefined;
  /** App Settings › Notifications' add pills: loaded, and whether a channel exists for Add Rule… (HS2-Q10YY2). */
  notificationSettingsAdd?: () => { ready: boolean; hasChannels: boolean };
  /** Why Project Settings › AI tools' Add Backup Provider… pill is disabled, or undefined (HS2-ZXPBRX). */
  backupProviderAddDisabledReason?: () => string | undefined;
  shellMode: Signal<ProjectStripMode>;
  /** The Systems screen's machines and readings (HS2-DR0ZSQ). */
  systems?: Pick<SystemsController, 'view'>;
  statsProjectId: Signal<string | undefined>;
  sidebarCollapsed: Signal<boolean>;
  sidebarSize: Signal<number>;
  sidebarSurfaceProps: (statsSelected?: boolean) => SidebarSurfaceProps;
  sort: { value: WorkspaceSort };
  sortDirection: { value: WorkspaceSortDirection };
  /** The current project tab's minimized ticket readers (HS2-Q8WF64). */
  minimizedTickets: () => readonly MinimizedTicketSummary[];
  /** Every open project's minimized items, grouped by project, for the cross-project pages (HS2-G5AD9Z). */
  minimizedTicketGroups?: () => readonly MinimizedTicketGroup[];
  terminalDrawerMax: Signal<number>;
  terminalDrawerMin: Signal<number>;
  terminalDrawerMounted: Signal<boolean>;
  terminalDrawerSelected: Signal<string>;
  terminalDrawerTransitioning: Signal<boolean>;
  terminalDrawerVisible: Signal<boolean>;
  terminalGridFullscreen: Signal<boolean>;
  terminalGroups: Signal<TerminalDashboardGroup[]>;
  terminalHiddenCount: (scope: string, projectId?: string) => number;
  terminalOperationsSurfaceProps: () => TerminalOperationsSurfaceProps;
  terminalRailSurfaceProps: () => TerminalRailSurfaceProps;
  terminalVisibility: Signal<TerminalVisibilityState>;
  ticketContextMenuSurface: () => SafeHtml;
  ticketViewActionSpec: (
    view: TicketView,
    canCreate: boolean,
    label?: string,
    size?: 'default' | 'compact',
  ) => TicketViewActionSpec | undefined;
  ticketViewTitle: (view: TicketScope) => string;
  viewMode: Signal<WorkspaceViewMode>;
  viewportMobile: Signal<boolean>;
  /** The side rails' collapse motion, off while the app crosses its phone breakpoint (HS2-WKFVZ7). */
  railMotion: ReadonlySignal<RailMotion>;
  /** The phone navigation stack's pushed entries (HS2-AZTESX). */
  phoneEntries: ReadonlySignal<readonly PhoneNavigationEntry[]>;
  /** The open reader layers as pushed phone views, keyed by frame id (HS2-AZTESX). */
  phoneReaderViews: () => ReadonlyMap<string, NavStackView>;
  /** A pushed entry's short name, for the Back control of the view above it. */
  phoneEntryName: (entry: PhoneNavigationEntry) => string;
  /** The project strip's tabs overflow, so its New ticket launcher shows the compact "Ticket…" label
   * (HS2-RNR35H) and Settings → Commands its compact "Group…"/"Command…" pills (HS2-MQPY61);
   * `projectTabActionFit` decides it from Kerf's fit report. */
  projectTabActionCompact: Signal<boolean>;
  /** The project strip's tabs still overflow, so its Global Dashboards buttons fold into one menu before
   * the launcher compacts (HS2-B0RJBY); `projectTabActionFit` decides it from Kerf's fit report. */
  projectDashboardsFolded: Signal<boolean>;
  workspaceSearchModel: SearchFieldModel;
  guidanceSearchModel: SearchFieldModel;
  workspaceSurfaceProps: () => WorkspaceSurfaceProps;
  /** HS2-XNTFMT: the selected Job's inspector, while a Job (not a ticket) is selected. */
  jobInspector?: () => SidebarPanelParts | undefined;
  /** The search's scope and whether it may switch into All Tickets (HS2-4J6764). */
  searchScope: () => TicketScope;
  allTicketsSearchAvailable: () => boolean;
}

/**
 * The application shell: project tabs, sidebar, workspace, terminal rail and drawer, dialogs, and
 * popups composed into one Workbench. Extracted from the application runtime without behavior
 * changes (HS2-K0VC2C).
 */
export function createHotSheetShell(dependencies: HotSheetShellDependencies) {
  const {
    announcerTrigger,
    announcerPanel,
    appRegionSize,
    capabilitiesFor,
    sourceNameFor,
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
    permissionCount,
    projectTabNotificationCount = permissionCount,
    pairingRequestCount = () => 0,
    workersLive,
    orchestration,
    permissionPopupSurface,
    permissionPopupInSettings = () => false,
    project,
    projectRestoreFailures,
    projectRestoreRank,
    projects,
    minimizedProjectIds,
    desktopRemoteServers,
    remotePlaceholders = signal<readonly RemoteTabPlaceholder[]>([]),
    remoteApprovalReminder = () => undefined,
    deviceCertificateBanner = () => undefined,
    remoteStreamsDown = signal<ReadonlySet<string>>(new Set()),
    incompatibleServerName = () => undefined,
    projectTabClaimClock,
    projectTerminalDrawerProps,
    projectTicketCounts,
    repositorySizeReport,
    ticketStoreSyncReport,
    ticketStoreSyncRepairState,
    searchHelpOpen,
    searchOpen,
    guidanceSearchOpen,
    selectedCorruptKey,
    selectedInspectorProps,
    previewInspectorProps,
    selectedProjectId,
    selectedProjectRestoreRoot,
    selectedRows,
    selectedTicket,
    selectedTicketKeys,
    selectedView,
    settingsCategory,
    settingsInspector,
    ownedSettingsSelection,
    orchestrationTemplateAddDisabledReason,
    orchestrationProjectAddDisabledReason,
    commandSettingsReady,
    deviceEnrollmentDisabledReason,
    notificationSettingsAdd,
    backupProviderAddDisabledReason,
    shellMode,
    systems,
    statsProjectId,
    sidebarCollapsed,
    sidebarSize,
    sidebarSurfaceProps,
    sort,
    sortDirection,
    minimizedTickets,
    minimizedTicketGroups = () => [],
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
    railMotion,
    phoneEntries,
    phoneReaderViews,
    phoneEntryName,
    projectTabActionCompact,
    projectDashboardsFolded,
    workspaceSearchModel,
    guidanceSearchModel,
    workspaceSurfaceProps,
    searchScope,
    allTicketsSearchAvailable,
  } = dependencies;
  const pendingProjectName = (root: string) => root.split('/').filter(Boolean).at(-1) ?? root;
  /**
   * The phone navigation stack's pushed views (HS2-AZTESX): the right-rail surface, then the open
   * readers. The selected ticket's reader shows its row-backed partial or skeleton until its detail
   * loads (HS2-15833W), under the same key, so the loaded reader replaces it in place.
   */
  function phoneCompactNavigation(
    root: string,
    inspector: RailPanelParts | undefined,
    workspaceLoading?: SidebarPanelParts,
  ): AppShellProps['compactNavigation'] {
    const entries = phoneEntries.value;
    if (!viewportMobile.value || entries.length === 0) return undefined;
    const readers = phoneReaderViews();
    const views = entries.flatMap<NavStackView>((entry) => {
      if (entry.kind === 'inspector') {
        if (!inspector || isNavigationPanel(inspector)) return [];
        const view = panelNavigationView(entry.key, inspector);
        if (shellMode.value !== 'systems') return [view];
        // The compact Systems title shrinks before it reaches Back, using the existing panel title.
        return [{ ...view, toolbar: { ...view.toolbar, center: inspector.toolbar.title, centerAlign: 'balanced' } }];
      }
      // A pending open's loading view: the reader skeleton a row open shows before its detail (HS2-SJ3CAD).
      if (entry.kind === 'loading')
        return [panelNavigationView(entry.key, inspectorSkeletonPanel({ slug: entry.slug }))];
      const view =
        entry.frameId === PHONE_WORKSPACE_READER && workspaceLoading
          ? panelNavigationView(entry.key, workspaceLoading)
          : readers.get(entry.frameId);
      return view ? [view] : [];
    });
    return { views, backLabel: phoneNavigationBackLabel(entries, { root, entry: phoneEntryName }) };
  }
  function HotSheetShell() {
    if (initialProjectRestorePending.value) return <ProjectRestoreState />;
    const current = project(),
      serverToRebuild = current ? incompatibleServerName(current) : undefined,
      restoreFailure = projectRestoreFailures.value.find((item) => item.root === selectedProjectRestoreRoot.value),
      // A selected remote tab that is not open yet shows its loading or reconnecting panel (HS2-WNK73S).
      remotePlaceholder = restoreFailure
        ? undefined
        : remotePlaceholders.value.find((item) => remotePlaceholderTabId(item.id) === selectedProjectRestoreRoot.value),
      // A selected still-opening project tab shows its opening panel until it registers (HS2-XGSSK1).
      openingRoot =
        restoreFailure || remotePlaceholder
          ? undefined
          : pendingRestoreEntries((root) => root)
              .map((entry) => entry.item)
              .find((root) => root === selectedProjectRestoreRoot.value);
    if (!current && !restoreFailure && !openingRoot && !remotePlaceholder && minimizedProjectIds.value.length === 0)
      return <AppEmptyState />;
    // A chat hosts the permission sidecar within its own modal top layer, and Settings → Permissions
    // lays it out above its automation controls (HS2-84XE8Q). Otherwise the shell popup uses the global
    // top layer above the terminal drawer (HS2-VBG6W5, HS2-ZESCM2). It always renders in the viewport
    // overlay slot, so crossing between phone and desktop keeps the presented node (HS2-7VRFX0).
    const settingsHostsPermission =
        !restoreFailure && !openingRoot && !remotePlaceholder && permissionPopupInSettings(),
      haltPopup = haltedSessionsController.popup(),
      // A permission request and a halted session outrank a pending note delivery (HS2-6RXBS9).
      popup =
        (conversationOpen.value || settingsHostsPermission ? undefined : permissionPopupSurface('top')) ??
        haltPopup ??
        noteDeliveryPopup(),
      currentJob = current && migrationJobsByRoot.value[current.root],
      currentBackupUnverified = Boolean(
        currentJob?.kind === 'backup' &&
        currentJob.status === 'succeeded' &&
        current?.hs1DatabasePath &&
        !current.hs1CleanupEligible,
      );
    trackReactiveRead(projectTabClaimClock.value);
    const projectTabs = projects.value.map((item) => {
        const counts = projectTicketCounts(item.id),
          job = migrationJobsByRoot.value[item.root],
          backupUnverified = Boolean(
            job?.kind === 'backup' && job.status === 'succeeded' && item.hs1DatabasePath && !item.hs1CleanupEligible,
          );
        return {
          id: item.id,
          name: item.name,
          location: parseRemoteProjectId(item.id) ? ('remote' as const) : ('local' as const),
          disconnected: Boolean(
            parseRemoteProjectId(item.id) &&
            (remoteStreamsDown.value.has(item.id) ||
              desktopRemoteServers.value.find((server) => server.id === parseRemoteProjectId(item.id)?.bindingId)
                ?.last_failure),
          ),
          selected: !restoreFailure && !openingRoot && !remotePlaceholder && item.id === selectedProjectId.value,
          notificationCount: projectTabNotificationCount(item.id),
          // A halted session or unanswered AI question in this project's terminals needs the user; the
          // icon's label names each such session (HS2-BM4Y6J).
          ...attentionProps(
            projectAttentionLabel(
              terminalGroups.value.flatMap((group) => (group.projectId === item.id ? group.sessions : [])),
            ),
          ),
          upNextCount: counts.up_next,
          activeTicketCount: Math.max(0, counts.active - (counts.remote_active ?? 0)),
          countsPartial: partialSourcesByProject.value[item.id] ?? false,
          dropTarget: projectTabDropKind(item.id),
          operation:
            job && (!(job.kind === 'backup' && job.status === 'succeeded') || backupUnverified)
              ? {
                  label: `${item.name}: ${job.status === 'running' ? migrationPhaseLabel(job.progress) : job.status === 'succeeded' && !backupUnverified ? 'Import complete; backup needed' : 'Migration needs attention'}`,
                  state: backupUnverified ? ('failed' as const) : job.status,
                  percent: job.status === 'running' ? migrationPercent(job.progress) : undefined,
                }
              : undefined,
        };
      }),
      // Still-opening remembered projects sit at their remembered positions as named pending tabs
      // until they register or fail (HS2-2BEJXD, HS2-XGSSK1).
      rankedProjectTabs = interleaveByRank<{ tab: ProjectTabProps; rank?: number }>(
        projectTabs.map((tab) => ({ tab, rank: projectRestoreRank(tab.id) })),
        (entry) => entry.rank,
        [
          ...pendingRestoreEntries<{ tab: ProjectTabProps }>((root) => ({
            tab: {
              id: `${PENDING_PROJECT_TAB_PREFIX}${root}`,
              name: pendingProjectName(root),
              location: 'local',
              selected: root === openingRoot,
              pending: true,
            },
          })),
          // Remembered remote tabs hold their saved positions while loading or reconnecting; the
          // opened tab takes the same rank (HS2-EJ5K09, HS2-WNK73S).
          // A placeholder whose project already registered is finishing its activation: show the real tab only.
          ...remotePlaceholders.value
            .filter((item) => !projectTabs.some((tab) => tab.id === item.id))
            .map((item) => ({
              rank: item.rank,
              item: {
                tab: {
                  id: remotePlaceholderTabId(item.id),
                  name: item.name,
                  location: 'remote' as const,
                  selected: item.id === remotePlaceholder?.id,
                  pending: item.phase === 'loading',
                  busy: item.phase === 'reconnecting' && item.connecting,
                  disconnected: item.phase === 'reconnecting',
                  // Placeholders reorder like opened tabs (HS2-76EZFJ); Kerf keeps a loading (`pending`)
                  // tab undraggable (KF-0X86ZV).
                },
              },
            })),
        ],
      ).map((entry) => entry.tab);
    const hidden = new Set(minimizedProjectIds.value),
      // A Restore Project row carries its tab's computed status, so the menu draws the tab's own
      // location icon, counts, and alerts (HS2-R64JXA).
      // `projectTabs` maps `projects` one to one, so each index names the same project.
      minimizedProjects = projectTabs.flatMap((tab, index) => {
        const tabProject = projects.value[index];
        return tabProject && hidden.has(tab.id)
          ? [{ ...tab, description: minimizedProjectDescription(tabProject, projects.value) }]
          : [];
      });
    const tabs = [
      ...rankedProjectTabs.filter((tab) => !hidden.has(tab.id)),
      ...projectRestoreFailures.value.map((item) => ({
        id: projectRestoreTabId(item.root),
        name: item.name,
        location: 'local' as const,
        selected: item.root === restoreFailure?.root,
        attention: true,
        restoreFailure: true,
        draggable: false,
      })),
    ];
    if (shellMode.value !== 'project') {
      const active = activeTerminalVisibilityGroup(terminalVisibility.value, TERMINAL_DASHBOARD_VISIBILITY_SCOPE);
      // HS2-DR0ZSQ: Systems keeps both rails, the Machines list on the left and the machine's
      // sessions on the right, like the other dashboards.
      const systemsView = shellMode.value === 'systems' ? systems?.view() : undefined;
      // The same Minimized control floats here as on project pages, listing every open project's
      // minimized items under each project's heading (HS2-G5AD9Z).
      const minimizedGroups = minimizedTicketGroups(),
        minimizedControl =
          minimizedGroups.length > 0 ? <MinimizedTicketsControl groups={minimizedGroups} /> : undefined;
      return (
        <MainShell
          dashboardsFolded={projectDashboardsFolded.value}
          tabs={tabs}
          minimizedProjects={minimizedProjects}
          announcerTrigger={announcerTrigger()}
          announcer={announcerPanel()}
          mode={shellMode.value}
          projectStats={shellMode.value === 'stats' && Boolean(statsProjectId.value)}
          gridFullscreen={shellMode.value === 'terminals' && terminalGridFullscreen.value}
          mobile={viewportMobile.value}
          railMotion={railMotion.value}
          sidebar={
            shellMode.value === 'terminals'
              ? terminalOperationsSurfacePanel(terminalOperationsSurfaceProps())
              : systemsView
                ? systemsSidebarPanel(systemsView.sidebar)
                : statsProjectId.value
                  ? sidebarSurfacePanel(sidebarSurfaceProps(true))
                  : statsSidebarPanel()
          }
          sidebarVisible={!sidebarCollapsed.value}
          sidebarSize={sidebarSize.value}
          header={
            <WorkspaceIdentity
              projectName={
                shellMode.value === 'terminals' ? 'Workspace Grid' : shellMode.value === 'systems' ? 'Systems' : 'Stats'
              }
            />
          }
          headerActions={
            shellMode.value === 'terminals' ? (
              <TerminalDashboardControls
                hiddenCount={terminalHiddenCount(TERMINAL_DASHBOARD_VISIBILITY_SCOPE)}
                visibilityGroups={terminalVisibility.value.groups}
                activeVisibilityGroupId={active.id}
                visibilityScope={TERMINAL_DASHBOARD_VISIBILITY_SCOPE}
              />
            ) : undefined
          }
          workspace={
            systemsView ? (
              <GlobalWorkspaceSurface kind="systems" systems={systemsView.workspace} />
            ) : (
              (() => {
                const surface = globalWorkspaceSurfaceProps();
                // The grid's own floating controls hold the Minimized control at that corner.
                return surface.kind === 'terminals' ? (
                  <GlobalWorkspaceSurface kind="terminals" dashboard={{ ...surface.dashboard, minimizedControl }} />
                ) : (
                  <GlobalWorkspaceSurface {...surface} />
                );
              })()
            )
          }
          workspacePresentation="edge-to-edge"
          minimizedTickets={shellMode.value === 'terminals' ? undefined : minimizedControl}
          inspector={
            shellMode.value === 'terminals'
              ? (() => {
                  // The rail's project switcher lists minimized projects under its own submenu with
                  // their tab status, as the Restore Project menu draws them (HS2-2609BW).
                  const { rail } = terminalRailSurfaceProps();
                  return terminalRailSurfacePanel({ rail: { ...rail, minimizedProjects } });
                })()
              : systemsView
                ? systemsInspectorPanel(systemsView.inspector)
                : statsInspectorPanel()
          }
          inspectorVisible={!inspectorCollapsed.value}
          inspectorSize={inspectorSize.value}
          // A phone drops the Workspace Grid's ticket rail and Stats details and pushes a machine's
          // details (HS2-AZTESX decision 8).
          compactNavigation={phoneCompactNavigation(
            shellMode.value === 'terminals' ? 'Workspace Grid' : shellMode.value === 'systems' ? 'Systems' : 'Stats',
            systemsView ? systemsInspectorPanel(systemsView.inspector) : undefined,
          )}
          sidePanelSeparator={magnifiedTerminalKey.value ? 'hidden' : 'auto'}
          workAreaFocusRing={!magnifiedTerminalKey.value}
          overlay={ticketContextMenuSurface()}
          viewportOverlay={popup}
        />
      );
    }
    // A selected tab that is not ready (unavailable, remote loading or reconnecting, or still opening)
    // keeps every shell region at the user's remembered visibility and size: the rails and terminal
    // drawer render empty and every project control stays in place, disabled with the reason, so the
    // layout never jumps between a working and a non-ready tab (HS2-H0QGK7).
    const unavailableKind = unavailableProjectKind({
      restoreFailure: Boolean(restoreFailure),
      remotePhase: remotePlaceholder?.phase,
      opening: Boolean(openingRoot),
    });
    if (unavailableKind) {
      const unavailableName = restoreFailure?.name ?? remotePlaceholder?.name ?? pendingProjectName(openingRoot ?? ''),
        unavailable = unavailableProjectShell(unavailableKind, unavailableName),
        workspace = restoreFailure ? (
          <ProjectRestoreError {...restoreFailure} />
        ) : remotePlaceholder ? (
          <RemoteProjectPlaceholder
            projectId={remotePlaceholder.id}
            name={remotePlaceholder.name}
            phase={remotePlaceholder.phase}
            connecting={remotePlaceholder.connecting}
            bindingId={remotePlaceholder.bindingId}
            {...(remotePlaceholder.hostName ? { hostName: remotePlaceholder.hostName } : {})}
            {...(remotePlaceholder.credentialAccess ? { credentialAccess: remotePlaceholder.credentialAccess } : {})}
            {...(remotePlaceholder.error ? { error: remotePlaceholder.error } : {})}
            renewalRequested={remotePlaceholder.renewalRequested ?? false}
          />
        ) : (
          <ProjectOpeningState name={unavailableName} />
        );
      return (
        <MainShell
          dashboardsFolded={projectDashboardsFolded.value}
          tabs={tabs}
          minimizedProjects={minimizedProjects}
          announcerTrigger={announcerTrigger()}
          announcer={announcerPanel()}
          mode="project"
          mobile={viewportMobile.value}
          railMotion={railMotion.value}
          sidebar={unavailableSidebarPanel(unavailable.sidebar)}
          sidebarVisible={!sidebarCollapsed.value}
          sidebarSize={sidebarSize.value}
          header={
            <WorkspaceIdentity
              projectName={restoreFailure ? 'Project unavailable' : unavailableName}
              id="workspace-page-title"
              headingLevel={1}
            />
          }
          headerActions={
            <WorkspaceControls
              mode={viewMode.value}
              sort={sort.value}
              sortDirection={sortDirection.value}
              unavailableReason={unavailable.reason}
            />
          }
          projectTabAction={
            viewportMobile.value
              ? undefined
              : {
                  kind: 'new-ticket',
                  disabledReason: unavailable.reason,
                  ...(projectTabActionCompact.value ? { label: 'Ticket…', size: 'compact' as const } : {}),
                }
          }
          workspace={workspace}
          terminalDrawer={
            terminalDrawerMounted.value ? <UnavailableTerminalDrawer message={unavailable.drawer} /> : <></>
          }
          terminalDrawerVisible={terminalDrawerVisible.value}
          terminalDrawerSize={appRegionSize('app-bottom-drawer')}
          terminalDrawerMax={terminalDrawerMax.value}
          terminalDrawerMin={terminalDrawerMin.value}
          terminalDrawerTransitioning={terminalDrawerTransitioning.value}
          terminalDrawerDisabledReason={unavailable.reason}
          inspector={unavailableInspectorPanel(unavailable.inspector)}
          inspectorVisible={!inspectorCollapsed.value}
          inspectorSize={inspectorSize.value}
          viewportOverlay={popup}
        />
      );
    }
    if (tabs.length === 0 && minimizedProjects.length > 0)
      return (
        <MainShell
          dashboardsFolded={projectDashboardsFolded.value}
          tabs={tabs}
          minimizedProjects={minimizedProjects}
          announcerTrigger={announcerTrigger()}
          announcer={announcerPanel()}
          mode="project"
          header={<WorkspaceIdentity projectName="Projects minimized" id="workspace-page-title" headingLevel={1} />}
          mobile={viewportMobile.value}
          railMotion={railMotion.value}
          workspace={
            <AppMessageState
              title="All projects are minimized"
              message="Restore a project from Minimized Projects or add another project."
            />
          }
          inspectorVisible={false}
          viewportOverlay={popup}
        />
      );
    if (!current) return <AppEmptyState />;
    const selection = selectedRows(),
      selectedKey = selectedTicketKeys.value.length === 1 ? selectedTicketKeys.value[0] : undefined,
      // The skeleton names the ticket by the slug people read (HS2-0SB96H).
      selectedSlug = selectedKey
        ? (selection.find((ticket) => ticket.qualified_id === selectedKey)?.slug ?? selectedKey)
        : undefined,
      selectedReady = Boolean(selectedKey && selectedTicket.value?.qualified_id === selectedKey),
      selectedTransitioning = Boolean(selectedKey && selectedTicket.value && !selectedReady),
      // An uncached ticket renders from its list row while the full detail loads (HS2-15833W).
      previewRow =
        selectedKey && !selectedReady ? selection.find((ticket) => ticket.qualified_id === selectedKey) : undefined,
      inspectorProps = selectedReady
        ? selectedInspectorProps()
        : previewRow
          ? previewInspectorProps(previewRow)
          : undefined,
      corruptKey = selectedCorruptKey.value,
      corruptTicket = corruptKey
        ? corruptTickets.value.find((item) => corruptTicketKey(item) === corruptKey)
        : undefined,
      canCreate = !['settings', 'notifications'].includes(viewMode.value) && canCreateTicketInView(selectedView.value),
      // The picker names the visible view, Ticket errors included, mirroring the sidebar (HS2-0VPMFS).
      mobileChoices = mobileViewChoices({
        selectedView: selectedView.value,
        trashCount: projectTicketCounts(current.id).trash ?? 0,
        corruptCount: corruptTickets.value.length,
        customViews: customViewsFor(current.id).map((view) => ({
          value: customTicketViewId(view.id),
          label: view.name,
        })),
      });
    const workspaceTitle = (() => {
      switch (viewMode.value) {
        case 'notifications':
          return notificationViewTitle(notificationView.value);
        case 'settings':
          return settingsCategoryTitle(settingsCategory());
        case 'workers':
          return 'Workers';
        case 'orchestration':
          return 'Orchestration';
        case 'board':
        case 'list':
          // Searching filters the selected view; the heading keeps that view's title (HS2-18Y67S) unless
          // the search covers All Tickets (HS2-4J6764).
          return ticketViewTitle(searchScope());
        default:
          return viewMode.value satisfies never;
      }
    })();
    // Settings pages put their page-level add actions where ticket views put New ticket…
    // (HS2-G9J35B, HS2-YKB7HS).
    const settingsAction: TicketViewActionSpec | undefined =
      viewMode.value !== 'settings'
        ? undefined
        : settingsCategory() === 'sources'
          ? { kind: 'add-data-source' }
          : settingsCategory() === 'groups'
            ? { kind: 'new-group' }
            : settingsCategory() === 'automation'
              ? // Settings › Automation's New Rule… (HS2-Q60S9A), compact like New Milestone….
                {
                  kind: 'new-automation-rule',
                  size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                }
              : settingsCategory() === 'claim-backends'
                ? // Settings › Claim backends' Add Backend… (HS2-VXGJTD), compact like New Rule….
                  {
                    kind: 'add-claim-backend',
                    size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                  }
                : settingsCategory() === 'remote-change'
                  ? // Settings › Remote changes' Add Connection… (HS2-9DHKTF), compact like Add Backend….
                    {
                      kind: 'add-remote-change-connection',
                      size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                    }
                  : settingsCategory() === 'ticket-guidance'
                    ? // Settings › Ticket guidance's Add Tag Guidance… (HS2-6HNKGA), compact like New Rule….
                      {
                        kind: 'add-tag-guidance',
                        size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                      }
                    : settingsCategory() === 'milestones'
                      ? // Settings › Milestones' New Milestone… action and dialog (HS2-81Z203).
                        {
                          kind: 'new-milestone',
                          size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                        }
                      : settingsCategory() === 'commands'
                        ? {
                            kind: 'command-settings',
                            size: viewportMobile.value ? 'compact' : 'default',
                            ready: commandSettingsReady(current.id),
                          }
                        : settingsCategory() === 'devices' && deviceEnrollmentDisabledReason
                          ? // App Settings › Devices' Add Device… (HS2-6348BN), compact like New Rule….
                            {
                              kind: 'add-device',
                              size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                              disabledReason: deviceEnrollmentDisabledReason(),
                            }
                          : settingsCategory() === 'notifications' && notificationSettingsAdd
                            ? // App Settings › Notifications' Add Channel… and Add Rule… (HS2-Q10YY2).
                              {
                                kind: 'notification-settings',
                                size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                                ...notificationSettingsAdd(),
                              }
                            : settingsCategory() === 'ai' && backupProviderAddDisabledReason
                              ? // Project Settings › AI tools' Add Backup Provider… (HS2-ZXPBRX).
                                {
                                  kind: 'add-backup-provider',
                                  size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                                  disabledReason: backupProviderAddDisabledReason(),
                                }
                              : settingsCategory() === 'orchestration' && orchestrationTemplateAddDisabledReason
                                ? // Settings › Orchestration's Add Project… (HS2-H9ZRQM) and New Template… (HS2-0HST1D).
                                  {
                                    kind: 'orchestration-settings',
                                    size: viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                                    projectAddDisabledReason: orchestrationProjectAddDisabledReason?.(current.id),
                                    templateAddDisabledReason: orchestrationTemplateAddDisabledReason(current.id),
                                  }
                                : settingsCategory() === 'general'
                                  ? // App Settings › General › Host health disks' Add Disk… (HS2-3QWC22).
                                    {
                                      kind: 'add-host-disk',
                                      size:
                                        viewportMobile.value || projectTabActionCompact.value ? 'compact' : 'default',
                                    }
                                  : undefined;
    const headingAction: TicketViewActionSpec | undefined = ![
      'settings',
      'notifications',
      'workers',
      'orchestration',
    ].includes(viewMode.value)
      ? ticketViewActionSpec(selectedView.value, canCreate)
      : settingsAction;
    // Heading Toolbars render the view action as literal `trailing` content: Kerf Toolbar accepts one
    // standalone primary wa-button there (KF-9N7K8S, HS2-F4P7ZA).
    const secondaryPageHeader = (
      <Toolbar
        dividerSides=""
        leading={<ToolbarText text={workspaceTitle} id="workspace-page-title" size="xlarge" headingLevel={1} />}
        trailing={headingAction && <TicketViewAction action={headingAction} />}
      />
    );
    const allTickets = searchScope() === ALL_TICKETS_SCOPE,
      ticketWorkspace = viewMode.value === 'list' || viewMode.value === 'board';
    // The phone view picker names sidebar views only; All Tickets shows its title header instead.
    const mobileView: AppShellMobileView | undefined =
        viewportMobile.value && !['settings', 'notifications', 'orchestration'].includes(viewMode.value) && !allTickets
          ? {
              value: selectedView.value,
              choices: mobileChoices,
              action: ticketViewActionSpec(selectedView.value, canCreate),
            }
          : undefined,
      pageHeader =
        viewMode.value === 'orchestration'
          ? orchestration?.pageHeader()
          : viewportMobile.value && !mobileView
            ? secondaryPageHeader
            : undefined;
    // Settings › Milestones inspects the selected milestone (HS2-0QGM8S, HS2-5528EM).
    const milestoneSurface = viewMode.value === 'settings' && settingsCategory() === 'milestones';
    const milestoneInspectorOnPhone = milestoneSurface && viewportMobile.value && !inspectorCollapsed.value;
    const drawerViewAllowed = !milestoneInspectorOnPhone && !['settings', 'notifications'].includes(viewMode.value);
    const inspectorContent = (() => {
      switch (viewMode.value) {
        case 'notifications':
          return notificationInspectorSurfacePanel();
        case 'settings':
          return settingsInspector?.(current) ?? inspectorPlaceholderPanel({ selectionCount: 0 });
        case 'orchestration':
          return orchestration?.inspector() ?? inspectorPlaceholderPanel({ selectionCount: 0 });
        case 'workers':
        case 'board':
        case 'list':
          if (corruptKey)
            return corruptInspectorPanel({
              ticket: corruptTicket,
              recovery: corruptRecovery.value[corruptKey],
              selectionCount: selectedTicketKeys.value.length,
            });
          if (inspectorProps) return inspectorPanel(inspectorProps);
          {
            const job = dependencies.jobInspector?.();
            if (job) return job;
          }
          if (selectedTransitioning) return inspectorSkeletonPanel({ slug: selectedSlug });
          return inspectorPlaceholderPanel({ selectionCount: selectedTicketKeys.value.length });
        default:
          return viewMode.value satisfies never;
      }
    })();
    const minimizedTicketList = minimizedTickets();
    // List View lays Queue, Backlog, and Archive out as pinned milestone lanes, a board (HS2-HC6CVE).
    const workspace = workspaceSurfaceProps();
    return (
      <MainShell
        dashboardsFolded={projectDashboardsFolded.value}
        tabs={tabs}
        minimizedProjects={minimizedProjects}
        announcerTrigger={announcerTrigger()}
        announcer={announcerPanel()}
        mode="project"
        workspaceSearchOpen={
          // Workers filters its columns with the same search (HS2-N7T4HV).
          (searchOpen.value && ticketSearchView(viewMode.value)) ||
          (guidanceSearchOpen.value && viewMode.value === 'settings' && settingsCategory() === 'guidance')
        }
        mobile={viewportMobile.value}
        railMotion={railMotion.value}
        sidebar={sidebarSurfacePanel(sidebarSurfaceProps())}
        sidebarVisible={!sidebarCollapsed.value}
        sidebarSize={sidebarSize.value}
        header={
          viewportMobile.value ? (
            <></>
          ) : (
            <WorkspaceIdentity projectName={workspaceTitle} id="workspace-page-title" headingLevel={1} />
          )
        }
        headerActions={
          <WorkspaceControls
            mode={viewMode.value}
            guidanceSearch={viewMode.value === 'settings' && settingsCategory() === 'guidance'}
            guidanceRecommendations={
              viewMode.value === 'settings' && settingsCategory() === 'guidance' && featureOn('ai-recommendations')
            }
            searchOpen={
              viewMode.value === 'settings' && settingsCategory() === 'guidance'
                ? guidanceSearchOpen.value
                : searchOpen.value && ticketSearchView(viewMode.value)
            }
            searchModel={
              viewMode.value === 'settings' && settingsCategory() === 'guidance'
                ? guidanceSearchModel
                : workspaceSearchModel
            }
            searchHelpOpen={searchHelpOpen.value}
            sort={sort.value}
            sortDirection={sortDirection.value}
            notificationCount={permissionCount(current.id)}
            settingsCount={pairingRequestCount()}
            workers={workersLive?.(current.id)}
            orchestration={orchestration?.available(current.id) ?? false}
            selectedTicketCount={selection.length}
            selectedTicketsUpNext={workspaceUpNextState(selection.map((ticket) => ticket.up_next))}
            selectedTicketsUpNextEligible={
              selection.length > 0 &&
              selection.every((ticket) => ticket.status === 'not_started' || ticket.status === 'started')
            }
            selectedTicketsUpNextDisabledReason={ticketUpNextDisabledReason(selection, capabilitiesFor, sourceNameFor)}
            selectedTicketsMutable={canBulkUpdate(selection, capabilitiesFor)}
            pageSelection={
              viewMode.value === 'settings'
                ? settingsPageSelection(
                    current.id,
                    settingsCategory(),
                    ownedSettingsSelection?.(current.id, settingsCategory()),
                  )
                : undefined
            }
          />
        }
        projectTabAction={
          viewportMobile.value
            ? undefined
            : projectTabActionCompact.value && headingAction?.kind === 'new-ticket'
              ? ticketViewActionSpec(selectedView.value, canCreate, 'Ticket…', 'compact')
              : // Settings → Commands compacts its two add pills the same way before the tabs shrink (HS2-MQPY61).
                projectTabActionCompact.value && headingAction?.kind === 'command-settings'
                ? { ...headingAction, size: 'compact' }
                : headingAction
        }
        banner={
          <>
            <CompatibilityBannerSurface
              assessment={current.compatibility}
              revisionMismatchExplained={Boolean(current.serverBuildNotice)}
            />
            {currentJob &&
              !(
                currentJob.kind === 'backup' &&
                currentJob.status === 'succeeded' &&
                !currentBackupUnverified &&
                !migrationConnectionErrors.value[current.root]
              ) && (
                <Hs1JobBanner
                  job={currentJob}
                  backupVerified={!currentBackupUnverified}
                  connectionError={migrationConnectionErrors.value[current.root]}
                />
              )}
            {/* Details open in a modal, not inline below the banner (HS2-EEBM4W). */}
            <Hs1JobDetailsDialog job={migrationJobDetails.value[current.root] ? currentJob : undefined} />
            {current.needsHs1Migration && !currentJob && hs1MigrationProject.value?.id !== current.id && (
              <Hs1MigrationBanner databasePath={current.hs1DatabasePath ?? `${current.root}/.hotsheet/db`} />
            )}{' '}
            {current.hs1CleanupEligible &&
              !hs1CleanupPromptDismissed(localStorage, current.id, hs1SourceIdentity(current)) && <Hs1CleanupBanner />}
            {current.hs1RegistrationRepairAvailable &&
              !hs1CleanupPromptDismissed(localStorage, current.id, hs1SourceIdentity(current)) && (
                <Hs1RegistrationRepairBanner />
              )}
            {serverToRebuild === undefined && remoteStreamsDown.value.has(current.id) && (
              <RemoteReconnectingBanner host={current.remoteHost ?? current.name} />
            )}
            {current.setupWarning && <ProjectSetupWarningBanner detail={current.setupWarning} />}
            {current.codexHooksChanged && <CodexHooksNoticeBanner path={current.codexHooksChanged} />}
            {current.codexInstructionBudgetLow && (
              <CodexInstructionBudgetBanner notice={current.codexInstructionBudgetLow} />
            )}
            {visibleMcpLaunchNotices(localStorage, current.id, current.mcpLaunchNotices).map((notice) => (
              <McpLaunchNoticeBanner notice={notice} />
            ))}
            {showsStaleSourceNotice(current.compatibility) && <SourceStaleNoticeBanner />}
            {(serverToRebuild !== undefined || showsClientUpdateNotice()) && (
              <ClientUpdateNoticeBanner rebuildServerName={serverToRebuild} />
            )}
            {(() => {
              const reminder = remoteApprovalReminder(current.id);
              return reminder && <RemoteApprovalReminderBanner reminder={reminder} />;
            })()}
            {deviceCertificateBanner()}
            {RepositorySizeBanner({
              report: repositorySizeReport(current.id),
              dismissed: current.repositorySizeWarningDismissed,
              projectId: current.id,
            })}
            {TicketStoreSyncBanner({
              report: ticketStoreSyncReport(current.id),
              syncRepair: ticketStoreSyncRepairState?.(current.id),
              hostActionsAvailable: attachmentRepairAvailable(current),
            })}
            {GroupRegistrySyncBanner({ status: projectGroupRegistrySync.value[current.id] })}
            {TicketGroupOperationBanner({ operation: ticketGroupOperation.value, projectId: current.id })}
            {current.serverBuildNotice && !current.serverBuildNoticeDismissed && (
              <ServerBuildNoticeBanner detail={current.serverBuildNotice} />
            )}
            {notificationsPaused.value && (
              <NotificationsPausedBanner
                waiting={pendingPermissions().length}
                halted={haltedSessionsController.waiting()}
              />
            )}
          </>
        }
        pageHeader={pageHeader}
        mobileView={mobileView}
        workspace={<WorkspaceSurface {...workspace} />}
        workspaceFloating={
          ticketWorkspace && allTicketsSearchAvailable() ? (
            <SearchScopeToolbar allTickets={allTickets} viewLabel={ticketViewTitle(selectedView.value)} />
          ) : undefined
        }
        minimizedTickets={
          minimizedTicketList.length > 0 ? <MinimizedTicketsControl tickets={minimizedTicketList} /> : undefined
        }
        workspacePresentation={
          workspace.kind === 'board' || viewMode.value === 'workers' || viewMode.value === 'orchestration'
            ? 'edge-to-edge'
            : viewMode.value === 'settings' && settingsCategory() === 'guidance'
              ? 'guidance'
              : 'inset'
        }
        terminalDrawer={
          drawerViewAllowed ? (
            terminalDrawerMounted.value ? (
              <ProjectTerminalDrawerSurface drawer={projectTerminalDrawerProps()} />
            ) : (
              <></>
            )
          ) : undefined
        }
        terminalDrawerVisible={terminalDrawerVisible.value && drawerViewAllowed}
        terminalDrawerSize={appRegionSize('app-bottom-drawer')}
        terminalDrawerMax={terminalDrawerMax.value}
        terminalDrawerMin={terminalDrawerMin.value}
        terminalDrawerTransitioning={terminalDrawerTransitioning.value}
        terminalFocusMode={
          mobileTerminalFocus.value.active &&
          mobileTerminalFocus.value.terminalId === terminalDrawerSelected.value &&
          viewportMobile.value &&
          terminalDrawerVisible.value &&
          drawerViewAllowed
        }
        sidePanelSeparator={magnifiedTerminalKey.value ? 'hidden' : 'auto'}
        workAreaFocusRing={!magnifiedTerminalKey.value && !milestoneSurface}
        inspector={inspectorContent}
        inspectorVisible={!inspectorCollapsed.value}
        inspectorSize={inspectorSize.value}
        compactNavigation={phoneCompactNavigation(
          workspaceTitle,
          inspectorContent,
          selectedSlug && !selectedReady
            ? inspectorProps
              ? inspectorPanel({ ...inspectorProps, presentation: 'reader', pushed: true })
              : inspectorSkeletonPanel({ slug: selectedSlug })
            : undefined,
        )}
        // HS2-9WXBGF: the Milestones view's only ticket menu opens on an inspector card, which a phone
        // pushes as its own page; the viewport slot keeps that menu and its close dialog visible there.
        overlay={milestoneSurface ? undefined : ticketContextMenuSurface()}
        viewportOverlay={
          milestoneSurface ? (
            <>
              {popup}
              {ticketContextMenuSurface()}
            </>
          ) : (
            popup
          )
        }
      />
    );
  }
  return { HotSheetShell };
}
