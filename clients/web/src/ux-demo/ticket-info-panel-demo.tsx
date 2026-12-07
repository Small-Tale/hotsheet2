import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketInfoPanel } from '../components/ticket-info-panel';
import { readerFeedbackChoiceSelections, SIDEBAR_FEEDBACK_DETAILS } from './content-components-demo';
import type { DemoModule } from './demo-module';

export function TicketInfoPanelDemo() {
  return (
    <>
      <CatalogExample
        label="Loaded"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel
          status="started"
          priority="high"
          category="feature"
          tags={['client', 'ux']}
          details={
            '## Implementation notes\n\nBuild the reusable metadata and details presentation independently from the inspector shell.'
          }
          blockedReason="Waiting for final design review."
          notes={[
            {
              id: 'review',
              kind: 'regular',
              author: 'Claude',
              time: '10 minutes ago',
              body: 'The metadata and notes now share the inspector’s controlled state.',
            },
          ]}
          providerName="Hot Sheet Git"
          updatedLabel="Updated 2 minutes ago"
        />
      </CatalogExample>
      <CatalogExample
        label="Sidebar Description Feedback Choices (HS2-0MET3B)"
        note="A description marked FEEDBACK NEEDED: selectable groups inside the click-to-edit Details surface."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel
          status="started"
          priority="default"
          category="task"
          tags={[]}
          details={SIDEBAR_FEEDBACK_DETAILS}
          feedbackNeeded
          feedbackChoiceSelections={readerFeedbackChoiceSelections.value}
          providerName="Hot Sheet Git"
          updatedLabel="Updated 5 minutes ago"
        />
      </CatalogExample>
      <CatalogExample
        label="Placeholder"
        note="The value-free loading state the inspector skeleton composes."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel placeholder />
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
    'ticket-info-panel': { catalogExamples: true, Demo: TicketInfoPanelDemo },
  },
};
