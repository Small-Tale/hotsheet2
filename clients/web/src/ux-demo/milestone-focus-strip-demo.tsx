import { CatalogExample } from '@kerfjs/ui/catalog';
import { signal } from 'kerfjs';

import { MilestoneFocusStrip } from '../components/milestone-focus-strip';
import { wireMilestoneFocus } from '../interactions/milestone-focus';
import {
  effectiveMilestoneFocus,
  type FocusMilestone,
  type MilestoneFocus,
  milestoneFocusChoices,
  pinnedFocusMilestones,
} from '../milestone-focus';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';

// Each example is its own project, so each strip is its own radio group sharing one demo focus.
const FITTING_PROJECT = 'milestone-focus-demo-fitting';
const SCROLLING_PROJECT = 'milestone-focus-demo-scrolling';

/** Synthetic pinned milestones, deliberately listed out of order: the strip sorts latest due first. */
export const demoFocusMilestones: readonly FocusMilestone[] = [
  { id: 'stable', title: '1.0 Stable', due_on: '2030-03-01', state: 'open' },
  { id: 'beta-2', title: 'Public Beta 2', due_on: '2029-11-15', state: 'open' },
  { id: 'next', title: '1.1', due_on: '2030-06-01', state: 'open' },
  { id: 'later', title: '1.2', due_on: '2030-09-01', state: 'open' },
  { id: 'beta-3', title: 'Public Beta 3', due_on: '2030-01-10', state: 'open' },
  { id: 'shipped', title: 'Public Beta 1', due_on: '2029-08-01', state: 'closed' },
];
const queuePins = pinnedFocusMilestones(
  demoFocusMilestones,
  demoFocusMilestones.map(({ id }) => id),
  'all',
);
const fewPins = queuePins.slice(0, 2);

const focus = signal<MilestoneFocus>('all');
const event = signal('Choose a focus.');

function MilestoneFocusStripDemo() {
  const value = effectiveMilestoneFocus(focus.value, queuePins);
  return (
    <>
      <CatalogExample
        label="Centered While It Fits"
        note="All, Pinned, and each open pinned milestone, latest due date first. A closed pin is left out of Queue."
        viewport={{ width: 'full' }}
      >
        <MilestoneFocusStrip
          projectId={FITTING_PROJECT}
          value={effectiveMilestoneFocus(focus.value, fewPins)}
          choices={milestoneFocusChoices(fewPins)}
        />
      </CatalogExample>
      <CatalogExample
        label="Scrolling From the Leading Edge"
        note="Too wide for a phone, the strip stays one row, starts at its leading edge, and scrolls sideways."
        viewport={{ width: 'compact' }}
      >
        <MilestoneFocusStrip projectId={SCROLLING_PROJECT} value={value} choices={milestoneFocusChoices(queuePins)} />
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
    const disposers = [FITTING_PROJECT, SCROLLING_PROJECT].map((id) =>
      wireMilestoneFocus(root, { projectId: () => id, choose }),
    );
    return () => {
      for (const dispose of disposers) dispose();
    };
  },
};
