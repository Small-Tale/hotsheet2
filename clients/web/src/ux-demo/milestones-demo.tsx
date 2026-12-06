import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { signal } from 'kerfjs';

import type {
  MilestoneDraft,
  MilestoneListing,
  MilestoneMember,
  MilestoneSummary,
  TicketRow as WireTicketRow,
} from '../api';
import { assessCompatibility } from '../compatibility';
import { MilestoneDialog } from '../components/milestone-dialog';
import { milestoneInspectorPanel } from '../components/milestone-inspector';
import { MilestoneList } from '../components/milestone-list';
import { SidebarPane } from '../components/sidebar-panel';
import type { TicketRowProps } from '../components/ticket-row';
import { createMilestoneWorkspace } from '../features/milestone-workspace';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { wireMilestones } from '../interactions/milestones';
import type { Project } from '../interactions/types';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';

const project: Project = {
  id: 'launchpad',
  name: 'Launchpad',
  root: '',
  apiPath: '',
  stores: [],
  compatibility: assessCompatibility(undefined),
};
const installer: MilestoneMember = {
  connection_id: 'launch-checks',
  id: 'sign-installer',
  slug: 'LP-1',
  title: 'Sign the release installer',
};

function example(
  id: string,
  title: string,
  date?: string,
  state: MilestoneSummary['state'] = 'open',
): MilestoneSummary {
  return {
    id,
    title,
    due_on: date,
    state,
    named: state !== 'unknown',
    duplicate: false,
    rollup: {
      progress: {
        members: 0,
        not_started: 0,
        started: 0,
        awaiting_ci: 0,
        finished: 0,
        completed: 0,
        verified: 0,
        dropped: 0,
        unavailable: [],
      },
      health: state === 'closed' ? 'done' : 'on_track',
      overdue: false,
      risk: [],
      clarity: [],
      open_members: [],
    },
  };
}

function fixture(): MilestoneListing {
  const beta = example('public-beta', 'Public Beta', '2026-11-25');
  beta.rollup = {
    ...beta.rollup,
    health: 'off_track',
    overdue: true,
    progress: {
      ...beta.rollup.progress,
      members: 33,
      finished: 30,
      completed: 28,
      verified: 2,
      started: 2,
      awaiting_ci: 1,
      not_started: 1,
      percent: 90,
    },
    risk: [{ ticket: installer, code: 'blocked', detail: 'Waiting for the signing certificate' }],
    open_members: [installer],
  };
  return {
    registry: true,
    time_zone: 'UTC',
    milestones: [
      beta,
      { ...example('stable', 'Stable Release', '2026-12-16'), integration_branch: 'release/stable' },
      example('old', 'Release Candidate', '2026-05-01', 'closed'),
      example('unknown', 'Unknown Milestone', undefined, 'unknown'),
    ],
  };
}

const listing = signal(fixture());
const event = signal('');
let created = 0;
const updateListing = (items: MilestoneSummary[]) => {
  listing.value = { ...listing.peek(), milestones: items };
};
const write = (value: MilestoneSummary) => {
  updateListing([...listing.peek().milestones.filter(({ id }) => id !== value.id), value]);
  return Promise.resolve({ milestone: value, changed: true, open_members: value.rollup.open_members });
};
const existing = (id: string) => listing.peek().milestones.find((item) => item.id === id);
function update(id: string, change: Partial<MilestoneSummary>) {
  const item = existing(id);
  return item ? write({ ...item, ...change }) : Promise.reject(new Error('Milestone not found.'));
}
const workspace = createMilestoneWorkspace({
  project: () => project,
  listing: () => listing.value,
  refresh: () => {
    event.value = 'Updated the fixture registry.';
    return Promise.resolve();
  },
  client: () => ({
    createMilestone: (_scope, draft) =>
      write({
        ...example(`new-${++created}`, draft.title, draft.due_on ?? undefined),
        description: draft.description ?? undefined,
        integration_branch: draft.integration_branch ?? undefined,
      }),
    editMilestone: (_scope, id, draft: Partial<MilestoneDraft>) => {
      const current = existing(id);
      return update(id, {
        title: draft.title ?? current?.title,
        description: draft.description === undefined ? current?.description : (draft.description ?? undefined),
        due_on: draft.due_on === undefined ? current?.due_on : (draft.due_on ?? undefined),
        integration_branch:
          draft.integration_branch === undefined
            ? current?.integration_branch
            : (draft.integration_branch ?? undefined),
      });
    },
    closeMilestone: (_scope, id, reason) => update(id, { state: 'closed', closed_reason: reason }),
    reopenMilestone: (_scope, id) => update(id, { state: 'open', closed_reason: undefined }),
    deleteMilestone: (_scope, id) => {
      updateListing(listing.peek().milestones.filter((item) => item.id !== id));
      return Promise.resolve(undefined);
    },
    moveOpenMilestoneTickets: (_scope, id, to) => {
      const from = existing(id),
        target = existing(to);
      if (!from || !target) return Promise.reject(new Error('Milestone not found.'));
      const moved = from.rollup.open_members;
      updateListing(
        listing.peek().milestones.map((item) => {
          if (item.id === id) return { ...item, rollup: { ...item.rollup, open_members: [], risk: [] } };
          if (item.id === to)
            return { ...item, rollup: { ...item.rollup, open_members: [...item.rollup.open_members, ...moved] } };
          return item;
        }),
      );
      return Promise.resolve(undefined);
    },
  }),
});

function reset() {
  workspace.reset();
  listing.value = fixture();
  event.value = '';
  created = 0;
}

function MilestoneWorkspaceDemo() {
  const active = workspace.selectedMilestone(project.id);
  return (
    <>
      <CatalogExample label="Milestone Workspace" viewport={{ width: 'full' }}>
        <List gap="m">
          <MilestoneList
            listing={listing.value}
            selectedId={active?.id}
            closedExpanded={workspace.closedExpanded.value}
            contextMenu={workspace.contextMenu.value}
          />
          {active && <SidebarPane side="right" parts={milestoneInspectorPanel(active)} />}
          <MilestoneDialog state={workspace.dialog.value} milestones={listing.value.milestones} />
          <DemoEvent>{event.value}</DemoEvent>
        </List>
      </CatalogExample>
      <CatalogExample label="Publication Failure" viewport={{ width: 'full' }}>
        <MilestoneList
          closedExpanded={false}
          listing={{
            registry: true,
            time_zone: 'UTC',
            milestones: [],
            registrySync: {
              state: 'failed',
              detail: 'the synthetic upstream refused the registry',
              committed: true,
              at: '',
            },
          }}
        />
      </CatalogExample>
    </>
  );
}

/** The inspector's member rows, as the ticket list endpoint returns them (HS2-TB9YAR). */
const memberRows: Record<string, WireTicketRow> = {
  [`${installer.connection_id}:${installer.id}`]: {
    connection_id: installer.connection_id,
    id: installer.id,
    native_id: installer.id,
    qualified_id: `${installer.connection_id}:${installer.id}`,
    slug: installer.slug,
    title: installer.title,
    status: 'started',
    priority: 'high',
    category: 'task',
    tags: ['release'],
  } as WireTicketRow,
};

/** The production row mapping reduced to what the demo's fixture carries. */
const demoRow = (ticket: WireTicketRow): TicketRowProps => ({
  slug: ticket.slug,
  title: ticket.title,
  status: ticket.status as TicketRowProps['status'],
  priority: ticket.priority as TicketRowProps['priority'],
  category: ticket.category ?? 'issue',
  tags: ticket.tags,
});

function MilestoneInspectorDemo() {
  const inspected = listing.value.milestones[0];
  return (
    <>
      <CatalogExample label="Milestone Inspector" viewport={{ width: 'full' }}>
        <List gap="m">
          <SidebarPane side="right" parts={milestoneInspectorPanel(inspected, { rows: memberRows, row: demoRow })} />
          <MilestoneDialog state={workspace.dialog.value} milestones={listing.value.milestones} />
          <DemoEvent>{event.value}</DemoEvent>
        </List>
      </CatalogExample>
      <CatalogExample label="Member Rows Loading" viewport={{ width: 'full' }}>
        <SidebarPane side="right" parts={milestoneInspectorPanel(inspected, { row: demoRow })} />
      </CatalogExample>
    </>
  );
}

function MilestoneDialogDemo() {
  return (
    <CatalogExample label="Milestone Editor" viewport={{ width: 'full' }}>
      <Button action={MILESTONE_ACTIONS.create.value}>New Milestone…</Button>
      <MilestoneDialog state={workspace.dialog.value} milestones={listing.value.milestones} />
      <DemoEvent>{event.value}</DemoEvent>
    </CatalogExample>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'milestone-list': { catalogExamples: true, Demo: MilestoneWorkspaceDemo, reset },
    'milestone-inspector': { catalogExamples: true, Demo: MilestoneInspectorDemo, reset },
    'milestone-dialog': { catalogExamples: true, Demo: MilestoneDialogDemo, reset },
  },
  wire: (root) =>
    wireMilestones(root, {
      workspace,
      enter: reset,
      inspect: (id) => {
        workspace.select(id);
      },
      showTickets: (id) => {
        event.value = `Opened tickets for ${existing(id)?.title ?? 'the milestone'}.`;
      },
      openTicket: (member) => {
        event.value = `Opened ticket ${member.slug}.`;
      },
      refresh: reset,
    }),
};
