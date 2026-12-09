import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { isContentItemActivation } from '@kerfjs/ui/wire-content-items';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneDraft, MilestoneListing, MilestoneMember, MilestoneSummary } from '../api';
import { assessCompatibility } from '../compatibility';
import { milestoneCard } from '../components/milestone-card';
import { createMilestoneWorkspace } from '../features/milestone-workspace';
import { MILESTONE_SETTINGS_ACTIONS } from '../interaction-attrs/milestone-settings';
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
const pinned = signal<readonly string[]>(['public-beta']);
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
  pinned.value = ['public-beta'];
  listing.value = fixture();
  event.value = '';
  created = 0;
}

/** The milestone demo state the inspector and dialog entries share; this module wires them (HS2-3QQK5Q). */
export const milestonesDemo = { event, installer, listing, reset, workspace };

/**
 * The shared milestone card (HS2-CJF9MW) in its Settings › Milestones host, a Kerf multi-select card
 * list: a pinned, overdue card with a blocked ticket, a plain open card, a closed card, and an unknown
 * one. Each card's title row and due line start on its progress bar's left edge (HS2-C3F826).
 * Clicking a card selects it and its pin toggles. `milestone-settings-demo.tsx` shows the cards
 * wired into the full Settings page, whose own wiring owns cards inside it.
 */
function MilestoneCardDemo() {
  const active = workspace.selectedMilestone(project.id);
  return (
    <CatalogExample label="Milestone Cards" viewport={{ width: 'full' }}>
      <List gap="m">
        <List selectionMode="multiple" ariaLabel="Milestones" gap="xs">
          {listing.value.milestones.map((milestone) =>
            milestoneCard(milestone, active?.id, {
              action: MILESTONE_SETTINGS_ACTIONS.select.value,
              pinned: pinned.value.includes(milestone.id),
              pinAction: MILESTONE_SETTINGS_ACTIONS.pin.value,
            }),
          )}
        </List>
        <DemoEvent>{event.value}</DemoEvent>
      </List>
    </CatalogExample>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'milestone-card': { catalogExamples: true, Demo: MilestoneCardDemo, reset },
  },
  wire: (root) => {
    const lifetime = createScope(),
      settingsPage = (target: HTMLElement) => target.closest('[data-milestone-settings-project]') !== null;
    lifetime.add(
      delegate<HTMLElement>(root, 'click', MILESTONE_SETTINGS_ACTIONS.pin.selector, (_event, target) => {
        const id = target.dataset.settingsMilestone;
        if (!id || settingsPage(target)) return;
        pinned.value = pinned.peek().includes(id)
          ? pinned.peek().filter((item) => item !== id)
          : [...pinned.peek(), id];
      }),
    );
    lifetime.add(
      // The nested pin toggle does not select its card, as in Settings › Milestones.
      delegate<HTMLElement>(root, 'click', MILESTONE_SETTINGS_ACTIONS.select.selector, (event, target) => {
        if (settingsPage(target) || !isContentItemActivation(event, target)) return;
        const id = target.closest<HTMLElement>('[data-settings-card-id]')?.dataset.settingsCardId;
        if (id) workspace.select(id);
      }),
    );
    lifetime.add(
      wireMilestones(root, {
        workspace,
        showTickets: (id) => {
          event.value = `Opened tickets for ${existing(id)?.title ?? 'the milestone'}.`;
        },
        openTicket: (member) => {
          event.value = `Opened ticket ${member.slug}.`;
        },
      }),
    );
    return () => {
      lifetime.dispose();
    };
  },
};
