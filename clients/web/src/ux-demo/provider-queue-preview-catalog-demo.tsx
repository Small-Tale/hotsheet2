import { CatalogExample } from '@kerfjs/ui/catalog';

import type { DemoModule } from './demo-module';
import { DemoWorkerColumns } from './worker-columns-demo';

export function ProviderQueuePreviewCatalogDemo() {
  return (
    <CatalogExample label="Linked GitHub Source" viewport={{ width: 'full', height: 'app', frame: 'solid' }}>
      <DemoWorkerColumns coverage="gaps" />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders; workspace-components-demo.tsx keeps the worker queue's wiring
 * (registered here by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: { 'provider-queue-preview': { catalogExamples: true, Demo: ProviderQueuePreviewCatalogDemo } },
};
