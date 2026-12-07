import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketStatusMenu } from '../components/ticket-status-menu';
import type { DemoModule } from './demo-module';
import { statusMenuDemoStartedPhase, statusMenuDemoStatus } from './ticket-metadata-demo';

export function TicketStatusMenuDemo() {
  return (
    <>
      <CatalogExample align="glyph" label="Status" rootAttributes={{ 'data-status-menu-demo': '' }}>
        <TicketStatusMenu
          value={statusMenuDemoStatus.value}
          startedPhase={statusMenuDemoStartedPhase.value || undefined}
          canEditStartedPhase
        />
      </CatalogExample>
      <CatalogExample align="glyph" label="Read-Only Provider">
        <TicketStatusMenu value="started" startedPhase="final_testing" disabled />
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
    'ticket-status-menu': { catalogExamples: true, Demo: TicketStatusMenuDemo },
  },
};
