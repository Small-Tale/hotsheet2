import { CatalogExample } from '@kerfjs/ui/catalog';
import { reorderListItems } from '@kerfjs/ui/wire-list-reorder';

import type { MilestoneSettingsListing } from '../api';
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
  return { listing: initial };
}

function MilestoneSettingsDemo() {
  const props = state.view(project);
  return (
    <>
      <CatalogExample label="Shared Order and Personal Pins" viewport={{ width: 'medium' }}>
        <MilestoneSettings {...props} listing={props.listing ?? initial} />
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
    });
  },
};
