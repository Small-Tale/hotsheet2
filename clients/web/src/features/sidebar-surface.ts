import { signal } from 'kerfjs';

import { usesDefaultDrive } from '../ai-provider-defaults';
import type {
  AiToolDefaults,
  CheckoutTicketCounts,
  CommandDefinition,
  CommandRun,
  CorruptTicket,
  CustomView,
  JobView,
  RepositoryStatus,
  TicketRow as WireTicketRow,
  ToolConnection,
} from '../api';
import type { createClientNotifications } from '../client-notifications';
import { commandClickActionLabel, type ScheduleView, sidebarCommandDefinitions } from '../command-schedules';
import type { AiAllowanceSummaryProps } from '../components/ai-allowance-summary';
import type { AiToolDescriptor } from '../components/drive-options-menu';
import type { NotificationView } from '../components/notification-navigation';
import {
  parseProjectSidebarPage,
  type ProjectSidebarPage,
  projectSidebarPageStorageKey,
} from '../components/project-sidebar';
import type { SettingsCategory } from '../components/settings-navigation';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import type { SidebarSurfaceProps } from '../components/workspace-composition-surfaces';
import type { WorkspaceViewMode } from '../components/workspace-header';
import type { LaunchAvailability } from '../continue-offer';
import { defaultDriveChoice } from '../first-turn-fallback';
import type { HostGaugeReadings } from '../host-gauges';
import type { HostHealthSnapshot } from '../host-health';
import type { Project } from '../interactions/types';
import { skippedProvidersSentence } from '../launch-fallback';
import type { LiveStateStore } from '../live-state';
import { commandJobFeedback, commandJobKey } from '../project-command-jobs';
import {
  projectChatConnectionId,
  projectConnections,
  projectDriveConnection,
  projectDriveControlState,
  type ProjectDriveTarget,
  projectDriveTarget,
} from '../project-drive';
import { hostCallouts, projectLiveSummary } from '../project-live-summary';
import { isRemoteProjectId } from '../remote-projects/identity';
import { ticketCompletionTrend } from '../ticket-completion-trend';
import { isTicketDropTarget, viewTicketDropKey } from '../ticket-drop-target';
import { customTicketViewId, type TicketScope, ticketSearchCountViews, type TicketView } from '../ticket-views';
import type { SidebarSearchCounts } from './workspace-search';

/** A signal as the sidebar projection reads it. */
interface Readable<T> {
  readonly value: T;
}

/** Live application bindings the project sidebar projection reads (HS2-BSSWGV). */
export interface SidebarSurfaceDependencies {
  viewMode: Readable<WorkspaceViewMode>;
  notificationView: Readable<NotificationView>;
  clientNotifications: ReturnType<typeof createClientNotifications>;
  notificationsPaused: Readable<boolean>;
  partialSourcesByProject: Readable<Record<string, boolean>>;
  sidebarSearchCounts: Readable<SidebarSearchCounts | undefined>;
  repository: Readable<RepositoryStatus | null>;
  repositoryError: Readable<string>;
  tickets: Readable<WireTicketRow[]>;
  selectedView: Readable<TicketView>;
  corruptTickets: Readable<CorruptTicket[]>;
  driveConnectionsByProject: Readable<Record<string, ToolConnection[]>>;
  terminalGroups: Readable<TerminalDashboardGroup[]>;
  drivePendingByProject: Readable<Record<string, boolean>>;
  commandDefinitions: Readable<CommandDefinition[]>;
  commandGroupExpanded: Readable<boolean>;
  commandGroupsCollapsed: Readable<Record<string, string[]>>;
  driveOptionsOpen: Readable<boolean>;
  driveOptionsAnchor: Readable<{ x: number; y: number } | undefined>;
  aiTools: Readable<AiToolDescriptor[]>;
  aiSettingsLoading: Readable<boolean>;
  aiSettingsMessage: Readable<string>;
  driveOverridesByProject: Readable<Record<string, Partial<AiToolDefaults>>>;
  aiDefaults: Readable<AiToolDefaults>;
  conversationOpen: Readable<boolean>;
  conversationConnectionId: Readable<string | undefined>;
  /** Unread AI chat messages across the project's conversations (HS2-59CXAC). */
  projectConversationUnread: (projectId: string) => number;
  project: () => Project | undefined;
  settingsCategory: () => SettingsCategory;
  /** The project is an Orchestration project, so Settings lists its Orchestration category (HS2-W27N1D). */
  settingsOrchestration?: () => boolean;
  /** Pairing requests waiting for this host's approval (HS2-BZHMEV). */
  pairingRequestCount?: () => number;
  projectPermissionHistory: (projectId: string) => ReadonlyArray<{ resolvedAt: number }>;
  projectPendingPermissions: (projectId: string) => readonly unknown[];
  projectTicketCounts: (projectId: string) => CheckoutTicketCounts;
  searchBarActive: () => boolean;
  searchSignature: () => string;
  /** The search's scope; while it is All Tickets no sidebar view is selected (HS2-4J6764). */
  searchScope: () => TicketScope;
  customViewsFor: (projectId: string) => CustomView[];
  effectiveDriveSelection: (projectId: string) => AiToolDefaults;
  commandRunFor: (commandId: string) => CommandRun | undefined;
  commandJobFor: (projectId: string, command: CommandDefinition) => JobView | undefined;
  commandJobPending: (projectId: string, commandId: string) => boolean;
  /** The project's command schedules; an actively scheduled AI command leaves the sidebar (HS2-MA31ZN). */
  commandSchedules?: (projectId: string) => readonly ScheduleView[];
  commandIcon: (command: CommandDefinition) => string;
  aiToolLabel: (tool: string) => string;
  /** The server-pushed live state the Live section reads (HS2-JTTQMY, HS2-F788GW). */
  liveStates?: Pick<LiveStateStore, 'forProject'>;
  /** The render-only clock that ages the Live section; its timer never issues requests. */
  liveClock?: Readable<number>;
  /**
   * The health of the machine a project runs on, for the Live section's threshold callouts
   * (HS2-DTAVQA): a remote project's own server, never this machine's (HS2-K4DY5G).
   */
  hostHealth?: (projectId: string) => HostHealthSnapshot | undefined;
  /** Gauges for the same host as the callouts, including freshness and fast CPU when available. */
  hostGauges?: (project: Project) => HostGaugeReadings | undefined;
  /**
   * HS2-99S0ME: the project's launch availability reading (if read) and the render time it is
   * judged at, from the HS2-NAR3Y0 reader, which re-reads only on `tool_capacity` events or a resync.
   */
  driveLaunchAvailability?: (projectId: string) => { reading: LaunchAvailability | undefined; now: number };
  /** HS2-DWH09K: the Host Stats page's AI allowances for the host serving this project. */
  providerAllowances?: (project: Project) => AiAllowanceSummaryProps | undefined;
  /** Per-viewer storage for each project's chosen sidebar page. */
  storage?: Pick<Storage, 'getItem' | 'setItem'>;
}

/**
 * Projects the left sidebar for the selected project: the Settings and Notifications navigations,
 * or the project sidebar's stats, repository summary, ticket views (with live search counts),
 * commands, and Drive/chat controls. Extracted from the application runtime without behavior
 * changes (HS2-BSSWGV).
 */
export function createSidebarSurface(dependencies: SidebarSurfaceDependencies) {
  const {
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
    project,
    settingsCategory,
    pairingRequestCount,
    projectPermissionHistory,
    projectPendingPermissions,
    projectTicketCounts,
    searchBarActive,
    searchSignature,
    searchScope,
    customViewsFor,
    effectiveDriveSelection,
    commandRunFor,
    commandJobFor,
    commandJobPending,
    commandSchedules,
    commandIcon,
    aiToolLabel,
    liveStates,
    liveClock,
    hostHealth,
  } = dependencies;
  const projectSidebarPages = signal<Partial<Record<string, ProjectSidebarPage>>>({});
  function projectSidebarPage(projectId: string): ProjectSidebarPage {
    const remembered = projectSidebarPages.value[projectId];
    if (remembered) return remembered;
    return parseProjectSidebarPage(readStoredProjectSidebarPage(dependencies.storage, projectId));
  }
  function selectProjectSidebarPage(page: string) {
    const current = project();
    if (!current) return;
    const next = parseProjectSidebarPage(page);
    projectSidebarPages.value = { ...projectSidebarPages.peek(), [current.id]: next };
    try {
      dependencies.storage?.setItem(projectSidebarPageStorageKey(current.id), next);
    } catch {
      // Storage can be unavailable; the controlled page still changes for this session.
    }
  }
  /**
   * HS2-99S0ME: where Drive goes with no provider override, from the project's launch availability
   * (HS2-NAR3Y0's event-driven reader), and why it is not the default. `undefined` with an override
   * (the person's pick never falls back) or before the first reading, so the default shows.
   */
  function defaultDriveLaunch(projectId: string, defaultTool: string, connections: readonly ToolConnection[]) {
    if (!usesDefaultDrive(driveOverridesByProject.value[projectId])) return undefined;
    const availability = dependencies.driveLaunchAvailability?.(projectId);
    if (!availability?.reading) return undefined;
    const choice = defaultDriveChoice(availability.reading, defaultTool, connections, availability.now),
      note = choice.allLimited
        ? 'Every AI tool looks limited; Drive may stop at its limit.'
        : skippedProvidersSentence(choice.passedOver, aiToolLabel, availability.now);
    return { step: choice.step, ...(note === undefined ? {} : { note }) };
  }
  /** The Live section's props, or `undefined` while it has nothing to show (HS2-F788GW). */
  function liveSection(current: Project) {
    const summary = liveStates
        ? projectLiveSummary(liveStates.forProject(current.id), liveClock?.value ?? Date.now())
        : undefined,
      callouts = hostCallouts(hostHealth?.(current.id)),
      host = dependencies.hostGauges?.(current);
    if (!summary && !callouts.length && !host) return undefined;
    return {
      summary,
      callouts,
      host,
      hostIsRemote: isRemoteProjectId(current.id),
    };
  }
  function sidebarSurfaceProps(statsSelected = false): SidebarSurfaceProps {
    const current = project()!;
    if (!statsSelected && viewMode.value === 'settings')
      return {
        kind: 'settings',
        selected: settingsCategory(),
        orchestration: dependencies.settingsOrchestration?.() ?? false,
        pairingRequests: pairingRequestCount?.() ?? 0,
      };
    if (!statsSelected && viewMode.value === 'notifications') {
      const history = projectPermissionHistory(current.id),
        notices = clientNotifications.items(current.id),
        now = Date.now();
      return {
        kind: 'notifications',
        selected: notificationView.value,
        counts: {
          pending: projectPendingPermissions(current.id).length + notices.filter((item) => !item.acknowledged).length,
          day:
            history.filter((item) => item.resolvedAt >= now - 24 * 60 * 60 * 1000).length +
            notices.filter((item) => item.created_at_ms >= now - 24 * 60 * 60 * 1000).length,
          week: history.length + notices.filter((item) => item.created_at_ms >= now - 7 * 24 * 60 * 60 * 1000).length,
        },
        paused: notificationsPaused.value,
      };
    }
    const counts = projectTicketCounts(current.id),
      countsPartial = partialSourcesByProject.value[current.id] ?? false,
      searchCounts = sidebarSearchCounts.value,
      searchActive =
        searchBarActive() && searchCounts?.projectId === current.id && searchCounts.signature === searchSignature(),
      // Only the views the search actually covers carry a search-relative count: searching Trash
      // counts Trash alone, and every other row keeps its ordinary total (HS2-S6TXSW).
      searchScopeViews = new Set(
        ticketSearchCountViews(
          customViewsFor(current.id).map((view) => view.id),
          searchScope(),
        ),
      ),
      searchView = (id: TicketView, fallback?: number) => {
        const searched = searchActive && searchScopeViews.has(id);
        return {
          count: searched ? searchCounts.values[id] : fallback,
          countLoading: searched && searchCounts.pending.includes(id),
          searchCount: searched && !searchCounts.pending.includes(id) && searchCounts.values[id] !== undefined,
          countPartial: !searched && countsPartial,
        };
      },
      repo = repository.value,
      completionTrend = counts.completion_trend ?? ticketCompletionTrend(tickets.value),
      views = [
        { id: 'all', label: 'Queue', ...searchView('all', counts.queued), icon: 'all' as const },
        { id: 'backlog', label: 'Backlog', ...searchView('backlog', counts.backlog), icon: 'backlog' as const },
        { id: 'archive', label: 'Archive', ...searchView('archive', counts.archive), icon: 'archive' as const },
        ...((counts.trash ?? 0) > 0 || selectedView.value === 'trash'
          ? [
              {
                id: 'trash' as const,
                label: 'Trash',
                ...searchView('trash', counts.trash ?? 0),
                icon: 'trash' as const,
              },
            ]
          : []),
        ...customViewsFor(current.id).map((view) => {
          const id = customTicketViewId(view.id);
          return { id, label: view.name, ...searchView(id), icon: 'custom' as const, manageable: true };
        }),
        ...(corruptTickets.value.length
          ? [
              {
                id: 'errors',
                label: 'Ticket errors',
                count: corruptTickets.value.length,
                attention: true,
                icon: 'errors' as const,
              },
            ]
          : []),
      ],
      selection = effectiveDriveSelection(current.id),
      defaultTool = selection.tool,
      connections = projectConnections(driveConnectionsByProject.value[current.id] ?? [], current),
      launch = defaultDriveLaunch(current.id, defaultTool, connections),
      // HS2-99S0ME: with no override, the button names the provider the default walk will use.
      tool = launch?.step.tool ?? defaultTool,
      target: ProjectDriveTarget =
        tool === defaultTool || !launch
          ? projectDriveTarget(connections, current.id, tool)
          : launch.step.kind === 'session'
            ? { kind: 'session', connection: launch.step.connection }
            : { kind: 'drive', connection: projectDriveConnection(connections, current.id, tool) },
      terminal =
        target.kind === 'session'
          ? terminalGroups.value
              .find((group) => group.projectId === current.id)
              ?.sessions.find((session) => session.id === target.connection.id)
          : undefined,
      driveDestination =
        target.kind === 'session'
          ? `${terminal?.title ?? `${aiToolLabel(tool)} session`} (${target.connection.id.length <= 12 ? target.connection.id : target.connection.id.slice(-6)})`
          : target.connection
            ? `Existing ${aiToolLabel(tool)} Drive chat`
            : `New ${aiToolLabel(tool)} Drive chat`,
      drive = projectDriveControlState(connections, current.id, drivePendingByProject.value[current.id] ?? false, tool);
    return {
      kind: 'project',
      sidebar: {
        completedToday: counts.completed_today,
        inProgress: counts.started,
        completionTrend,
        branch: repo?.branch ?? 'No git branch',
        unpushed: repo?.ahead ?? 0,
        behind: repo?.behind ?? 0,
        uncommitted: (repo?.staged ?? 0) + (repo?.unstaged ?? 0) + (repo?.untracked ?? 0),
        conflicted: repo?.conflicted ?? 0,
        repositoryError: Boolean(repositoryError.value),
        views,
        selectedViewId: statsSelected ? '' : searchScope(),
        dropTargetViewId: views.find((view) => isTicketDropTarget(viewTicketDropKey(view.id)))?.id,
        statsSelected,
        commandGroupLabel: 'Project commands',
        commands: sidebarCommandDefinitions(commandDefinitions.value, commandSchedules?.(current.id) ?? []).map(
          (command) => {
            const jobBacked = commandJobKey(command) !== undefined;
            const latest = jobBacked ? undefined : commandRunFor(command.id);
            const feedback = jobBacked
              ? {
                  ...commandJobFeedback(commandJobFor(current.id, command), Date.now()),
                  pending: commandJobPending(current.id, command.id),
                }
              : {
                  running: latest?.state === 'running',
                  lastRun: latest
                    ? `${latest.state}${latest.exit_code === undefined ? '' : ` (exit ${latest.exit_code})`}`
                    : undefined,
                };
            return {
              id: command.id,
              label: command.title,
              color: command.color ?? 'transparent',
              icon: commandIcon(command),
              kind: command.kind,
              group: command.group,
              ...(command.kind === 'ai' ? { actionLabel: commandClickActionLabel(command.action) } : {}),
              ...(jobBacked ? { jobBacked } : {}),
              ...feedback,
            };
          },
        ),
        commandGroupExpanded: commandGroupExpanded.value,
        collapsedCommandGroups: commandGroupsCollapsed.value[current.id],
        driveRunning: drive.running,
        driveTool: defaultTool,
        driveToolLabel: aiToolLabel(defaultTool),
        ...(tool === defaultTool ? {} : { driveLaunchToolLabel: aiToolLabel(tool) }),
        ...(launch?.note === undefined ? {} : { driveLaunchNote: launch.note }),
        driveDestination,
        driveDisabled: drive.disabled,
        driveDisabledReason: drive.disabledReason,
        driveOptionsOpen: driveOptionsOpen.value,
        driveOptionsAnchor: driveOptionsAnchor.value,
        driveTools: aiTools.value,
        driveToolsLoading: aiSettingsLoading.value,
        driveToolsError: aiSettingsMessage.value,
        driveSelection: driveOverridesByProject.value[current.id] ?? {},
        driveDefaultSelection: aiDefaults.value,
        conversationOpen:
          conversationOpen.value &&
          conversationConnectionId.value === projectChatConnectionId(current.id, aiDefaults.value.tool),
        conversationDisabled: drivePendingByProject.value[current.id],
        conversationUnread: projectConversationUnread(current.id),
        openCount: counts.open,
        upNextCount: counts.up_next,
        activeCount: counts.active,
        countsPartial,
        collapseControl: true,
        live: liveSection(current),
        allowances: dependencies.providerAllowances?.(current),
        page: projectSidebarPage(current.id),
      },
    };
  }
  return { sidebarSurfaceProps, projectSidebarPages, selectProjectSidebarPage };
}

function readStoredProjectSidebarPage(storage: Pick<Storage, 'getItem'> | undefined, projectId: string): string | null {
  try {
    return storage?.getItem(projectSidebarPageStorageKey(projectId)) ?? null;
  } catch {
    return null;
  }
}
