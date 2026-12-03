import { CatalogExample } from '@kerfjs/ui/catalog';

import { DemoWorkerColumns } from './worker-columns-demo';

export function ProviderQueuePreviewCatalogDemo() {
  return (
    <CatalogExample label="Linked GitHub Source" viewport={{ width: 'full', height: 'app', frame: 'solid' }}>
      <DemoWorkerColumns coverage="gaps" />
    </CatalogExample>
  );
}
