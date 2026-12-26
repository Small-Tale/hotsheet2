import { CatalogExample } from '@kerfjs/ui/catalog';
import { reorderListItems } from '@kerfjs/ui/wire-list-reorder';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneSettingsListing, MilestoneSummary, SettingProvenance } from '../api';
import { MilestoneSettings, type MilestoneSettingsProps } from '../components/milestone-settings';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { createMilestoneSettings, milestoneSettingsKey } from '../features/milestone-settings';
import { createMilestoneWorkFocus, WORK_FOCUS_KEY } from '../features/milestone-work-focus';
import {
  MILESTONE_SETTINGS_PAGE,
  openMilestoneCardMenu,
  wireMilestoneSettings,
} from '../interactions/milestone-settings';
import type { DemoModule } from './demo-module';

const project = { id: 'milestone-settings-demo', apiPath: '' };
const initial: MilestoneSettingsListing = {
  milestones: [
    { id: '0000000001', title: 'Public Beta' },
    { id: '0000000002', title: 'Toolchain 2.0' },
    { id: '0000000003', title: 'Single Sign-On' },
    { id: '0000000004', title: 'Documentation Refresh' },
  ],
  pinned_ids: ['0000000001', '0000000002'],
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
  summary('0000000001', 'Public Beta', 12, 30, { due_on: '2026-12-18' }),
  summary('0000000002', 'Toolchain 2.0', 4, 9),
  summary('0000000003', 'Single Sign-On', 0, 6, { due_on: '2027-02-01' }),
  summary('0000000004', 'Documentation Refresh', 8, 8, { state: 'closed' }),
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
// Use the real settings controller and valid synthetic registry IDs in the interactive specimen.
let focused = ['0000000001', '0000000004'];
const provenance = (): SettingProvenance => ({
  key: WORK_FOCUS_KEY,
  scopes: ['shared'],
  default_scope: 'shared',
  effective: focused,
  source: 'shared',
  layers: { global: null, shared: focused, local: null },
  built_in: [],
});
const workFocus = createMilestoneWorkFocus(
  () => ({
    settingsProvenance: () => Promise.resolve([provenance()]),
    saveSettingScope: (_checkout, _key, _scope, ids) => {
      focused = [...(ids as string[])];
      return Promise.resolve(provenance());
    },
  }),
  () => undefined,
);

/** The shared order and pins, static, for the SettingsWorkspace demo's Milestones category (HS2-ECXFFG). */
export function milestoneSettingsWorkspaceFixture(): MilestoneSettingsProps {
  return { listing: initial, summaries };
}

function MilestoneSettingsDemo() {
  const props = state.view(project);
  return (
    <>
      <CatalogExample label="Shared AI Work Focus Recovery, Order and Personal Pins" viewport={{ width: 'medium' }}>
        <MilestoneSettings
          {...props}
          listing={props.listing ?? initial}
          summaries={summaries}
          workFocus={workFocus.view(project, summaries)}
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
        focused = ['0000000001', '0000000004'];
        workFocus.discard(project);
        void workFocus.refresh(project);
        void state.refresh(project);
      },
    },
  },
  wire: (root) => {
    void state.refresh(project);
    void workFocus.refresh(project);
    const scope = createScope();
    // HS2-S0AC2V: the production toolbar route, where a host's workspace toolbar "…" opens the selected
    // card's own menu below itself.
    scope.add(
      wireSettingsSelection(root, {
        items: () => [],
        selection: () => ({ ids: selectedId.value === undefined ? [] : [selectedId.value] }),
        select: () => undefined,
        openMenu: (_page, at) => {
          if (selectedId.value !== undefined)
            openMilestoneCardMenu(root, milestoneSettingsKey(project), selectedId.value, at);
        },
        currentPage: () => MILESTONE_SETTINGS_PAGE,
      }),
    );
    scope.add(
      wireMilestoneSettings(root, {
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
        workFocus: {
          edit: (ids) => {
            workFocus.edit(project, ids);
          },
          apply: () => {
            void workFocus.apply(project, summaries);
          },
          discard: () => {
            workFocus.discard(project);
          },
          repair: () => {
            workFocus.repair(project, summaries);
          },
          retry: () => {
            void workFocus.refresh(project);
          },
        },
        select: (id) => {
          selectedId.value = id;
        },
      }),
    );
    return () => {
      scope.dispose();
    };
  },
};
