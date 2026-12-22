import { CatalogExample } from '@kerfjs/ui/catalog';

import type { DemoModule } from './demo-module';
import { DemoWorkerColumns } from './worker-columns-demo';

/** Wide and phone specimens use the same production WorkerColumns component. */
export function WorkerColumnsCatalogDemo() {
  return (
    <>
      <CatalogExample label="Wide" viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}>
        <DemoWorkerColumns />
      </CatalogExample>
      <CatalogExample label="Phone" viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}>
        <DemoWorkerColumns layout="paged" />
      </CatalogExample>
      {/* HS2-7WE7CQ: a failed read in the banner; unsupported and unobserved sources in the disclosure. */}
      <CatalogExample
        label="Coverage Gaps"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns coverage="gaps" />
      </CatalogExample>
      {/* HS2-S76HW1: a tripped circuit breaker beside a red batch with its CI run and follow-up. */}
      <CatalogExample
        label="Batch Integration"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns batches />
      </CatalogExample>
      <CatalogExample
        label="Starving Tickets"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns starvation />
      </CatalogExample>
      <CatalogExample
        label="Starving Tickets on Phone"
        viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns layout="paged" starvation />
      </CatalogExample>
      <CatalogExample
        label="AI Work Focus"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns workFocus />
      </CatalogExample>
      <CatalogExample
        label="AI Work Focus on Phone"
        viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns layout="paged" workFocus />
      </CatalogExample>
      {/* HS2-CPBSG9: the status strip's past-workers toggle; pressing it adds the past columns. */}
      <CatalogExample
        label="Past Workers"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns past />
      </CatalogExample>
      {/* HS2-15VJSS: a scheduled train waiting with a green tip; a command-only train whose Depart Now opens a
          departure; an open departure blocked by a red staged tip. */}
      <CatalogExample
        label="Release Train Scheduled"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns train="scheduled" />
      </CatalogExample>
      <CatalogExample
        label="Release Train on Command"
        viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns layout="paged" train="command" />
      </CatalogExample>
      <CatalogExample
        label="Release Train Blocked"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns train="red" />
      </CatalogExample>
      <CatalogExample
        label="System Columns Without Workers"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <DemoWorkerColumns showWorkers={false} />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders; workspace-components-demo.tsx keeps the worker queue's wiring
 * (registered here by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: { 'worker-columns': { catalogExamples: true, Demo: WorkerColumnsCatalogDemo } },
};
