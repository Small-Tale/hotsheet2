import { CatalogExample } from '@kerfjs/ui/catalog';
import { signal } from 'kerfjs';

import { MilestoneFocusStrip } from '../components/milestone-focus-strip';
import { wireMilestoneFocus } from '../interactions/milestone-focus';
import {
  effectiveMilestoneFocus,
  type FocusMilestone,
  focusMilestones,
  type MilestoneFocus,
  milestoneFocusChoices,
  type MilestoneFocusView,
} from '../milestone-focus';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';

// Each example is its own project, so each strip is its own radio group sharing one demo focus.
const UNPINNED_PROJECT = 'milestone-focus-demo-unpinned';
const FITTING_PROJECT = 'milestone-focus-demo-fitting';
const SCROLLING_PROJECT = 'milestone-focus-demo-scrolling';
const ARCHIVE_PROJECT = 'milestone-focus-demo-archive';
/** The view each example's strip focuses (HS2-FTX6RC). */
const demoViews: Record<string, MilestoneFocusView> = {
  [UNPINNED_PROJECT]: 'all',
  [FITTING_PROJECT]: 'all',
  [SCROLLING_PROJECT]: 'all',
  [ARCHIVE_PROJECT]: 'archive',
};

/** Synthetic milestones, deliberately listed out of order: the strip sorts latest due first. */
export const demoFocusMilestones: readonly FocusMilestone[] = [
  { id: 'stable', title: '1.0 Stable', due_on: '2030-03-01', state: 'open' },
  { id: 'beta-2', title: 'Public Beta 2', due_on: '2029-11-15', state: 'open' },
  { id: 'next', title: '1.1', due_on: '2030-06-01', state: 'open' },
  { id: 'later', title: '1.2', due_on: '2030-09-01', state: 'open' },
  { id: 'beta-3', title: 'Public Beta 3', due_on: '2030-01-10', state: 'open' },
  { id: 'shipped', title: 'Public Beta 1', due_on: '2029-08-01', state: 'closed' },
];
const queuePins = focusMilestones(
  demoFocusMilestones,
  demoFocusMilestones.map(({ id }) => id),
  'all',
);
// HS2-P7VXRC: with no pins the strip still shows the three open milestones due soonest, without Pinned.
const noPins = focusMilestones(demoFocusMilestones, [], 'all');
const fewPins = focusMilestones(demoFocusMilestones, ['later'], 'all');
// HS2-FTX6RC: Archive, Trash and custom views keep a closed pinned milestone, which Queue leaves out.
const archivePins = focusMilestones(demoFocusMilestones, ['later', 'shipped'], 'archive');

const focus = signal<MilestoneFocus>('all');
const event = signal('Choose a focus.');

function MilestoneFocusStripDemo() {
  const value = effectiveMilestoneFocus(focus.value, queuePins);
  return (
    <>
      <CatalogExample
        label="No Pins"
        note="Without pins the strip shows All and the three open milestones due soonest, latest due date first. Pinned appears only once something is pinned."
        viewport={{ width: 'full' }}
      >
        <MilestoneFocusStrip
          projectId={UNPINNED_PROJECT}
          view="all"
          value={effectiveMilestoneFocus(focus.value, noPins)}
          choices={milestoneFocusChoices(noPins)}
        />
      </CatalogExample>
      <CatalogExample
        label="Centered While It Fits"
        note="All, Pinned, the three open milestones due soonest, and each open pinned milestone, latest due date first. A closed pin is left out of Queue."
        viewport={{ width: 'full' }}
      >
        <MilestoneFocusStrip
          projectId={FITTING_PROJECT}
          view="all"
          value={effectiveMilestoneFocus(focus.value, fewPins)}
          choices={milestoneFocusChoices(fewPins)}
        />
      </CatalogExample>
      <CatalogExample
        label="Scrolling From the Leading Edge"
        note="Too wide for a phone, the strip stays one row, starts at its leading edge, and scrolls sideways."
        viewport={{ width: 'compact' }}
      >
        <MilestoneFocusStrip
          projectId={SCROLLING_PROJECT}
          view="all"
          value={value}
          choices={milestoneFocusChoices(queuePins)}
        />
      </CatalogExample>
      <CatalogExample
        label="Archive Keeps Closed Pins"
        note="Archive, Trash, and custom views can hold finished tickets, so a closed pinned milestone keeps its choice there. Each view remembers its own choice."
        viewport={{ width: 'full' }}
      >
        <MilestoneFocusStrip
          projectId={ARCHIVE_PROJECT}
          view="archive"
          value={effectiveMilestoneFocus(focus.value, archivePins)}
          choices={milestoneFocusChoices(archivePins)}
        />
      </CatalogExample>
      <DemoEvent>{event.value}</DemoEvent>
    </>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'milestone-focus-strip': {
      catalogExamples: true,
      stackWidth: 'full',
      Demo: MilestoneFocusStripDemo,
      reset: () => {
        focus.value = 'all';
        event.value = 'Choose a focus.';
      },
    },
  },
  wire: (root) => {
    const choose = (next: MilestoneFocus) => {
      focus.value = next;
      event.value = `Focus: ${next}`;
    };
    const disposers = Object.entries(demoViews).map(([id, view]) =>
      wireMilestoneFocus(root, { projectId: () => id, view: () => view, choose }),
    );
    return () => {
      for (const dispose of disposers) dispose();
    };
  },
};
