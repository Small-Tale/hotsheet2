import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketGroupOperationBanner } from '../components/ticket-group-operation-banner';
import type { DemoModule } from './demo-module';

/** The banner a running group merge or delete shows (HS2-GXKX1Q). */
export function TicketGroupOperationBannerDemo() {
  return (
    <>
      <CatalogExample label="Merge Running" viewport={{ width: 'full' }}>
        {TicketGroupOperationBanner({
          operation: { projectId: 'demo', title: 'Merging Launch readiness into Design system' },
        })}
      </CatalogExample>
      <CatalogExample label="Delete Running" viewport={{ width: 'full' }}>
        {TicketGroupOperationBanner({ operation: { projectId: 'demo', title: 'Deleting Research' } })}
      </CatalogExample>
      {/* HS2-1S8MTK: one group change runs at a time, so another project's shell shows it too. */}
      <CatalogExample label="Running in Another Project" viewport={{ width: 'full' }}>
        {TicketGroupOperationBanner({
          operation: { projectId: 'alpha', projectName: 'Alpha', title: 'Deleting 5 groups' },
          projectId: 'demo',
        })}
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from ticket-group-settings-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'ticket-group-operation-banner': { catalogExamples: true, Demo: TicketGroupOperationBannerDemo } },
};
