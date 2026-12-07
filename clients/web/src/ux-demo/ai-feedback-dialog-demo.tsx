import { CatalogExample } from '@kerfjs/ui/catalog';

import { AiFeedbackDialog } from '../components/ai-feedback-dialog';
import type { DemoModule } from './demo-module';

export function AiFeedbackDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <AiFeedbackDialog
        state={{
          ticketId: 'HS2-DEMO01',
          target: 'note:example',
          rating: 'not_helpful',
          rater: 'demo',
          explanation: 'Please explain the failed step and suggest a smaller fix.',
          revising: false,
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ai-feedback-dialog': { catalogExamples: true, Demo: AiFeedbackDialogDemo },
  },
};
