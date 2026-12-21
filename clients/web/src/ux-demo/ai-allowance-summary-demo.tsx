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
      <CatalogExample
        label="Accounts, Stale, Unavailable, Not Reported, and Not Supported"
        viewport={{ width: 'sidebar' }}
      >
        <AiAllowanceSummary {...demoAllowances('edge')} />
      </CatalogExample>
      <CatalogExample
        label="Claude Code Session Windows"
        note="The newest bound Claude Code session's status-line windows, named apart from any account (HS2-6Q98HJ)."
        viewport={{ width: 'sidebar' }}
      >
        <AiAllowanceSummary {...demoAllowances('session')} />
      </CatalogExample>
      <CatalogExample label="Named Native Profiles" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('named-profiles')} />
      </CatalogExample>
      <CatalogExample label="No Claude Code Session Reported" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('session-unreported')} />
      </CatalogExample>
      <CatalogExample label="Only Unsupported Providers" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary providers={[]} unsupported={['Claude Code', 'Opencode', 'Grok']} />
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
