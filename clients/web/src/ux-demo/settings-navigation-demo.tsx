import { CatalogExample } from '@kerfjs/ui/catalog';

import { SettingsNavigation } from '../components/settings-navigation';
import type { DemoModule } from './demo-module';

export function SettingsNavigationDemo() {
  return (
    <>
      <CatalogExample label="Interactive" viewport={{ width: 'sidebar' }}>
        <SettingsNavigation selected="guidance" collapseControl />
      </CatalogExample>
      {/* Pairing requests waiting for approval count on Devices (HS2-BZHMEV). */}
      <CatalogExample label="Pairing Requests Waiting" viewport={{ width: 'sidebar' }}>
        <SettingsNavigation selected="general" pairingRequests={2} collapseControl />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'settings-navigation': { catalogExamples: true, Demo: SettingsNavigationDemo },
  },
};
