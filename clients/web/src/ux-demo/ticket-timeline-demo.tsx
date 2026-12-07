import { CatalogExample } from '@kerfjs/ui/catalog';

import { BulkTicketDialog } from '../components/bulk-ticket-dialog';
import { TicketTimeline } from '../components/ticket-timeline';
import { timelineMilestoneDemoFields, timelineScheduleDemo } from './bulk-ticket-dialog-demo';
import type { DemoModule } from './demo-module';

export function TicketTimelineDemo() {
  return (
    <>
      <CatalogExample
        label="Interactive"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline milestoneFields={timelineMilestoneDemoFields()} />
        <BulkTicketDialog state={timelineScheduleDemo.value} />
      </CatalogExample>
      <CatalogExample
        label="With AI Usage"
        note="Elapsed time follows the time column; tokens and models align with each step name. Usage by model and in total sits under the rail (HS2-ZA7W6E, HS2-J14225, HS2-XQTCBA)."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline
          usage={[
            { label: 'opus', value: '176K tokens · ≈$1.52' },
            { label: 'sonnet', value: '38K tokens · ≈$0.32' },
            { label: 'Total', value: '214K tokens · ≈$1.84' },
          ]}
          entries={[
            { id: 'created', time: '2h ago', title: 'Ticket created', durationToNext: '48m', emphasized: true },
            {
              id: 'analyzing',
              time: '1h ago',
              title: 'Analyzing',
              durationToNext: '12m',
              usageToNext: '38K tokens · opus',
              emphasized: true,
            },
            {
              id: 'working',
              time: '58m ago',
              title: 'Working',
              durationToNext: '41m',
              usageToNext: '162K tokens · opus, sonnet',
              emphasized: true,
            },
            {
              id: 'testing',
              time: '17m ago',
              title: 'Initial testing',
              usageToNext: '14K tokens · sonnet',
              emphasized: true,
            },
          ]}
        />
      </CatalogExample>
      <CatalogExample
        label="Work Under Way"
        note="While a worker holds the ticket, the last stage shows a spinner and its time left; each step's bar is its share of the estimated total (HS2-ST6RN1, HS2-TE86WX)."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline
          entries={[
            {
              id: 'created',
              time: '45m ago',
              title: 'Ticket created',
              durationToNext: '5m',
              emphasized: true,
              share: { start: 0, size: 5 / 60 },
            },
            {
              id: 'analyzing',
              time: '40m ago',
              title: 'Analyzing',
              durationToNext: '30m',
              emphasized: true,
              share: { start: 5 / 60, size: 30 / 60 },
            },
            {
              id: 'working',
              time: '10m ago',
              title: 'Working',
              emphasized: true,
              inProgress: { label: '~15m left', title: 'This phase typically takes about 25m' },
              share: { start: 35 / 60, size: 10 / 60, estimate: 15 / 60 },
            },
          ]}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from ticket-metadata-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-timeline': { catalogExamples: true, Demo: TicketTimelineDemo },
  },
};
