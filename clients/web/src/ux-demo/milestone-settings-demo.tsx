import { CatalogExample } from '@kerfjs/ui/catalog';
import { reorderListItems } from '@kerfjs/ui/wire-list-reorder';
import { signal } from 'kerfjs';

import type { MilestoneSettingsListing, MilestoneSummary } from '../api';
import { MilestoneSettings, type MilestoneSettingsProps } from '../components/milestone-settings';
import { createMilestoneSettings, milestoneSettingsKey } from '../features/milestone-settings';
import { wireMilestoneSettings } from '../interactions/milestone-settings';
import type { DemoModule } from './demo-module';

const project = { id: 'milestone-settings-demo', apiPath: '' };
const initial: MilestoneSettingsListing = {
  milestones: [
    { id: 'beta', title: 'Public Beta' },
    { id: 'toolchain', title: 'Toolchain 2.0' },
    { id: 'auth', title: 'Single Sign-On' },
    { id: 'docs', title: 'Documentation Refresh' },
  ],
  pinned_ids: ['beta', 'toolchain'],
};
/** Registry summaries the shared milestone cards draw (HS2-0QGM8S). */
function summary(
  id: string,
  title: string,
  finished: number,
  members: number,
  extra: Partial<MilestoneSummary> = {},
): MilestoneSummary {
  return {
    id,
    title,
    state: 'open',
    named: true,
    duplicate: false,
    ...extra,
    rollup: {
      progress: {
        members,
        not_started: members - finished,
        started: 0,
        awaiting_ci: 0,
        finished,
        completed: finished,
        verified: 0,
        dropped: 0,
        unavailable: [],
      },
      health: extra.state === 'closed' ? 'done' : 'on_track',
      overdue: false,
      risk: [],
      clarity: [],
      open_members: [],
    },
  };
}
const summaries: MilestoneSummary[] = [
  summary('beta', 'Public Beta', 12, 30, { due_on: '2026-12-18' }),
  summary('toolchain', 'Toolchain 2.0', 4, 9),
  summary('auth', 'Single Sign-On', 0, 6, { due_on: '2027-02-01' }),
  summary('docs', 'Documentation Refresh', 8, 8, { state: 'closed' }),
];
const selectedId = signal<string | undefined>(undefined);
let listing = initial;
const state = createMilestoneSettings(() => ({
  milestoneSettings: () => Promise.resolve(listing),
  setMilestonePin: (_project, id, pinned) => {
    const pins = new Set(listing.pinned_ids);
    if (pinned) pins.add(id);
    else pins.delete(id);
    listing = { ...listing, pinned_ids: [...pins] };
    return Promise.resolve(listing);
  },
  moveMilestoneOrder: (_project, move) => {
    listing = {
      ...listing,
      milestones: reorderListItems(listing.milestones, ({ id }) => id, [move.milestone_id], {
        id: move.target_id,
        position: move.placement,
      }),
    };
    return Promise.resolve(listing);
  },
}));
/** The shared order and pins, static, for the SettingsWorkspace demo's Milestones category (HS2-ECXFFG). */
export function milestoneSettingsWorkspaceFixture(): MilestoneSettingsProps {
  return { listing: initial, summaries };
}

function MilestoneSettingsDemo() {
  const props = state.view(project);
  return (
    <>
      <CatalogExample label="Shared Order and Personal Pins" viewport={{ width: 'medium' }}>
        <MilestoneSettings
          {...props}
          listing={props.listing ?? initial}
          summaries={summaries}
          selectedId={selectedId.value}
          closedExpanded
        />
      </CatalogExample>
      <CatalogExample label="No Milestones" viewport={{ width: 'medium' }}>
        <MilestoneSettings listing={{ milestones: [], pinned_ids: [] }} />
      </CatalogExample>
    </>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'milestone-settings': {
      catalogExamples: true,
      Demo: MilestoneSettingsDemo,
      reset: () => {
        listing = initial;
        selectedId.value = undefined;
        void state.refresh(project);
      },
    },
  },
  wire: (root) => {
    void state.refresh(project);
    return wireMilestoneSettings(root, {
      projectKey: () => milestoneSettingsKey(project),
      pin: (id, pinned) => {
        state.pin(project, id, pinned);
      },
      move: (change) => {
        state.move(project, change);
      },
      retry: () => {
        state.retry(project);
      },
      select: (id) => {
        selectedId.value = id;
      },
    });
  },
};
