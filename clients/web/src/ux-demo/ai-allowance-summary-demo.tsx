import { CatalogExample } from '@kerfjs/ui/catalog';

import { AiAllowanceSummary } from '../components/ai-allowance-summary';
import type { DemoModule } from './demo-module';
import { demoAllowances } from './host-stats-page-demo';

/** The AI allowances readout on its own: every state the Host Stats page can show (HS2-DWH09K). */
export function AiAllowanceSummaryDemo() {
  return (
    <>
      <CatalogExample label="Windows, Limits, and Credits" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('normal')} />
      </CatalogExample>
      <CatalogExample label="Accounts, Stale, Unavailable, and Not Reported" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('edge')} />
      </CatalogExample>
      <CatalogExample label="Before the First Reading" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary />
      </CatalogExample>
      <CatalogExample label="No Readings" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary providers={[]} />
      </CatalogExample>
      <CatalogExample label="Read Failed" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary error="The server did not answer." />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders, split from host-stats-page-demo.tsx (HS2-X1083M: one entry per module). */
export const demoModule: DemoModule = {
  entries: {
    'ai-allowance-summary': { catalogExamples: true, Demo: AiAllowanceSummaryDemo },
  },
};
