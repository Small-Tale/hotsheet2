import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { isPopupMenuOpen, openPopupMenuAt, type PopupMenuElement } from '@kerfjs/ui/popup-menu';
import { Select } from '@kerfjs/ui/select';
import { wireNavStack } from '@kerfjs/ui/wire-nav-stack';
import { wireSearchFields } from '@kerfjs/ui/wire-search-fields';
import { delegate, effect, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { CodeReview, DuplicateBacklink } from '../api';
import type { LiveClaimNoticeProps } from '../components/active-claim';
import {
  chooseNewTicketDestination,
  type NewTicketDestination,
  type NewTicketDestinationState,
  toggleNewTicketDestination,
} from '../components/new-ticket-destination';
import { type TicketPriority, ticketPriorityValue } from '../components/priority-presentation';
import { showQuickTicketComposer, strandedNewTicketAttachments } from '../components/quick-ticket-composer';
import { wireQuickTicketComposer } from '../components/quick-ticket-composer-interactions';
import { type TicketColumnProps } from '../components/ticket-board';
import { DEFAULT_TICKET_CATEGORIES } from '../components/ticket-category-select';
import { type InspectorTab, TicketInspector, type TicketInspectorProps } from '../components/ticket-inspector';
import type { TicketRowProps } from '../components/ticket-row';
import { statusMenuAnchorY } from '../components/ticket-status-menu';
import {
  applyWorkspaceSortDirection,
  defaultWorkspaceSortDirection,
  type WorkspaceSort,
  type WorkspaceSortDirection,
  workspaceUpNextState,
  type WorkspaceViewMode,
} from '../components/workspace-header';
import { wireWorkspaceHeaderActions } from '../components/workspace-header-interactions';
import { menuTriggerAnchor } from '../context-menu-position';
import { type FeedbackDeliveryNotice, feedbackDeliveryNotice } from '../feedback-delivery-summary';
import { orderedSearchText } from '../inline-search';
import { restoreInlineSearchCaret } from '../inline-search-caret';
import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import { insertSearchSyntax, wireTicketSearchFields } from '../interactions/ticket-search-field';
import { type PermissionDecision, PermissionInbox, type PermissionScope } from '../permission-notifications';
import { keepSearchOpenForShadowTarget } from '../search-collapse';
import { TERMINAL_SEARCH_FIELD_ID } from '../terminal-search';
import { createTicketSearchModel, inlineSearchTokens } from '../ticket-search-model';
import { compareWorkspaceTickets } from '../workspace-ticket-sort';
import { DemoEvent } from './components/demo-event';
import { contextMenu, selectedId } from './components/demo-state';
import {
  editingNoteId,
  inspectorBlockedReason,
  inspectorBlockedReasonDraft,
  inspectorBlockedReasonEditing,
  inspectorDemoNotes,
  latestDemoConfidence,
  markdownMode,
  markdownSavedValue,
  markdownValue,
  noteDraft,
  readerTab,
} from './content-components-demo';
import { DEMO_ACTIONS, DEMO_FIELDS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { demoJobsProps } from './jobs-demo';
import { syncSettingsControls } from './settings-controls';
import { terminalSearchDemoModel, terminalSearchDemoOpen } from './terminal-components-demo';
import { collectionEvent, collectionTickets, recordCollectionEvent } from './ticket-collections-demo';
import { statusMenuDemoStartedPhase, statusMenuDemoStatus } from './ticket-metadata-demo';
import { TICKET_ROW_CLAIM_ETA } from './ticket-row-demo';
import {
  savedViewDemoSearchModel,
  ticketSearchDemoCollapsibleOpen,
  ticketSearchDemoGrowOpen,
  ticketSearchDemoModel,
  ticketSearchDemoModels,
  ticketSearchDemoRowOpen,
  toggleDemoHelp,
} from './ticket-search-field-demo';
import { wireWorkerQueueDemo } from './worker-columns-demo';

export const workspaceMode = signal<WorkspaceViewMode>('list');
export function workspaceHeadingTitle(mode: WorkspaceViewMode): string {
  switch (mode) {
    case 'settings':
      return 'Project Settings';
    case 'notifications':
      return 'Notifications';
    case 'workers':
      return 'Workers';
    case 'orchestration':
      return 'Orchestration';
    case 'board':
    case 'list':
      return 'Queue';
    default:
      return mode satisfies never;
  }
}
/** The ticket pushed onto the TerminalTicketRail demo's NavStack (HS2-FY06N4), if any. */
export const terminalRailDemoTicket = signal<string | undefined>(undefined);
export const workspaceSearchOpen = signal(false);
/** The demo's Kerf-managed workspace search model (HS2-5JXBQY); the tags are the collection's. */
export const workspaceSearchModel = createTicketSearchModel({
  tags: () => [...new Set(collectionTickets.value.flatMap((ticket) => ticket.tags))].sort((a, b) => a.localeCompare(b)),
});
/** The readable search expression the model holds, for the demo's own row filtering. */
export const workspaceSearchQuery = signal('');
effect(() => {
  const state = workspaceSearchModel.state.value;
  workspaceSearchQuery.value = orderedSearchText(state.query, inlineSearchTokens(state), () => true);
});
export const workspaceSearchHelpOpen = signal(false);
export const workspaceSort = signal<WorkspaceSort>('updated');
export const workspaceSortDirection = signal<WorkspaceSortDirection>(
  defaultWorkspaceSortDirection(workspaceSort.value),
);
export const composerExpanded = signal(false);
/** The demo composer runs its exit motion after an accepted close request (HS2-CR912H). */
export const composerClosing = signal(false);
export const composerTitle = signal('');
export const composerDetails = signal('');
export const composerCategory = signal('task');
export const composerUpNext = signal(false);
/** The demo composer.s priority and Backlog destination (HS2-V72HCC, HS2-SMH0K5). */
export const composerPriority = signal<TicketPriority>('default');
export const composerMilestone = signal('');
export const composerDemoMilestones = [
  { value: '', label: 'No milestone' },
  { value: 'public-beta', label: 'Public beta' },
  { value: 'stable', label: '1.0 Stable' },
];
export const composerBacklog = signal(false);
export const composerLastDestination = signal<NewTicketDestination>('up-next');
export const composerDestinationOptionsOpen = signal(false);
/** The demo composer's destination control (HS2-SMH0K5), mirroring the app's handler. */
function applyDemoDestination({ upNext, backlog, last }: NewTicketDestinationState) {
  composerUpNext.value = upNext;
  composerBacklog.value = backlog;
  composerLastDestination.value = last;
}
/** Writable ticket sources the demo composer can target (HS2-NZMJBJ). */
export const composerSources = [
  { value: 'git-local', label: 'Hot Sheet Git', attachments: true },
  // GitHub issues cannot take attachments, so files staged for git stay listed but block Create
  // until removed or the user switches back (HS2-8HHHK3).
  { value: 'github-issues', label: 'GitHub issues', attachments: false },
] as const;
/** Demo files staged in the composer (names only; nothing is uploaded). */
export const composerAttachments = signal<readonly { id: string; name: string }[]>([]);
/** Whether the demo project has several writable sources (the Select) or one (plain text). */
export const composerMultipleSources = signal(true);
export const composerRecoveryBlocked = signal(false);
/** The demo's in-memory "most recently used" source, which the next composer preselects. */
export const composerSource = signal<string>(composerSources[0].value);
/** The source picked in the open composer; creating remembers it, cancelling forgets it. */
export const composerSourcePick = signal<string | undefined>(undefined);
export const demoComposerTarget = () => composerSourcePick.value ?? composerSource.value;
export const demoComposerSource = () =>
  composerMultipleSources.value
    ? composerSources.find((item) => item.value === demoComposerTarget())!
    : composerSources[0];
export const inspectorOpen = signal(true);
export const inspectorTab = signal<InspectorTab>('info');
export const inspectorCategory = signal('feature');
export const inspectorPriority = signal<TicketRowProps['priority']>('high');
export const inspectorStatus = signal<TicketRowProps['status']>('started');
export const inspectorStartedPhase = signal<TicketRowProps['startedPhase']>('planning');
export const inspectorTitle = signal('Build TicketList and TicketBoard around shared responsive TicketRow');
export const inspectorTitleDraft = signal(inspectorTitle.value);
export const inspectorTitleEditing = signal(false);
export const inspectorTags = signal(['client', 'ux']);
export const inspectorCodeReview: CodeReview = {
  summary: { files: { total: 9, docs: 2, tests: 3, source: 3, other: 1 }, tests_added: 2, tests_modified: 1 },
  difftool: 'Glassbox',
  truncated: false,
  ranges: [{ from: '92ed71a', to: 'c4a38be', count: 2 }],
  commits: [
    {
      sha: 'c4a38be',
      short_sha: 'c4a38be',
      subject: 'HS2-DEMO: refine the responsive inspector layout',
      committed_at: '2026-09-02T06:14:00Z',
    },
    {
      sha: '92ed71a',
      short_sha: '92ed71a',
      subject: 'HS2-DEMO: add ticket-associated commit discovery',
      committed_at: '2026-09-02T05:42:00Z',
    },
  ],
};
let demoSequence = 1;

let workspaceDemoInbox = createWorkspaceDemoInbox();
export const workspaceDemoNotifications = signal({
  pending: workspaceDemoInbox.pending(),
  history: workspaceDemoInbox.history(),
});

function projectWorkspaceDemoNotifications(): void {
  workspaceDemoNotifications.value = {
    pending: workspaceDemoInbox.pending(),
    history: workspaceDemoInbox.history(),
  };
}

function createWorkspaceDemoInbox(now = Date.now()): PermissionInbox {
  const inbox = new PermissionInbox();
  inbox.reconcile(
    { id: 'workspace-demo', name: 'Hot Sheet 2', root: '/demo/hotsheet2', apiPath: '/demo' },
    [
      { id: 1, connection: 'demo-worker', tool: 'Read', action: 'docs/06-clients.md' },
      { id: 2, connection: 'demo-worker', tool: 'Bash', action: 'npm run test:unit', always_allow_supported: true },
      { id: 3, connection: 'demo-worker', tool: 'Edit', action: 'docs/ux-components.md' },
    ],
    [{ id: 'demo-worker', tool: 'Codex', project: 'workspace-demo', role: 'worker', busy: true }],
    now,
  );
  inbox.resolve('workspace-demo:3', 'allow', 'once', false, now);
  return inbox;
}

/** Restore the local notification fixture without sending permission responses to an agent. */
export function resetWorkspaceDemoNotifications(now = Date.now()): void {
  workspaceDemoInbox = createWorkspaceDemoInbox(now);
  projectWorkspaceDemoNotifications();
  collectionEvent.value = 'Demo notifications reset: 2 pending requests.';
}

export function resolveWorkspaceDemoPermission(
  key: string,
  decision: PermissionDecision,
  scope: PermissionScope,
): boolean {
  const request = workspaceDemoInbox.pending().find((item) => item.key === key);
  if (!request || (scope === 'always' && !request.always_allow_supported)) return false;
  if (!workspaceDemoInbox.resolve(key, decision, scope)) return false;
  projectWorkspaceDemoNotifications();
  collectionEvent.value = `${decision === 'allow' ? 'Allowed' : 'Denied'} ${request.tool} request${scope === 'always' ? ' for this kind of request' : ' once'}.`;
  return true;
}

export function ignoreWorkspaceDemoPermission(key: string): boolean {
  if (!workspaceDemoInbox.pending().some((item) => item.key === key)) return false;
  workspaceDemoInbox.ignore(key);
  projectWorkspaceDemoNotifications();
  collectionEvent.value = 'Demo prompt ignored; the request remains pending in Notifications until answered.';
  return true;
}

export function workspaceDemoSelection() {
  const selected = collectionTickets.value.filter((ticket) => ticket.selected);
  return {
    selectedTicketCount: selected.length,
    selectedTicketsUpNext: workspaceUpNextState(selected.map((ticket) => Boolean(ticket.upNext))),
    selectedTicketsUpNextEligible:
      selected.length > 0 && selected.every((ticket) => ticket.status === 'not_started' || ticket.status === 'started'),
  };
}

export function toggleWorkspaceDemoUpNext(): void {
  const selection = workspaceDemoSelection();
  if (!selection.selectedTicketsUpNextEligible) return;
  const upNext = selection.selectedTicketsUpNext !== 'all';
  collectionTickets.value = collectionTickets.value.map((ticket) => (ticket.selected ? { ...ticket, upNext } : ticket));
  collectionEvent.value = `${selection.selectedTicketCount} selected tickets ${upNext ? 'added to' : 'removed from'} Up Next`;
}

export function focusWorkspaceSearch(root: ParentNode): boolean {
  const input = root.querySelector<HTMLElement>('[data-search-field-editor="workspace-search"]');
  if (!input) return false;
  input.focus({ preventScroll: true });
  return true;
}

export function filteredWorkspaceTickets(): TicketRowProps[] {
  const query = workspaceSearchQuery.value.trim().toLocaleLowerCase();
  const tickets = query
    ? collectionTickets.value.filter((ticket) =>
        `${ticket.slug} ${ticket.title} ${ticket.tags.join(' ')}`.toLocaleLowerCase().includes(query),
      )
    : collectionTickets.value;
  return [...tickets].sort((left, right) =>
    workspaceSort.value === 'updated'
      ? applyWorkspaceSortDirection(
          collectionTickets.value.indexOf(right) - collectionTickets.value.indexOf(left),
          workspaceSortDirection.value,
        )
      : compareWorkspaceTickets(left, right, workspaceSort.value, workspaceSortDirection.value),
  );
}

export function workspaceColumns(tickets = filteredWorkspaceTickets()): TicketColumnProps[] {
  return [
    {
      id: 'backlog',
      title: 'Backlog',
      tickets: tickets.filter((ticket) => ticket.status === 'backlog' || ticket.status === 'not_started'),
    },
    { id: 'in-progress', title: 'In progress', tickets: tickets.filter((ticket) => ticket.status === 'started') },
    {
      id: 'done',
      title: 'Done',
      tickets: tickets.filter((ticket) => ticket.status === 'completed' || ticket.status === 'verified'),
    },
  ];
}

export function createDemoTicket(): boolean {
  const title = composerTitle.value.trim();
  if (!title) return false;
  if (strandedNewTicketAttachments(composerAttachments.value.length, demoComposerSource().attachments)) return false;
  const slug = `HS2-DEMO${demoSequence++}`;
  const category = DEFAULT_TICKET_CATEGORIES.find((choice) => choice.value === composerCategory.value)!;
  collectionTickets.value = [
    {
      slug,
      title,
      status: composerBacklog.value && !composerUpNext.value ? 'backlog' : 'not_started',
      priority: composerPriority.value,
      category: category.value,
      tags: ['new'],
      selected: true,
      upNext: composerUpNext.value,
      categoryIcon: category.iconName,
      categoryColor: category.color,
      updatedLabel: 'Now',
    },
    ...collectionTickets.value.map((ticket) => ({ ...ticket, selected: false })),
  ];
  composerExpanded.value = false;
  composerClosing.value = false;
  composerTitle.value = '';
  composerDetails.value = '';
  composerUpNext.value = false;
  composerPriority.value = 'default';
  composerMilestone.value = '';
  composerBacklog.value = false;
  composerAttachments.value = [];
  const source = demoComposerSource();
  composerSource.value = source.value;
  composerSourcePick.value = undefined;
  collectionEvent.value = `${slug} created in ${source.label}`;
  return true;
}

/** Restore the canonical composer settings and sync the live controls (HS2-X1SM48). */
export function resetQuickTicketComposerDemo(root?: ParentNode): void {
  composerDestinationOptionsOpen.value = false;
  composerMultipleSources.value = true;
  composerRecoveryBlocked.value = false;
  if (root)
    syncSettingsControls(root, 'quick-ticket-composer', {
      values: { 'composer-source-count': 'several', 'composer-recovery': 'ready' },
    });
}

/** Live-claim header states the TicketInspector demo exposes (HS2-QKNQXC). */
export type InspectorLiveClaimDemo =
  | 'none'
  | 'estimate'
  | 'overrun'
  | 'no-eta'
  | 'generated-id'
  // HS2-ZR8B4N: a provisional claim and a claim lost to another machine.
  | 'provisional'
  | 'lost'
  | 'unconfirmed';
export const inspectorLiveClaim = signal<InspectorLiveClaimDemo>('none');
export const inspectorJobs = signal(false);
/** HS2-XG3RP6: where the demo ticket's last note went, through the production notice builder. */
export type InspectorNoteDeliveryDemo = 'none' | 'last-session' | 'queued' | 'fallback';
export const inspectorNoteDelivery = signal<InspectorNoteDeliveryDemo>('none');
function demoNoteDelivery(): FeedbackDeliveryNotice | undefined {
  const state = inspectorNoteDelivery.value;
  if (state === 'none') return undefined;
  return feedbackDeliveryNotice(
    {
      status: state === 'queued' ? 'queued' : 'sent',
      note_id: 'demo-note',
      connection_id: 'demo-terminal',
      route: state === 'fallback' ? 'primary' : 'last_session',
      tool: 'claude',
      worker: 'claude-demo',
      fallback_from: state === 'fallback' ? 'claude-demo-old' : undefined,
    },
    state === 'fallback' ? 'Claude 1' : 'Claude 2',
  );
}
function demoLiveClaim(): LiveClaimNoticeProps | undefined {
  const state = inspectorLiveClaim.value;
  if (state === 'none') return undefined;
  if (state === 'provisional')
    return { agentName: 'Claude', eta: TICKET_ROW_CLAIM_ETA.estimate, standing: { kind: 'provisional' } };
  if (state === 'unconfirmed')
    return { agentName: 'Claude', standing: { kind: 'lost', holder: '', holderConfirmed: false } };
  if (state === 'lost') return { agentName: 'Claude', standing: { kind: 'lost', holder: 'Build host worker' } };
  return {
    agentName: state === 'generated-id' ? 'codex-01M44ZE2BPEZKWTW49DCTATTPW' : 'Claude',
    eta: state === 'no-eta' ? undefined : TICKET_ROW_CLAIM_ETA[state === 'generated-id' ? 'estimate' : state],
  };
}

/** Duplicate states the TicketInspector demo exposes: closed as a duplicate, or the target of others. */
export type InspectorDuplicatesDemo = 'none' | 'target' | 'backlinks' | 'backlinks-partial';
export const inspectorDuplicates = signal<InspectorDuplicatesDemo>('none');
const DEMO_DUPLICATE_BACKLINKS: readonly DuplicateBacklink[] = [
  {
    reference: 'demo:git-local:HS2-DEMO02',
    project_id: 'demo',
    project_name: 'Hot Sheet 2',
    connection_id: 'git-local',
    native_id: 'HS2-DEMO02',
    qualified_id: 'git-local:HS2-DEMO02',
    slug: 'HS2-DEMO02',
    title: 'Document empty-state behavior for saved views',
  },
  {
    reference: 'kerf:git-local:KF-DEMO07',
    project_id: 'kerf',
    project_name: 'Kerf',
    connection_id: 'git-local',
    native_id: 'KF-DEMO07',
    qualified_id: 'git-local:KF-DEMO07',
    slug: 'KF-DEMO07',
    title: 'List rows lose their divider after a duplicate closes',
  },
];
function demoDuplicateProps(): Partial<TicketInspectorProps> {
  switch (inspectorDuplicates.value) {
    case 'none':
      return {};
    case 'target':
      return {
        closeReason: 'duplicate',
        duplicateTarget: {
          id: 'demo:git-local:HS2-DEMO01',
          projectName: 'Hot Sheet 2',
          slug: 'HS2-DEMO01',
          title: 'Plan keyboard movement between board columns',
        },
      };
    case 'backlinks':
      return { duplicateBacklinks: DEMO_DUPLICATE_BACKLINKS };
    case 'backlinks-partial':
      return {
        duplicateBacklinks: DEMO_DUPLICATE_BACKLINKS.slice(0, 1),
        duplicateBacklinkInaccessibleProjects: ['Website'],
      };
  }
}

/**
 * Whether the TicketInspector demo shows a concurrent-edit field conflict (HS2-4GBYYZ). A details
 * conflict sits beneath Details; a title conflict stays in the header under the title (HS2-3TSEAX).
 */
export const inspectorFieldConflict = signal<'none' | 'details' | 'title'>('none');
function demoFieldConflictProps(): Partial<TicketInspectorProps> {
  if (inspectorFieldConflict.value === 'title')
    return {
      fieldConflict: {
        key: 'title',
        field: 'title',
        label: 'Title',
        base: 'Plan keyboard movement',
        mine: 'Plan keyboard movement between columns',
        theirs: 'Plan keyboard and pointer movement',
      },
    };
  return inspectorFieldConflict.value === 'details'
    ? {
        fieldConflict: {
          key: 'details',
          field: 'details',
          label: 'Details',
          base: 'Build the reusable metadata presentation.',
          mine: 'Build the reusable metadata and details presentation independently from the inspector shell.',
          theirs: 'Build the reusable metadata presentation, and cover it with browser tests.',
        },
      }
    : {};
}

/** Restore the canonical inspector settings and sync the live controls (HS2-X1SM48). */
export function resetTicketInspectorDemo(root?: ParentNode): void {
  inspectorLiveClaim.value = 'none';
  inspectorJobs.value = false;
  inspectorNoteDelivery.value = 'none';
  inspectorDuplicates.value = 'none';
  inspectorFieldConflict.value = 'none';
  if (root)
    syncSettingsControls(root, 'ticket-inspector', {
      values: {
        'inspector-live-claim': 'none',
        'inspector-note-delivery': 'none',
        'inspector-duplicates': 'none',
        'inspector-field-conflict': 'none',
      },
      checked: { 'inspector-jobs': false },
    });
}

export function TicketInspectorSettings() {
  return (
    <DemoSettingsForm settings="ticket-inspector">
      <Checkbox name="inspector-jobs" label="Linked Jobs" checked={inspectorJobs.value} />
      <Select
        name="inspector-live-claim"
        label="Live Claim (AI Working)"
        value={inspectorLiveClaim.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'estimate', label: 'With ETA Estimate' },
          { value: 'overrun', label: 'Past Its ETA (Soon)' },
          { value: 'no-eta', label: 'Without an ETA' },
          { value: 'generated-id', label: 'Generated Worker Id with ETA' },
          { value: 'provisional', label: 'Provisional Claim' },
          { value: 'lost', label: 'Claim Lost to Another Machine' },
          { value: 'unconfirmed', label: 'Claim Ownership Unconfirmed' },
        ]}
      />
      <Select
        name="inspector-note-delivery"
        label="Note Delivery"
        value={inspectorNoteDelivery.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'last-session', label: 'Sent to the Last Session' },
          { value: 'queued', label: 'Queued for the Last Session' },
          { value: 'fallback', label: 'Last Session Not Connected' },
        ]}
      />
      <Select
        name="inspector-duplicates"
        label="Duplicates"
        value={inspectorDuplicates.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'target', label: 'Closed as a Duplicate' },
          { value: 'backlinks', label: 'Duplicated by Other Tickets' },
          { value: 'backlinks-partial', label: 'Duplicates with an Unchecked Project' },
        ]}
      />
      <Select
        name="inspector-field-conflict"
        label="Field Conflict"
        value={inspectorFieldConflict.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'details', label: 'Details Changed Elsewhere' },
          { value: 'title', label: 'Title Changed Elsewhere' },
        ]}
      />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** `collapseControl` mirrors the rail's standard toggle; the terminal rail's pushed detail omits it. */
/** The demo inspector's props for `slug` (the selected demo ticket by default). */
export function demoInspectorProps(slug?: string): TicketInspectorProps {
  const ticket =
    collectionTickets.value.find((item) => item.slug === slug) ??
    collectionTickets.value.find((item) => item.selected) ??
    collectionTickets.value[0];
  return {
    slug: ticket?.slug ?? slug ?? '',
    source: { provider: 'git', name: 'Hot Sheet Git' },
    title: inspectorTitle.value,
    titleEditing: inspectorTitleEditing.value,
    titleDraft: inspectorTitleDraft.value,
    status: inspectorStatus.value,
    startedPhase: inspectorStartedPhase.value,
    canEditStartedPhase: true,
    priority: inspectorPriority.value,
    category: inspectorCategory.value,
    tags: inspectorTags.value,
    tagSuggestions: ['client', 'ux', 'server', 'regression', 'accessibility'],
    details: markdownValue.value,
    detailsMode: markdownMode.value,
    detailsDirty: markdownValue.value !== markdownSavedValue.value,
    notes: inspectorDemoNotes.value,
    editingNoteId: editingNoteId.value,
    noteDraft: noteDraft.value,
    blockedReason: inspectorBlockedReason.value,
    blockedReasonEditing: inspectorBlockedReasonEditing.value,
    blockedReasonDraft: inspectorBlockedReasonDraft.value,
    providerName: 'Hot Sheet Git',
    updatedLabel: 'Updated now',
    activeTab: inspectorTab.value,
    upNext: ticket?.upNext ?? false,
    feedbackNeeded: inspectorDemoNotes.value.some((note) => note.kind === 'feedback_needed'),
    latestConfidence: latestDemoConfidence(inspectorDemoNotes.value),
    liveClaim: demoLiveClaim(),
    noteDelivery: demoNoteDelivery(),
    jobs: inspectorJobs.value ? demoJobsProps() : undefined,
    codeReview: inspectorCodeReview,
    ...demoDuplicateProps(),
    ...demoFieldConflictProps(),
  };
}

export function TicketInspectorDemo({ collapseControl = true }: { collapseControl?: boolean } = {}) {
  return (
    <CatalogExample label="Interactive">
      {inspectorOpen.value ? (
        <TicketInspector {...demoInspectorProps()} collapseControl={collapseControl} />
      ) : (
        <Button action={'toggle-ticket-inspector'}>Open Ticket Inspector</Button>
      )}
      <DemoEvent>{collectionEvent.value}</DemoEvent>
    </CatalogExample>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireWorkspaceComponentsDemo(root: HTMLElement): () => void {
  const stopWorkerQueueDemo = wireWorkerQueueDemo(root);
  const demoListeners = createScope();
  demoListeners.add(
    delegate<HTMLInputElement>(
      root,
      'change',
      '[data-settings="ticket-inspector"] [name="inspector-jobs"]',
      (_event, target) => {
        inspectorJobs.value = target.checked;
      },
    ),
  );
  // The same shared TicketSearchField wiring the application uses, routed to demo state (HS2-N5G6JS);
  // it is wired before Kerf's so its focus handlers see a chip before Kerf removes or expands it.
  const demoSearchModel = (id: string) =>
    id === 'workspace-search' ? workspaceSearchModel : ticketSearchDemoModel(id);
  demoListeners.add(
    wireTicketSearchFields(root, {
      applyDate: (id, _prefix, value) => {
        demoSearchModel(id)?.commit(value);
      },
      toggleHelp: (id) => {
        if (id === 'workspace-search') workspaceSearchHelpOpen.value = !workspaceSearchHelpOpen.value;
        else toggleDemoHelp(id);
      },
      // The same insertion as the app; the chosen chip closes its open help (HS2-FR1Y70).
      insertSyntax: (id, token) => {
        const model = demoSearchModel(id);
        if (model) insertSearchSyntax(model, token);
        if (id === 'workspace-search') {
          workspaceSearchHelpOpen.value = false;
          queueMicrotask(() => {
            focusWorkspaceSearch(root);
          });
        } else toggleDemoHelp(id);
      },
      clear: (id) => {
        if (id === 'workspace-search') {
          workspaceSearchHelpOpen.value = false;
          queueMicrotask(() => {
            focusWorkspaceSearch(root);
          });
        }
      },
      removeToken: () => undefined,
      editToken: () => undefined,
    }),
  );
  // Kerf owns editor chrome, collapsible behavior, and, through the registered models, parsing,
  // chips, suggestions, chip edit/removal, and clear (HS2-5JXBQY).
  demoListeners.add(
    wireSearchFields(root, {
      models: {
        'workspace-search': workspaceSearchModel,
        ...ticketSearchDemoModels,
        'saved-view-query': savedViewDemoSearchModel,
        // The TerminalDrawer demo's terminal search (HS2-174S6X), registered as production registers it.
        [TERMINAL_SEARCH_FIELD_ID]: terminalSearchDemoModel,
      },
      // Enter commits a trailing filter through the model; the rebuilt editor gets its caret back at the end.
      onSubmit: ({ id }) => {
        restoreInlineSearchCaret(root, `[data-search-field-editor="${id}"]`);
      },
      collapsible: {
        keepOpenOn: keepSearchOpenForShadowTarget,
        signals: {
          'workspace-search': workspaceSearchOpen,
          'ticket-search-demo-collapsible': ticketSearchDemoCollapsibleOpen,
          'ticket-search-demo-grow': ticketSearchDemoGrowOpen,
          'ticket-search-demo-row': ticketSearchDemoRowOpen,
          [TERMINAL_SEARCH_FIELD_ID]: terminalSearchDemoOpen,
        },
      },
    }),
  );
  // The TerminalTicketRail demo's NavStack animates push/pop and reports Back through `wireNavStack`
  // (HS2-FY06N4), rewired whenever the demo mounts a new stack.
  let demoRailNavStack: { section: Element; dispose: () => void } | undefined;
  function syncDemoRailNavStack() {
    const section = root.querySelector('[data-component="terminal-ticket-rail"] [data-component="nav-stack"]');
    if (section === (demoRailNavStack?.section ?? null)) return;
    demoRailNavStack?.dispose();
    demoRailNavStack = section
      ? {
          section,
          dispose: wireNavStack(section, {
            onBack: () => {
              terminalRailDemoTicket.value = undefined;
              recordCollectionEvent('Back to the ticket list');
            },
          }),
        }
      : undefined;
  }
  new MutationObserver(syncDemoRailNavStack).observe(root, { childList: true, subtree: true });
  queueMicrotask(syncDemoRailNavStack);
  demoListeners.add(
    delegate(
      root,
      'click',
      '[data-demo-scope="workspace-header"] [data-action="resolve-permission"]',
      (_event, target) => {
        const { requestKey, decision, scope } = (target as HTMLElement).dataset;
        if (!requestKey || (decision !== 'allow' && decision !== 'deny') || (scope !== 'once' && scope !== 'always'))
          return;
        resolveWorkspaceDemoPermission(requestKey, decision, scope);
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'click',
      '[data-demo-scope="workspace-header"] [data-action="ignore-permission"]',
      (_event, target) => {
        const key = (target as HTMLElement).dataset.requestKey;
        if (key) ignoreWorkspaceDemoPermission(key);
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.resetWorkspaceNotifications.selector, () => {
      resetWorkspaceDemoNotifications();
    }),
  );
  function openSelectedDemoTicketActions(target: Element): void {
    const selected = collectionTickets.value.find((ticket) => ticket.selected);
    if (!selected) return;
    // Production's anchoring: the menu meets the button's trailing edge, below it when it fits (HS2-52JZA3).
    contextMenu.value = { ...menuTriggerAnchor(target as HTMLElement), ticketKey: selected.slug };
  }
  demoListeners.add(delegate(root, 'click', DEMO_ACTIONS.toggleSelectedUpNext.selector, toggleWorkspaceDemoUpNext));
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openSelectedTicketActions.selector, (_event, target) => {
      openSelectedDemoTicketActions(target);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.setViewMode.selector, (_event, target) => {
      const metadata = (target as HTMLElement).dataset;
      workspaceMode.value = (metadata.segmentValue ?? metadata.viewMode) as typeof workspaceMode.value;
      if (workspaceMode.value === 'settings') {
        workspaceSearchOpen.value = false;
        workspaceSearchHelpOpen.value = false;
        workspaceSearchModel.clear();
      }
      recordCollectionEvent(
        `${workspaceMode.value === 'list' ? 'List' : workspaceMode.value === 'board' ? 'Columns' : workspaceMode.value === 'notifications' ? 'Notifications' : 'Settings'} view selected`,
      );
    }),
  );
  // The sort and overflow menus run production's WorkspaceHeader wiring (HS2-AAX2B5).
  demoListeners.add(
    wireWorkspaceHeaderActions(root, {
      currentSort: () => ({ sort: workspaceSort.value, direction: workspaceSortDirection.value }),
      sort: (next) => {
        workspaceSort.value = next.sort;
        workspaceSortDirection.value = next.direction;
        recordCollectionEvent(`Sorted by ${workspaceSort.value}, ${workspaceSortDirection.value}`);
      },
      toggleSelectedUpNext: toggleWorkspaceDemoUpNext,
      openSelectedTicketActions: openSelectedDemoTicketActions,
      openSearch: () => {
        workspaceSearchOpen.value = true;
        queueMicrotask(() => focusWorkspaceSearch(root));
      },
      setViewMode: (mode) => {
        workspaceMode.value = mode;
        if (workspaceMode.value === 'settings') {
          workspaceSearchOpen.value = false;
          workspaceSearchHelpOpen.value = false;
          workspaceSearchModel.clear();
        }
        recordCollectionEvent(
          `${workspaceMode.value === 'list' ? 'List' : workspaceMode.value === 'board' ? 'Columns' : workspaceMode.value === 'notifications' ? 'Notifications' : 'Settings'} view selected`,
        );
      },
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.toggleFavorite.selector, () => {
      recordCollectionEvent('View favorite toggled');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.moreWorkspaceActions.selector, () => {
      recordCollectionEvent('Workspace actions requested');
    }),
  );
  // The production QuickTicketComposer handlers with fixture side effects (HS2-NRW5ZR).
  let demoAttachmentSequence = 0;
  demoListeners.add(
    wireQuickTicketComposer(root, {
      expand: (trigger) => {
        if (document.activeElement !== trigger) trigger.focus({ preventScroll: true });
        composerExpanded.value = true;
        // Reopening during the exit motion reverses it, so its close never fires.
        composerClosing.value = false;
        requestAnimationFrame(() => requestAnimationFrame(() => showQuickTicketComposer(root)));
      },
      expanded: () => composerExpanded.value,
      canHide: () => true,
      closeRequested: () => {
        composerClosing.value = true;
        composerExpanded.value = false;
      },
      closing: () => composerClosing.value,
      closed: () => {
        composerClosing.value = false;
      },
      dismissed: () => {
        composerExpanded.value = false;
        composerTitle.value = '';
        composerDetails.value = '';
        composerUpNext.value = false;
        composerPriority.value = 'default';
        composerMilestone.value = '';
        composerBacklog.value = false;
        composerSourcePick.value = undefined;
        composerRecoveryBlocked.value = false;
        composerAttachments.value = [];
        recordCollectionEvent('Ticket creation cancelled');
      },
      setTitle: (title) => {
        composerTitle.value = title;
      },
      setDetails: (details) => {
        composerDetails.value = details;
      },
      setCategory: (category) => {
        composerCategory.value = category;
      },
      setSource: (source) => {
        composerSourcePick.value = source;
      },
      setDestinationOptionsOpen: (open) => {
        composerDestinationOptionsOpen.value = open;
      },
      toggleDestination: () => {
        applyDemoDestination(
          toggleNewTicketDestination({
            upNext: composerUpNext.value,
            backlog: composerBacklog.value,
            last: composerLastDestination.value,
          }),
        );
      },
      setPriority: (priority) => {
        composerPriority.value = ticketPriorityValue(priority);
      },
      setMilestone: (milestone) => {
        composerMilestone.value = milestone;
      },
      chooseDestination: (destination) => {
        applyDemoDestination(chooseNewTicketDestination(destination));
      },
      addFiles: (files) => {
        composerAttachments.value = [
          ...composerAttachments.value,
          ...Array.from(files, (file) => ({ id: `demo-${demoAttachmentSequence++}`, name: file.name })),
        ];
      },
      removeAttachment: (id) => {
        if (id === 'unrestored-demo') composerRecoveryBlocked.value = false;
        composerAttachments.value = composerAttachments.value.filter((item) => item.id !== id);
      },
      clearAttachments: () => {
        composerRecoveryBlocked.value = false;
        composerAttachments.value = [];
        recordCollectionEvent('Staged attachments removed');
      },
      submit: () => {
        if (composerRecoveryBlocked.value) return;
        if (!createDemoTicket())
          recordCollectionEvent(
            composerTitle.value.trim()
              ? 'Remove the staged attachments or choose another source'
              : 'Enter a ticket title',
          );
      },
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ticket-inspector"] [name="inspector-live-claim"]', (_event, target) => {
      inspectorLiveClaim.value = (target as FormControl).value as InspectorLiveClaimDemo;
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="ticket-inspector"] [name="inspector-note-delivery"]',
      (_event, target) => {
        inspectorNoteDelivery.value = (target as FormControl).value as InspectorNoteDeliveryDemo;
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="ticket-inspector"] [name="inspector-duplicates"]', (_event, target) => {
      inspectorDuplicates.value = (target as FormControl).value as InspectorDuplicatesDemo;
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="ticket-inspector"] [name="inspector-field-conflict"]',
      (_event, target) => {
        const value = (target as FormControl).value;
        inspectorFieldConflict.value = value === 'details' || value === 'title' ? value : 'none';
      },
    ),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="quick-ticket-composer"] [name="composer-source-count"]',
      (_event, target) => {
        composerMultipleSources.value = (target as FormControl).value === 'several';
      },
    ),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.setInspectorTab.selector, (_event, target) => {
      const tab = (target as HTMLElement).dataset.tabId as typeof inspectorTab.value;
      if (selectedId.value === 'ticket-reader') readerTab.value = tab;
      else inspectorTab.value = tab;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="quick-ticket-composer"] [name="composer-recovery"]', (_event, target) => {
      composerRecoveryBlocked.value = (target as FormControl).value === 'blocked';
    }),
  );
  // The right rail's standard toggle (HS2-QQW6CT) both hides and shows the inspector.
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.toggleTicketInspector.selector, () => {
      inspectorOpen.value = !inspectorOpen.value;
      recordCollectionEvent(inspectorOpen.value ? 'Inspector opened' : 'Inspector closed');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openCodeReview.selector, (_event, target) => {
      const item = target as HTMLElement;
      recordCollectionEvent(
        item.dataset.reviewMode === 'range' ? 'Commit range opened in Glassbox' : 'Commit opened in Glassbox',
      );
    }),
  );
  demoListeners.add(
    delegate(root, 'change', DEMO_FIELDS.inspectorCategory.selector, (_event, target) => {
      inspectorCategory.value = (target as FormControl).value;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', DEMO_FIELDS.inspectorPriority.selector, (_event, target) => {
      inspectorPriority.value = (target as FormControl).value as typeof inspectorPriority.value;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.openInspectorStatusMenu.selector, (event, target) => {
      if (!(event.target instanceof Element) || !event.target.closest('[data-inspector-status-menu] > button')) return;
      const menu = target
        .closest('.ticket-status-menu')
        ?.querySelector<PopupMenuElement>('[data-inspector-status-menu]');
      if (!menu || !isPopupMenuOpen(menu)) return;
      const rect = (menu.querySelector('button[aria-haspopup="menu"]') ?? menu).getBoundingClientRect();
      openPopupMenuAt(menu, rect.left, statusMenuAnchorY(rect.bottom, window.innerWidth, window.innerHeight));
    }),
  );
  demoListeners.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.setInspectorStatus.selector, (_event, target) => {
      const value = (target as HTMLElement).dataset.ticketStatus;
      if (!value) return;
      if (target.closest('[data-status-menu-demo]')) {
        statusMenuDemoStatus.value = value as typeof statusMenuDemoStatus.value;
        statusMenuDemoStartedPhase.value = '';
      } else {
        inspectorStatus.value = value as typeof inspectorStatus.value;
        inspectorStartedPhase.value = undefined;
      }
    }),
  );
  demoListeners.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.setInspectorStartedPhase.selector, (_event, target) => {
      const phase = (target as HTMLElement).dataset.startedPhase;
      if (phase === undefined) return;
      if (target.closest('[data-status-menu-demo]')) {
        statusMenuDemoStatus.value = 'started';
        statusMenuDemoStartedPhase.value = phase as typeof statusMenuDemoStartedPhase.value;
      } else {
        inspectorStatus.value = 'started';
        inspectorStartedPhase.value = (phase || undefined) as typeof inspectorStartedPhase.value;
      }
    }),
  );
  return () => {
    stopWorkerQueueDemo();
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'ticket-inspector': {
      catalogExamples: true,
      Demo: TicketInspectorDemo,
      Settings: TicketInspectorSettings,
      reset: resetTicketInspectorDemo,
    },
  },
  wire: wireWorkspaceComponentsDemo,
};
