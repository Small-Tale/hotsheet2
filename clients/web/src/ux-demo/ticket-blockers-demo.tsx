import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketBlockers } from '../components/ticket-blockers';
import type { DemoModule } from './demo-module';

/** The Info tab's Blocked By section: open, done, and unavailable blockers, an empty section, and an unsupported source (HS2-CHH28E). */
export function TicketBlockersDemo() {
  const viewport = { width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true } as const;
  return (
    <>
      <CatalogExample label="Blockers" viewport={viewport}>
        <TicketBlockers
          slug="HS2-29MDFH"
          availability={{ enabled: true }}
          rows={[
            {
              nativeId: 'open',
              reference: '@hotsheet2/hs2-git:open',
              slug: 'HS2-8WG3W9',
              title: 'Measure render cost after the stability fix',
              state: 'open',
            },
            {
              nativeId: 'done',
              reference: '@hotsheet2/hs2-git:done',
              slug: 'HS2-4QK2PA',
              title: 'Land the shared list virtualization',
              state: 'done',
            },
            { nativeId: '01JZZZZZZZZZZZZZZZZZZZZZZZ', reference: '@hotsheet2/hs2-git:missing', state: 'unavailable' },
          ]}
        />
      </CatalogExample>
      <CatalogExample label="Removing" viewport={viewport}>
        <TicketBlockers
          slug="HS2-29MDFH"
          availability={{ enabled: true }}
          removing={['open']}
          rows={[
            {
              nativeId: 'open',
              reference: '@hotsheet2/hs2-git:open',
              slug: 'HS2-8WG3W9',
              title: 'Measure render cost after the stability fix',
              state: 'open',
            },
          ]}
        />
      </CatalogExample>
      <CatalogExample label="No Blockers" viewport={viewport}>
        <TicketBlockers slug="HS2-29MDFH" availability={{ enabled: true }} rows={[]} />
      </CatalogExample>
      <CatalogExample label="Unsupported Source" viewport={viewport}>
        <TicketBlockers
          slug="GH-42"
          availability={{
            enabled: false,
            disabledReason: 'GitHub Issues tickets cannot record blocking dependencies.',
          }}
          rows={[]}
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
    'ticket-blockers': { catalogExamples: true, Demo: TicketBlockersDemo },
  },
};
