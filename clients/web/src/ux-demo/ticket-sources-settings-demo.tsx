import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketSourcesSettings } from '../components/ticket-sources-settings';
import type { DemoModule } from './demo-module';
import { DEMO_PROJECT_SOURCES } from './fixtures';

export function TicketSourcesSettingsDemo() {
  return (
    <CatalogExample label="Connected Sources">
      <TicketSourcesSettings sources={DEMO_PROJECT_SOURCES} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-sources-settings': { catalogExamples: true, Demo: TicketSourcesSettingsDemo },
  },
};
