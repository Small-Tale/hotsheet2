import type { Signal } from 'kerfjs';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import { type CheckoutTicketCounts, type CorruptTicket, type TicketRow as WireTicketRow } from '../api';
import { boardColumnHasMore, type BoardColumnPage, boardColumnStatus, isPerColumnBoardView } from '../board-pagination';
import type { createClientNotifications } from '../client-notifications';
import type { CorruptTicketRecoveryState } from '../components/corrupt-ticket-row';
import type { JobsListProps } from '../components/jobs-list';
import { type NotificationView, notificationViewTitle } from '../components/notification-navigation';
import type { OrchestrationTimelineViewProps } from '../components/orchestration-timeline-view';
import type { ProviderQueuePreviewProps } from '../components/provider-queue-preview';
import { type TicketEmptyStateProps } from '../components/ticket-empty-state';
import { TicketPageMore } from '../components/ticket-page-more';
import { type TicketRowProps } from '../components/ticket-row';
import type { WorkerColumnsProps } from '../components/worker-columns';
import { type WorkspaceSurfaceProps } from '../components/workspace-composition-surfaces';
import {
  type WorkspaceSort,
  type WorkspaceSortDirection,
  type WorkspaceViewMode,
} from '../components/workspace-header';
import { type InlineSearchToken, orderedSearchText } from '../inline-search';
import { type Project } from '../interactions/types';
import {
  effectiveMilestoneFocus,
  focusedMilestoneLanes,
  type FocusMilestones,
  isMilestoneFocusView,
  matchesMilestoneFocus,
  type MilestoneFocus,
  milestoneFocusChoices,
  milestoneLanes,
  OTHER_MILESTONES_LANE_ID,
} from '../milestone-focus';
import type { PermissionHistoryItem, PermissionItem } from '../permission-notifications';
import { BOARD_COLUMN_PAGE_SIZE } from '../project-ticket-refresh';
import { entryOf } from '../record-entry';
import type { SystemJobColumn } from '../system-jobs';
import { ticketBoardGroups, ticketBoardGroupTotal } from '../ticket-board-layout';
import { columnTicketDropKey, isTicketDropTarget } from '../ticket-drop-target';
import { customTicketViewKey, type TicketScope, type TicketView } from '../ticket-views';
import type { WorkerCoverageSource, WorkerSourceError, WorkerTicketDetails, WorkerView } from '../worker-view-model';
import type { TicketGroupsController } from './ticket-groups';

/** Live application bindings createWorkspaceSurface reads (HS2-K0VC2C). */
/**
 * HS2-49RW6Q: the workspace list or board's keyed-row collection key. The terminal rail uses its own
 * (`terminal-rail`), so both can show the same tickets in one render.
 */
const WORKSPACE_LIST_KEY = 'workspace';

export interface WorkspaceSurfaceDependencies {
  boardColumnLoading: Signal<Record<string, boolean>>;
  boardColumnPages: Signal<Record<string, BoardColumnPage>>;
  continueProgressiveTicketRendering: (total: number) => void;
  corruptRecovery: Signal<Record<string, CorruptTicketRecoveryState>>;
  corruptTickets: Signal<CorruptTicket[]>;
  error: Signal<string>;
  hideVerifiedColumn: () => boolean;
  loading: Signal<boolean>;
  notificationView: Signal<NotificationView>;
  /** HS2-DBQSWB: the pending request Show Request opened, by its key; it takes focus in Pending. */
  targetedPermission: Signal<string | undefined>;
  clientNotifications: ReturnType<typeof createClientNotifications>;
  partialSourcesByProject: Signal<Record<string, boolean>>;
  project: () => Project | undefined;
  projectPendingPermissions: (projectId?: string) => PermissionItem[];
  projectPermissionHistory: (projectId?: string) => PermissionHistoryItem[];
  renderedTicketLimit: Signal<number>;
  row: (ticket: WireTicketRow) => TicketRowProps;
  /** Group collapse and drop-target state for the rendered collections (HS2-WZ3JGZ). */
  ticketGroups: Pick<TicketGroupsController, 'collectionProps'>;
  searchMatchKeys: Signal<Set<string> | undefined>;
  searchQuery: Signal<string>;
  searchTokens: Signal<InlineSearchToken[]>;
  selectedCorruptKey: Signal<string | undefined>;
  selectedProjectId: Signal<string>;
  selectedView: Signal<TicketView>;
  settingsWorkspace: (current: Project) => SafeHtml;
  ticketCollectionState: Signal<{ projectId: string; view: TicketView; status: 'loading' | 'error' } | undefined>;
  ticketCountsByProject: Signal<Record<string, CheckoutTicketCounts>>;
  ticketNextCursor: Signal<string | undefined>;
  ticketPageLoading: Signal<boolean>;
  tickets: Signal<WireTicketRow[]>;
  ticketViewTitle: (view: TicketScope) => string;
  viewMode: Signal<WorkspaceViewMode>;
  viewportMobile: Signal<boolean>;
  visibleTickets: () => WireTicketRow[];
  workspaceSearchActive: () => boolean;
  workerViews: Signal<Record<string, WorkerView>>;
  workerFocusMilestones?: () => WorkerColumnsProps['focusMilestones'];
  workerDetails: Signal<WorkerTicketDetails>;
  /** The Workers view's sort, which orders tickets inside each worker group (HS2-YCYXQ3). */
  workerSort: () => { sort: WorkspaceSort; sortDirection: WorkspaceSortDirection };
  workerErrors: Signal<Record<string, WorkerSourceError>>;
  /** HS2-7WE7CQ: the project's ticket sources for Workers coverage; undefined while not loaded. */
  workerSources: Signal<WorkerCoverageSource[] | undefined>;
  workerLoading: Signal<boolean>;
  /** HS2-CPBSG9: the current project's Workers view shows past workers. */
  workerShowPast: () => boolean;
  providerQueue?: () => ProviderQueuePreviewProps | undefined;
  selectedTicketQualifiedId: () => string | undefined;
  /** The search's scope: the selected view, or All Tickets (HS2-4J6764). */
  searchScope: () => TicketScope;
  /** HS2-J89JC7: the Orchestration view's timeline, selection and planner availability. */
  orchestrationView: () => OrchestrationTimelineViewProps;
  /**
   * HS2-HC6CVE: the milestones the selected project shows in `scope` (the default set plus eligible
   * pins, HS2-P7VXRC) in lane order, the eligible pins among them, and the focus `scope` remembers.
   */
  milestoneFocus?: (scope: TicketScope) => FocusMilestones & { focus?: MilestoneFocus };
  /** HS2-ZRP82Y: the lane a phone's paged board turns to after the person's own lane move. */
  pagedBoardStart?: () => string | undefined;
  jobs?: () => JobsListProps | undefined;
  systemJobs?: () => readonly SystemJobColumn[];
}

/**
 * Projects the main workspace pane: the ticket list/board, settings, notifications, and empty
 * states. Extracted from the application runtime without behavior changes (HS2-K0VC2C).
 */
export function createWorkspaceSurface(dependencies: WorkspaceSurfaceDependencies) {
  const {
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
    ticketGroups,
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
    workerDetails,
    workerSort,
    workerErrors,
    workerSources,
    workerLoading,
    workerShowPast,
    providerQueue,
    selectedTicketQualifiedId,
    searchScope,
    orchestrationView,
  } = dependencies;
  // HS2-N7T4HV: while a refined Workers search waits for its answer the columns keep the previous
  // matches rather than flashing every ticket back; the first search shows every ticket until then.
  let workerSearchMatches: ReadonlySet<string> | undefined;
  /** A paged board opens on the lane the person's own move took the focused row to (HS2-ZRP82Y). */
  function pagedStart(layout: 'paged' | 'grid'): { column: string } | undefined {
    const column = layout === 'paged' ? dependencies.pagedBoardStart?.() : undefined;
    return column ? { column } : undefined;
  }

  function workerColumnMatches(): ReadonlySet<string> | undefined {
    if (!workspaceSearchActive()) return (workerSearchMatches = undefined);
    return (workerSearchMatches = searchMatchKeys.value ?? workerSearchMatches);
  }
  function workspaceEmptyState(): TicketEmptyStateProps | undefined {
    if (loading.value) return { kind: 'loading' };
    const query = orderedSearchText(searchQuery.value, searchTokens.value, () => true);
    if (query) return { kind: searchMatchKeys.value === undefined ? 'searching' : 'search', query };
    // HS2-79CFD9: a custom view's tickets arrive through its own query, whose matches are unknown
    // until that search answers; until then it is loading, not empty.
    if (customTicketViewKey(selectedView.value) && searchMatchKeys.value === undefined)
      return { kind: 'view-loading', viewLabel: ticketViewTitle(selectedView.value) };
    const collection = ticketCollectionState.value;
    if (collection?.projectId === selectedProjectId.value && collection.view === selectedView.value)
      return {
        kind: collection.status === 'loading' ? 'view-loading' : 'view-error',
        viewLabel: ticketViewTitle(selectedView.value),
      };
    if (tickets.value.length === 0 && corruptTickets.value.length === 0) return { kind: 'project' };
    return { kind: 'view', viewLabel: ticketViewTitle(searchScope()) };
  }
  function workspaceSurfaceProps(): WorkspaceSurfaceProps {
    const waitingForBoardPages =
        viewMode.value === 'board' &&
        isPerColumnBoardView(selectedView.value, workspaceSearchActive()) &&
        Object.keys(boardColumnPages.value).length === 0 &&
        tickets.value.length === 0,
      shown = waitingForBoardPages ? [] : visibleTickets(),
      current = project(),
      emptyState: TicketEmptyStateProps | undefined = loading.value
        ? { kind: 'loading' }
        : waitingForBoardPages
          ? { kind: error.value ? 'view-error' : 'view-loading', viewLabel: ticketViewTitle(selectedView.value) }
          : workspaceEmptyState(),
      collectionLoading = emptyState?.kind === 'view-loading',
      hasMore = Boolean(ticketNextCursor.value) && !collectionLoading,
      more = hasMore ? <TicketPageMore loading={ticketPageLoading.value} /> : undefined;
    switch (viewMode.value) {
      case 'notifications': {
        const history = projectPermissionHistory(),
          cutoff = Date.now() - 24 * 60 * 60 * 1000,
          weekCutoff = Date.now() - 7 * 24 * 60 * 60 * 1000,
          view = notificationView.value,
          notices = current ? clientNotifications.items(current.id) : [];
        return {
          kind: 'notifications',
          notifications: {
            title: notificationViewTitle(view),
            pending: view === 'pending' ? projectPendingPermissions() : [],
            targeted: view === 'pending' ? targetedPermission.value : undefined,
            history:
              view === 'day' ? history.filter((item) => item.resolvedAt >= cutoff) : view === 'week' ? history : [],
            notices:
              view === 'pending'
                ? notices.filter((item) => !item.acknowledged)
                : notices.filter((item) => item.created_at_ms >= (view === 'day' ? cutoff : weekCutoff)),
          },
        };
      }
      case 'settings':
        if (current) return { kind: 'settings', content: settingsWorkspace(current) };
        break;
      case 'workers':
        return {
          kind: 'workers',
          workers: {
            views: Object.values(workerViews.value),
            focusMilestones: dependencies.workerFocusMilestones?.(),
            details: workerDetails.value,
            ...workerSort(),
            searchMatches: workerColumnMatches(),
            ticketRow: row,
            selectedQualifiedId: selectedTicketQualifiedId(),
            loading: workerLoading.value,
            showPast: workerShowPast(),
            sourceErrors: Object.values(workerErrors.value),
            sources: workerSources.value,
            layout: viewportMobile.value ? 'paged' : 'grid',
            providerQueue: providerQueue?.(),
            systems: dependencies.systemJobs?.(),
          },
        };
      case 'orchestration':
        return { kind: 'orchestration', orchestration: orchestrationView() };
      case 'board':
      case 'list':
        break;
      default:
        return viewMode.value satisfies never;
    }
    if (selectedView.value === 'errors')
      return {
        kind: 'errors',
        list: {
          tickets: [],
          corruptTickets: corruptTickets.value,
          corruptRecovery: corruptRecovery.value,
          selectedCorruptKey: selectedCorruptKey.value,
          label: 'Tickets with parsing errors',
          emptyState,
        },
      };
    continueProgressiveTicketRendering(shown.length);
    if (viewMode.value === 'board') {
      const counts =
          workspaceSearchActive() || collectionLoading
            ? undefined
            : ticketCountsByProject.value[selectedProjectId.value],
        hideVerified = hideVerifiedColumn(),
        scope = searchScope(),
        groups = ticketBoardGroups(shown, scope, hideVerified),
        // HS2-HC6CVE, HS2-FTX6RC: a ticket view's focus strip narrows every column to the chosen
        // milestones: the default set plus pins (HS2-P7VXRC). Pagination still follows each column's
        // whole status page, so Load more stays truthful.
        focusState = isMilestoneFocusView(scope) ? dependencies.milestoneFocus?.(scope) : undefined,
        milestones: FocusMilestones = { shown: focusState?.shown ?? [], pinned: focusState?.pinned ?? [] },
        focus = effectiveMilestoneFocus(focusState?.focus, milestones),
        focused = focus !== 'all',
        focusStrip =
          current && milestones.shown.length && isMilestoneFocusView(scope)
            ? { projectId: current.id, view: scope, value: focus, choices: milestoneFocusChoices(milestones) }
            : undefined;
      // Per-column pagination (HS2-8NBGBX): each status column gets its own continuation from its own
      // cursor/loaded count, so a short column can load more independently of a long one. Single-column
      // views (backlog/archive/trash) and search keep the global cursor pinned to their one column.
      const perColumn = isPerColumnBoardView(scope, workspaceSearchActive()),
        lastShown = shown.at(-1),
        globalColumnId = perColumn
          ? undefined
          : (groups.find((group) => group.tickets.some((ticket) => ticket.id === lastShown?.id))?.id ??
            [...groups].reverse().find((group) => group.tickets.length)?.id ??
            groups[0]?.id);
      const columns = groups.map((group) => {
        const total = ticketBoardGroupTotal(group.id, group.tickets.length, scope, counts, hideVerified),
          status = boardColumnStatus(group.id),
          visible = entryOf(boardColumnPages.value, group.id)?.visible ?? BOARD_COLUMN_PAGE_SIZE,
          hasCachedRows = group.tickets.length > visible;
        const continuation =
          perColumn && status
            ? hasCachedRows ||
              (counts && boardColumnHasMore(total, group.tickets.length, boardColumnPages.value[group.id]))
              ? { loading: entryOf(boardColumnLoading.value, group.id) ?? false }
              : undefined
            : !collectionLoading && hasMore && globalColumnId === group.id
              ? { loading: ticketPageLoading.value }
              : undefined;
        const members = focused
          ? group.tickets.filter((ticket) => matchesMilestoneFocus(ticket, focus, milestones))
          : group.tickets;
        return {
          ...group,
          jobs: group.id === 'started' ? dependencies.jobs?.() : undefined,
          // A focused column counts its loaded matches, at least that many while the status has more.
          totalCount: focused ? members.length : total,
          countPartial:
            (partialSourcesByProject.value[selectedProjectId.value] ?? false) ||
            (focused && (continuation !== undefined || total > group.tickets.length)),
          tickets: members.slice(0, Math.min(renderedTicketLimit.value, perColumn ? visible : Infinity)).map(row),
          continuation,
          ...ticketGroups.collectionProps(group.id),
          dropTarget: isTicketDropTarget(columnTicketDropKey(group.id)),
        };
      });
      // Phones page through one snapped column at a time instead of shrinking the grid (HS2-ZYJMDP).
      const layout = viewportMobile.value ? 'paged' : 'grid';
      return {
        kind: 'board',
        board: {
          columns,
          label: 'Project board',
          emptyState,
          layout,
          start: pagedStart(layout),
          focus: focusStrip,
          listKey: WORKSPACE_LIST_KEY,
        },
      };
    }
    // HS2-HC6CVE, HS2-FTX6RC: with a shown milestone (the default set or a pin, HS2-P7VXRC), every
    // ticket view in List View shows one lane per shown milestone, then Other Milestones, under the
    // view's focus strip: a choice keeps only its lanes, and Other Milestones shows under All. The
    // list's one cursor continues in the lane holding the last loaded ticket, as single-collection
    // boards do, or in the last lane the focus keeps.
    const scope = searchScope(),
      focusState = isMilestoneFocusView(scope) ? dependencies.milestoneFocus?.(scope) : undefined,
      milestones: FocusMilestones = { shown: focusState?.shown ?? [], pinned: focusState?.pinned ?? [] },
      focus = effectiveMilestoneFocus(focusState?.focus, milestones),
      lanes = focusedMilestoneLanes(milestoneLanes(shown, milestones.shown), focus, milestones);
    if (lanes.length) {
      const lastShown = shown.at(-1),
        continuationLane = hasMore
          ? (lanes.find((lane) => lane.tickets.some((ticket) => ticket.id === lastShown?.id)) ?? lanes.at(-1))?.id
          : undefined,
        partial = (partialSourcesByProject.value[selectedProjectId.value] ?? false) || hasMore,
        columns = lanes.map((lane) => ({
          id: lane.id,
          title: lane.title,
          // Running jobs belong to no milestone, so they stay with the tickets outside every milestone lane.
          jobs: lane.id === OTHER_MILESTONES_LANE_ID ? dependencies.jobs?.() : undefined,
          totalCount: lane.tickets.length,
          countPartial: partial,
          tickets: lane.tickets.slice(0, renderedTicketLimit.value).map(row),
          continuation: lane.id === continuationLane ? { loading: ticketPageLoading.value } : undefined,
          ...ticketGroups.collectionProps(lane.id),
          // A lane is not a status: dropping a ticket on it changes nothing.
          droppable: false,
        }));
      return {
        kind: 'board',
        board: {
          columns,
          label: 'Milestone lanes',
          emptyState,
          layout: viewportMobile.value ? 'paged' : 'grid',
          start: pagedStart(viewportMobile.value ? 'paged' : 'grid'),
          focus:
            current && isMilestoneFocusView(scope)
              ? { projectId: current.id, view: scope, value: focus, choices: milestoneFocusChoices(milestones) }
              : undefined,
          listKey: WORKSPACE_LIST_KEY,
        },
      };
    }
    return {
      kind: 'list',
      list: {
        jobs: dependencies.jobs?.(),
        tickets: shown.slice(0, renderedTicketLimit.value).map(row),
        totalCount: shown.length,
        label: 'Project Tickets',
        emptyState,
        ...ticketGroups.collectionProps('list'),
        listKey: WORKSPACE_LIST_KEY,
      },
      more,
    };
  }
  return { workspaceEmptyState, workspaceSurfaceProps };
}
