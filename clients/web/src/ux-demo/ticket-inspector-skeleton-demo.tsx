import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketInspectorSkeleton } from '../components/ticket-inspector-skeleton';
import type { DemoModule } from './demo-module';

export function TicketInspectorSkeletonDemo() {
  return (
    <CatalogExample label="Loading">
      <TicketInspectorSkeleton slug="HS2-4J50K3" collapseControl />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from workspace-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-inspector-skeleton': { catalogExamples: true, Demo: TicketInspectorSkeletonDemo },
  },
};
