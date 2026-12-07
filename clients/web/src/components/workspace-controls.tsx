import './workspace-header.css';

import { Button } from '@kerfjs/ui/button';
import { foregroundColorVar, px } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import type { SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { SegmentedControl, type SegmentedControlChoice } from '@kerfjs/ui/segmented-control';
import { Select, type SelectChoice } from '@kerfjs/ui/select';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import type { IconNode } from 'lucide';
import {
  ArrowDownAZ,
  ArrowDownWideNarrow,
  ArrowUpAZ,
  ArrowUpNarrowWide,
  Bell,
  ClockArrowDown,
  ClockArrowUp,
  Columns3,
  FolderPlus,
  List,
  ListSortAscending,
  ListSortDescending,
  MoreHorizontal,
  Plus,
  RefreshCw,
  Search,
  Settings,
  Star,
  Trash2,
  UsersRound,
  WandSparkles,
  Workflow,
} from 'lucide';

import { viewModeShown } from '../feature-areas';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { TICKET_GROUP_SETTINGS_ACTIONS } from '../interaction-attrs/ticket-groups';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { type WorkersLive, workersLiveTitle } from '../project-live-summary';
import { createTicketSearchModel } from '../ticket-search-model';
import { QuickTicketLauncher } from './quick-ticket-composer';
import { pairingRequestsLabel } from './settings-navigation';
import { TicketSearchField } from './ticket-search-field';

export type WorkspaceViewMode =
  'list' | 'board' | 'workers' | 'orchestration' | 'notifications' | 'settings' | 'milestones';
export type WorkspaceControlsPresentation = 'toolbar' | 'rail';
export type WorkspaceSort = 'updated' | 'priority' | 'title' | 'status';
export type WorkspaceSortDirection = 'ascending' | 'descending';
export type WorkspaceUpNextState = 'none' | 'mixed' | 'all';

export function workspaceUpNextState(values: readonly boolean[]): WorkspaceUpNextState {
  return values.some(Boolean) ? (values.every(Boolean) ? 'all' : 'mixed') : 'none';
}

function workspaceUpNextDetails(state: WorkspaceUpNextState): string {
  switch (state) {
    case 'none':
      return 'None';
    case 'mixed':
      return 'Some';
    case 'all':
      return 'All';
    default:
      return state satisfies never;
  }
}

function WorkspaceUpNextIcon({ state }: { state: WorkspaceUpNextState }) {
  // One glyph with a fill level (HS2-YVH2JT): every state draws the same outline in the control's
  // text color, and a starred selection adds the Up Next yellow inside it, whole or left half.
  return (
    <span class="workspace-header__up-next-icon" data-up-next-state={state} aria-hidden="true">
      {state !== 'none' && (
        <span class="workspace-header__up-next-fill" data-fill={state === 'mixed' ? 'half' : 'full'}>
          <LucideIcon
            icon={Star}
            name="star"
            appearance="solid"
            color={foregroundColorVar('--hs-ticket-state-up-next')}
          />
        </span>
      )}
      <span class="workspace-header__up-next-outline">
        {/* The toolbar's unselected control color, so a pressed (all-starred) button's selected text
            color cannot tint the outline away from the empty state's gray. */}
        <LucideIcon
          icon={Star}
          name="star"
          appearance="outline"
          color={foregroundColorVar('--kui-toolbar-control-color')}
        />
      </span>
    </span>
  );
}

let inertSearchModel: SearchFieldModel | undefined;
/** An empty, tag-less model for previews that render the controls without the app's search state. */
function previewSearchModel(): SearchFieldModel {
  inertSearchModel ??= createTicketSearchModel({ tags: () => [] });
  return inertSearchModel;
}

export interface WorkspaceHeaderProps {
  projectName: string;
  mode: WorkspaceViewMode;
  presentation?: WorkspaceControlsPresentation;
  searchOpen?: boolean;
  /** Guidance search replaces ticket search only in Project guidance (HS2-6ZA2RN). */
  guidanceSearch?: boolean;
  /** Show the guidance recommendations action in Project Guidance (HS2-WEKNRD). */
  guidanceRecommendations?: boolean;
  /**
   * The Kerf-managed workspace search model the TicketSearchField renders (HS2-5JXBQY). The app
   * always passes its own; a standalone preview without one renders an inert, tag-less model.
   */
  searchModel?: SearchFieldModel;
  searchHelpOpen?: boolean;
  sort?: WorkspaceSort;
  sortDirection?: WorkspaceSortDirection;
  controlsVisible?: boolean;
  notificationCount?: number;
  /** Pairing requests waiting for this host's approval, counted on the Settings choice (HS2-BZHMEV). */
  settingsCount?: number;
  /**
   * Live AI workers for the Workers view choice's accessible name and title (HS2-6B9S7P); the
   * visible count badge waits on Kerf KF-170258.
   */
  workers?: WorkersLive;
  /** HS2-J89JC7: the project is an orchestration project, so the switcher offers Orchestration after Workers. */
  orchestration?: boolean;
  selectedTicketCount?: number;
  selectedTicketsUpNext?: WorkspaceUpNextState;
  selectedTicketsUpNextEligible?: boolean;
  /**
   * Why the selected tickets' providers cannot change Up Next (HS2-Y32T8A): the toggle and its overflow
   * entry stay mounted, disabled, with this reason as their explanation.
   */
  selectedTicketsUpNextDisabledReason?: string;
  selectedTicketsMutable?: boolean;
  /**
   * The selected project is not ready (HS2-H0QGK7): every control stays in place but is disabled, and
   * this reason is its tooltip.
   */
  unavailableReason?: string;
}

/** The project name as Toolbar leading text; it hides at the narrowest toolbar widths. */
export function WorkspaceIdentity({
  projectName,
  id,
  headingLevel,
}: {
  projectName: string;
  id?: string;
  headingLevel?: 1 | 2 | 3 | 4 | 5 | 6;
}) {
  return (
    <ToolbarText
      className="workspace-header__identity"
      hideBelow={px(224)}
      text={projectName}
      id={id}
      size="large"
      headingLevel={headingLevel}
    />
  );
}

/** The current ticket view's primary action: create a ticket, or empty the trash in the Trash view. It is
 * data so each placement renders it as literal zone JSX that Kerf's composition rule can check
 * (HS2-PNCDAE). */
export type TicketViewActionSpec =
  | {
      kind: 'new-ticket';
      attachmentsEnabled?: boolean;
      label?: string;
      size?: 'default' | 'compact';
      /** A dragged ticket is over the launcher (HS2-G8EK08). */
      dropTarget?: boolean;
      /** The selected project is not ready: the launcher stays, disabled with this tooltip (HS2-H0QGK7). */
      disabledReason?: string;
    }
  | { kind: 'empty-trash' }
  /** Settings → Ticket sources: open the add-source dialog (HS2-G9J35B). */
  | { kind: 'add-data-source' }
  /** Settings → Ticket groups: name a new, empty group (HS2-GXKX1Q). */
  | { kind: 'new-group' }
  | { kind: 'new-milestone'; size?: 'default' | 'compact' }
  /** Settings › Automation: add a rule (HS2-Q60S9A); `compact` shortens the label to "Rule…". */
  | { kind: 'new-automation-rule'; size?: 'default' | 'compact' }
  /** Settings → Commands: add a command group, then add a command (HS2-YKB7HS). `compact` (the
   * narrow page header) uses small pills with shorter "Group…" and "Command…" labels. `ready: false`
   * disables both until the project's command settings have loaded (HS2-A6K8D5). */
  | { kind: 'command-settings'; size?: 'default' | 'compact'; ready?: boolean };

/** The Trash view's standalone outlined danger action. */
export function EmptyTrashAction() {
  return (
    <Button
      emphasis="secondary"
      tone="danger"
      action={TICKET_SELECTION_ACTIONS.openEmptyTrash.value}
      icon={<LucideIcon icon={Trash2} name="trash-2" />}
    >
      Empty Trash
    </Button>
  );
}

/** Renders a {@link TicketViewActionSpec} with standalone Kerf Buttons (HS2-H2ASWT). Settings pages
 * put their page-level add actions here, like New ticket… in ticket views; a trailing "…" marks an
 * action that opens a dialog or prompt (HS2-G9J35B, HS2-YKB7HS). */
export function TicketViewAction({ action }: { action: TicketViewActionSpec }) {
  switch (action.kind) {
    case 'empty-trash':
      return <EmptyTrashAction />;
    case 'new-ticket':
      return (
        <QuickTicketLauncher
          attachmentsEnabled={action.attachmentsEnabled}
          label={action.label}
          size={action.size}
          dropTarget={action.dropTarget}
          disabledReason={action.disabledReason}
        />
      );
    case 'add-data-source':
      return (
        <Button
          tone="brand"
          shape="pill"
          action={COMMANDS_AND_AI_ACTIONS.openProviderDialog.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          Data Source…
        </Button>
      );
    case 'new-milestone':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={MILESTONE_ACTIONS.create.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Milestone…' : 'New Milestone…'}
        </Button>
      );
    case 'new-automation-rule':
      return (
        <Button
          tone="brand"
          shape="pill"
          size={action.size}
          action={AUTOMATION_ACTIONS.newAutomationRule.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          {action.size === 'compact' ? 'Rule…' : 'New Rule…'}
        </Button>
      );
    case 'new-group':
      return (
        <Button
          tone="brand"
          shape="pill"
          action={TICKET_GROUP_SETTINGS_ACTIONS.newSettingsGroup.value}
          icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        >
          New Group
        </Button>
      );
    case 'command-settings':
      return (
        <Row gap="xs" vAlign="middle">
          <Button
            emphasis="secondary"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title="Add a command group"
            disabled={action.ready === false}
            action={COMMANDS_AND_AI_ACTIONS.addCommandGroup.value}
            icon={<LucideIcon size="s" icon={FolderPlus} name="folder-plus" />}
          >
            {action.size === 'compact' ? 'Group…' : 'Add group…'}
          </Button>
          <Button
            tone="brand"
            shape="pill"
            size={action.size === 'compact' ? 'compact' : 'default'}
            title="Add a custom command"
            disabled={action.ready === false}
            action={COMMANDS_AND_AI_ACTIONS.addCommandSetting.value}
            icon={<LucideIcon size="s" icon={Plus} name="plus" />}
          >
            {action.size === 'compact' ? 'Command…' : 'Add command…'}
          </Button>
        </Row>
      );
    default:
      return action satisfies never;
  }
}

function workspaceModeChoices(
  count: number,
  settingsCount: number,
  presentation: WorkspaceControlsPresentation,
  workers?: WorkersLive,
  orchestration = false,
): ReadonlyArray<SegmentedControlChoice<WorkspaceViewMode>> {
  const modes: ReadonlyArray<{ value: WorkspaceViewMode; label: string; icon: IconNode; iconName: string }> = [
    { value: 'list', label: 'List', icon: List, iconName: 'list' },
    { value: 'board', label: 'Columns', icon: Columns3, iconName: 'columns-3' },
    { value: 'workers', label: 'Workers', icon: UsersRound, iconName: 'users-round' },
    { value: 'orchestration', label: 'Orchestration', icon: Workflow, iconName: 'workflow' },
    { value: 'notifications', label: 'Notifications', icon: Bell, iconName: 'bell' },
    { value: 'settings', label: 'Settings', icon: Settings, iconName: 'settings' },
  ];
  return (
    modes
      // The rail offers list, columns (paged), and notifications; settings stay in the main workspace (HS2-656Q43).
      .filter(({ value }) => presentation !== 'rail' || value !== 'settings')
      // Only an orchestration project has an Orchestration view, and the rail has none (HS2-J89JC7).
      .filter(({ value }) => value !== 'orchestration' || (orchestration && presentation !== 'rail'))
      // A view that belongs to a feature area that is off is not offered (HS2-3GJZGG).
      .filter(({ value }) => viewModeShown(value))
      .map(({ value, label, icon, iconName }) => {
        const badge = value === 'notifications' ? count : value === 'settings' ? settingsCount : 0,
          live = value === 'workers' ? workers : undefined,
          // Settings counts pairing requests waiting for approval (HS2-BZHMEV).
          pending = badge ? (value === 'settings' ? `, ${pairingRequestsLabel(badge)}` : `, ${badge} pending`) : '';
        return {
          value,
          label: `${label} View${pending}${live ? `, ${live.live} live` : ''}`,
          title: live ? workersLiveTitle(live) : `${label} view`,
          content: (
            <span class="view-mode-switcher__content">
              <LucideIcon icon={icon} name={iconName} />
              {badge > 0 && (
                <span class="view-mode-switcher__badge" aria-hidden="true">
                  {badge > 99 ? '99+' : badge}
                </span>
              )}
            </span>
          ),
        };
      })
  );
}

const sortOptions: ReadonlyArray<{ value: WorkspaceSort; label: string }> = [
  { value: 'updated', label: 'Recently Updated' },
  { value: 'priority', label: 'Priority' },
  { value: 'title', label: 'Title' },
  { value: 'status', label: 'Status' },
];

export function defaultWorkspaceSortDirection(sort: WorkspaceSort): WorkspaceSortDirection {
  return sort === 'updated' ? 'descending' : 'ascending';
}

export function nextWorkspaceSort(
  current: WorkspaceSort,
  direction: WorkspaceSortDirection,
  selected: WorkspaceSort,
): { sort: WorkspaceSort; direction: WorkspaceSortDirection } {
  if (selected !== current) return { sort: selected, direction: defaultWorkspaceSortDirection(selected) };
  return { sort: current, direction: direction === 'ascending' ? 'descending' : 'ascending' };
}

export function applyWorkspaceSortDirection(comparison: number, direction: WorkspaceSortDirection): number {
  return direction === 'ascending' ? comparison : -comparison;
}

const sortTriggerIcons: Record<WorkspaceSort, Record<WorkspaceSortDirection, { icon: IconNode; iconName: string }>> = {
  updated: {
    ascending: { icon: ClockArrowUp, iconName: 'clock-arrow-up' },
    descending: { icon: ClockArrowDown, iconName: 'clock-arrow-down' },
  },
  priority: {
    ascending: { icon: ArrowUpNarrowWide, iconName: 'arrow-up-narrow-wide' },
    descending: { icon: ArrowDownWideNarrow, iconName: 'arrow-down-wide-narrow' },
  },
  title: {
    ascending: { icon: ArrowDownAZ, iconName: 'arrow-down-a-z' },
    descending: { icon: ArrowUpAZ, iconName: 'arrow-up-a-z' },
  },
  status: {
    ascending: { icon: ListSortAscending, iconName: 'list-sort-ascending' },
    descending: { icon: ListSortDescending, iconName: 'list-sort-descending' },
  },
};

export function workspaceSortTrigger(sort: WorkspaceSort, direction: WorkspaceSortDirection) {
  return sortTriggerIcons[sort][direction];
}

function WorkspaceOverflowControls({
  mode,
  sortDisabled,
  searchDisabled,
  guidanceSearch,
  guidanceRecommendations,
  ticketActionsDisabled,
  selectedActionsDisabled,
  searchOpen,
  sort,
  sortDirection,
  visibleSortOptions,
  notificationCount,
  settingsCount,
  selectedTicketsUpNext,
  selectedTicketsUpNextEligible,
  selectedTicketsUpNextDisabledReason,
  presentation,
  orchestration,
  unavailableReason,
}: {
  orchestration: boolean;
  unavailableReason?: string;
  mode: WorkspaceViewMode;
  sortDisabled: boolean;
  searchDisabled: boolean;
  guidanceSearch: boolean;
  guidanceRecommendations: boolean;
  ticketActionsDisabled: boolean;
  selectedActionsDisabled: boolean;
  searchOpen: boolean;
  sort: WorkspaceSort;
  sortDirection: WorkspaceSortDirection;
  visibleSortOptions: ReadonlyArray<{ value: WorkspaceSort; label: string }>;
  notificationCount: number;
  settingsCount: number;
  selectedTicketsUpNext: WorkspaceUpNextState;
  selectedTicketsUpNextEligible: boolean;
  selectedTicketsUpNextDisabledReason?: string;
  presentation: WorkspaceControlsPresentation;
}) {
  const modes: ReadonlyArray<{ value: WorkspaceViewMode; label: string; icon: IconNode; iconName: string }> = [
    { value: 'list', label: 'Show List View', icon: List, iconName: 'list' },
    { value: 'board', label: 'Show Columns View', icon: Columns3, iconName: 'columns-3' },
    ...(viewModeShown('workers')
      ? [{ value: 'workers' as const, label: 'Show Workers View', icon: UsersRound, iconName: 'users-round' }]
      : []),
    ...(orchestration && presentation !== 'rail'
      ? [{ value: 'orchestration' as const, label: 'Show Orchestration View', icon: Workflow, iconName: 'workflow' }]
      : []),
    {
      value: 'notifications',
      label: `Show Notifications${notificationCount ? ` (${notificationCount} pending)` : ''}`,
      icon: Bell,
      iconName: 'bell',
    },
    {
      value: 'settings',
      label: `Show Settings${settingsCount ? ` (${pairingRequestsLabel(settingsCount)})` : ''}`,
      icon: Settings,
      iconName: 'settings',
    },
  ];
  const overflowIcon = (icon: IconNode, name: string) => <LucideIcon icon={icon} name={name} />;
  const menu = (
    <PopupMenu
      label="More Workspace Controls"
      icon={<LucideIcon icon={MoreHorizontal} name="ellipsis" />}
      caret={false}
      placement="bottom-end"
      disabled={Boolean(unavailableReason)}
      rootAttributes={{ 'data-workspace-overflow': 'true', 'data-search-field-keep-open': 'true' }}
      items={[
        {
          label: 'Toggle Up Next',
          disabled:
            ticketActionsDisabled || !selectedTicketsUpNextEligible || Boolean(selectedTicketsUpNextDisabledReason),
          disabledReason: selectedTicketsUpNextDisabledReason,
          icon: <WorkspaceUpNextIcon state={selectedTicketsUpNext} />,
          details: <>{workspaceUpNextDetails(selectedTicketsUpNext)}</>,
          attributes: {
            'data-workspace-overflow-kind': 'utility',
            'data-workspace-overflow-action': 'toggle-selected-up-next',
            'data-workspace-overflow-state': selectedTicketsUpNext,
          },
        },
        {
          label: 'Show Selected Ticket Actions…',
          disabled: selectedActionsDisabled,
          icon: overflowIcon(MoreHorizontal, 'ellipsis'),
          attributes: {
            'data-workspace-overflow-kind': 'utility',
            'data-workspace-overflow-action': 'open-selected-ticket-actions',
          },
        },
        { kind: 'divider' },
        ...visibleSortOptions.map((option): PopupMenuItem => {
          const direction = option.value === sort ? sortDirection : defaultWorkspaceSortDirection(option.value),
            icon = workspaceSortTrigger(option.value, direction);
          return {
            label: `Sort by ${option.label}${option.value === sort ? `, ${direction}` : ''}`,
            checked: option.value === sort,
            disabled: sortDisabled,
            icon: overflowIcon(icon.icon, icon.iconName),
            attributes: {
              'data-workspace-overflow-kind': 'sort',
              'data-workspace-overflow-action': 'set-workspace-sort',
              'data-workspace-sort': option.value,
            },
          };
        }),
        { kind: 'divider' },
        {
          label: searchOpen ? 'Focus Search' : guidanceSearch ? 'Search Guidance Rules' : 'Search Tickets',
          disabled: searchDisabled,
          icon: overflowIcon(Search, 'search'),
          attributes: {
            'data-workspace-overflow-kind': 'search',
            'data-workspace-overflow-action': 'open-workspace-search',
          },
        },
        ...(guidanceRecommendations
          ? [
              {
                label: 'Check Guidance Sources…',
                icon: overflowIcon(RefreshCw, 'refresh-cw'),
                attributes: {
                  'data-workspace-overflow-kind': 'utility',
                  'data-workspace-overflow-action': 'open-guidance-updates',
                },
              } satisfies PopupMenuItem,
              {
                label: 'AI Recommendations…',
                icon: overflowIcon(WandSparkles, 'wand-sparkles'),
                attributes: {
                  'data-workspace-overflow-kind': 'utility',
                  'data-workspace-overflow-action': 'open-guidance-recommendations',
                },
              } satisfies PopupMenuItem,
            ]
          : []),
        { kind: 'divider' },
        ...modes
          .filter((option) => presentation !== 'rail' || option.value !== 'settings')
          .map((option): PopupMenuItem => ({
            label: option.label,
            checked: option.value === mode,
            icon: overflowIcon(option.icon, option.iconName),
            attributes: {
              'data-workspace-overflow-kind': 'view',
              'data-workspace-overflow-action': 'set-view-mode',
              'data-view-mode': option.value,
            },
          })),
      ]}
    />
  );
  return (
    // Keep the narrow toolbar's actions reachable while search is expanded (HS2-NZK4KA).
    <ToolbarControlGroup
      className="workspace-header__overflow-group"
      single
      appearance="borderless"
      nestedDropdown
      showBelow={px(presentation === 'rail' ? 0 : 480)}
    >
      {menu}
    </ToolbarControlGroup>
  );
}

/**
 * The workspace controls as Toolbar zone content: view-mode switcher, sort, selection
 * actions, the collapsible ticket search, and the narrow-width overflow menu, each a
 * cataloged ToolbarControlGroup (or the TicketSearchField that renders one). The toolbar
 * groups search and More in an app-owned flex slot; the rail uses the same measured fit. Search
 * sizing remains Kerf-owned (HS2-8FS5BJ, HS2-DAMHD1, HS2-NZK4KA).
 */
export function WorkspaceControls({
  mode,
  guidanceSearch = false,
  guidanceRecommendations = false,
  presentation = 'toolbar',
  searchOpen = false,
  searchModel = previewSearchModel(),
  searchHelpOpen = false,
  sort = 'updated',
  sortDirection = defaultWorkspaceSortDirection(sort),
  notificationCount = 0,
  settingsCount = 0,
  workers,
  orchestration = false,
  selectedTicketCount = 0,
  selectedTicketsUpNext = 'none',
  selectedTicketsUpNextEligible = false,
  selectedTicketsUpNextDisabledReason,
  selectedTicketsMutable = true,
  unavailableReason,
}: Omit<WorkspaceHeaderProps, 'projectName' | 'controlsVisible'>) {
  const unavailable = Boolean(unavailableReason);
  const projectActionsDisabled =
    unavailable ||
    mode === 'settings' ||
    mode === 'notifications' ||
    mode === 'workers' ||
    mode === 'orchestration' ||
    mode === 'milestones';
  // Workers search filters the worker columns' tickets (HS2-N7T4HV).
  const searchDisabled =
    unavailable || (projectActionsDisabled && !guidanceSearch && mode !== 'workers') || mode === 'orchestration';
  const visibleSearchOpen = searchOpen && !searchDisabled;
  // Workers sorts the tickets inside each worker group (HS2-YCYXQ3); its selection actions stay off.
  const sortDisabled = projectActionsDisabled && !(mode === 'workers' && !unavailable);
  const selectedActionsDisabled = projectActionsDisabled || selectedTicketCount === 0;
  const ticketActionsDisabled = selectedActionsDisabled || !selectedTicketsMutable;
  // Columns and Workers have no Status sort: a column is a status, and worker tickets are all Started.
  const visibleSortOptions =
    mode === 'board' || mode === 'workers' ? sortOptions.filter((option) => option.value !== 'status') : sortOptions;
  const sortChoices: ReadonlyArray<SelectChoice<WorkspaceSort>> = visibleSortOptions.map((option) => {
    const choiceIcon = workspaceSortTrigger(
      option.value,
      option.value === sort ? sortDirection : defaultWorkspaceSortDirection(option.value),
    );
    return { ...option, icon: choiceIcon.icon, iconName: choiceIcon.iconName };
  });
  const sortLabel = sortOptions.find((option) => option.value === sort)!.label,
    trigger = workspaceSortTrigger(sort, sortDirection);
  // The rail's groups carry a `--rail` modifier so the header's responsive overflow queries (which
  // fire in any narrow Kerf toolbar) leave them in place; the measured fit yields them instead.
  // Kerf's analyzer classifies only
  // literal class names on its components, so each rail variant is spelled out.
  const rail = presentation === 'rail',
    viewSwitcher = (
      <SegmentedControl
        id="workspace-view-mode"
        label="View mode"
        value={mode}
        choices={workspaceModeChoices(notificationCount, settingsCount, presentation, workers, orchestration)}
        action="set-view-mode"
        appearance="toolbar"
        shape={rail ? 'rounded' : 'pill'}
        layout={rail ? 'equal' : 'content'}
        disabled={unavailable}
      />
    ),
    sortSelect = (
      <Select
        name="workspace-sort"
        ariaLabel={`Sort Tickets: ${sortLabel}, ${sortDirection}`}
        value={sort}
        choices={sortChoices}
        disabled={sortDisabled}
        selectedPresentation="icon-only"
        presentation="toolbar-borderless"
        // A caret-free icon trigger (Kerf beta.62) fills its single pill group like a round action.
        caret={false}
        focusRingOwner="group"
        renderSelected={() => <LucideIcon icon={trigger.icon} name={trigger.iconName} />}
      />
    ),
    utilityButtons = (
      <>
        <button
          type="button"
          disabled={
            ticketActionsDisabled || !selectedTicketsUpNextEligible || Boolean(selectedTicketsUpNextDisabledReason)
          }
          {...TICKET_SELECTION_ACTIONS.toggleSelectedUpNext.attrs}
          aria-label="Toggle Up Next for Selected Tickets"
          aria-pressed={selectedTicketsUpNext === 'mixed' ? 'mixed' : String(selectedTicketsUpNext === 'all')}
          data-selected-chrome="none"
          title={unavailableReason ?? selectedTicketsUpNextDisabledReason ?? 'Toggle Up Next for selected tickets'}
        >
          <WorkspaceUpNextIcon state={selectedTicketsUpNext} />
        </button>
        <button
          type="button"
          disabled={selectedActionsDisabled}
          {...TICKET_SELECTION_ACTIONS.openSelectedTicketActions.attrs}
          aria-label="More Actions for Selected Tickets"
          title={unavailableReason ?? 'More actions for selected tickets'}
        >
          <LucideIcon icon={MoreHorizontal} name="ellipsis" />
        </button>
      </>
    );
  // Milestones keeps the navigation controls. The ticket-only search, sorting
  // and selection controls have no target in this workspace.
  if (mode === 'milestones')
    return (
      <ToolbarControlGroup className="view-mode-switcher" shape="pill">
        {viewSwitcher}
      </ToolbarControlGroup>
    );

  // Both toolbars give search and More one app-owned flex slot; other groups yield as needed.
  const searchField = (
    <TicketSearchField
      id={guidanceSearch ? 'guidance-search' : 'workspace-search'}
      label={guidanceSearch ? 'Search guidance rules' : 'Search tickets'}
      model={searchModel}
      placeholder={guidanceSearch ? 'Search rules, owner:, tag:' : 'Search tickets'}
      disabled={searchDisabled}
      autofocus
      collapsible
      expanded={visibleSearchOpen}
      help={!guidanceSearch}
      helpOpen={!guidanceSearch && searchHelpOpen && visibleSearchOpen}
      layout="inline"
    />
  );
  const overflowControls = (
    <WorkspaceOverflowControls
      mode={mode}
      sortDisabled={sortDisabled}
      searchDisabled={searchDisabled}
      guidanceSearch={guidanceSearch}
      guidanceRecommendations={guidanceRecommendations}
      ticketActionsDisabled={ticketActionsDisabled}
      selectedActionsDisabled={selectedActionsDisabled}
      searchOpen={visibleSearchOpen}
      sort={sort}
      sortDirection={sortDirection}
      visibleSortOptions={visibleSortOptions}
      notificationCount={notificationCount}
      settingsCount={settingsCount}
      selectedTicketsUpNext={selectedTicketsUpNext}
      selectedTicketsUpNextEligible={selectedTicketsUpNextEligible}
      selectedTicketsUpNextDisabledReason={selectedTicketsUpNextDisabledReason}
      presentation={presentation}
      orchestration={orchestration}
      unavailableReason={unavailableReason}
    />
  );
  return (
    <>
      {rail ? (
        <ToolbarControlGroup className="view-mode-switcher view-mode-switcher--rail" shape="rounded" sizing="fill">
          {viewSwitcher}
        </ToolbarControlGroup>
      ) : (
        <ToolbarControlGroup
          className="view-mode-switcher"
          shape="pill"
          visibility="yield-to-expanded-sibling"
          hideBelow={px(176)}
        >
          {viewSwitcher}
        </ToolbarControlGroup>
      )}
      {rail ? (
        <ToolbarControlGroup
          className="workspace-header__sort-group workspace-header__sort-group--rail"
          single
          focusRing="outline"
        >
          {sortSelect}
        </ToolbarControlGroup>
      ) : (
        <ToolbarControlGroup
          className="workspace-header__sort-group"
          single
          shape="pill"
          focusRing="outline"
          visibility="yield-to-expanded-sibling"
          hideBelow={px(416)}
        >
          {sortSelect}
        </ToolbarControlGroup>
      )}
      {rail ? (
        <ToolbarControlGroup
          className="workspace-header__utility-group workspace-header__utility-group--rail"
          label="View Actions"
          selectedChrome="outline"
          selectedTone="pop"
        >
          {utilityButtons}
        </ToolbarControlGroup>
      ) : (
        <ToolbarControlGroup
          className="workspace-header__utility-group"
          label="View Actions"
          selectedChrome="outline"
          selectedTone="pop"
          visibility="yield-to-expanded-sibling"
          hideBelow={px(480)}
        >
          {utilityButtons}
        </ToolbarControlGroup>
      )}
      {guidanceRecommendations && !rail && (
        <ToolbarControlGroup
          className="workspace-header__updates-group"
          single
          shape="pill"
          visibility="yield-to-expanded-sibling"
          hideBelow={px(480)}
        >
          <button
            type="button"
            class="workspace-header__updates-action"
            {...COMMANDS_AND_AI_ACTIONS.openGuidanceUpdates.attrs}
            aria-label="Check Guidance Sources"
            title="Check Guidance Sources"
          >
            <LucideIcon icon={RefreshCw} name="refresh-cw" />
          </button>
        </ToolbarControlGroup>
      )}
      {guidanceRecommendations && !rail && (
        <ToolbarControlGroup
          className="workspace-header__recommendations-group"
          single
          shape="pill"
          visibility="yield-to-expanded-sibling"
          hideBelow={px(480)}
        >
          <button
            type="button"
            {...COMMANDS_AND_AI_ACTIONS.openGuidanceRecommendations.attrs}
            aria-label="AI Recommendations"
            title="AI Recommendations"
          >
            <LucideIcon icon={WandSparkles} name="wand-sparkles" />
          </button>
        </ToolbarControlGroup>
      )}
      <div
        class="workspace-header__search-actions"
        data-presentation={presentation}
        data-search-open={String(visibleSearchOpen)}
      >
        {searchField}
        {overflowControls}
      </div>
    </>
  );
}
