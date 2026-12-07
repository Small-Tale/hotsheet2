import { CatalogExample } from '@kerfjs/ui/catalog';

import { RemoteReconnectingBanner } from '../components/remote-reconnecting-banner';
import type { DemoModule } from './demo-module';

export function RemoteReconnectingBannerDemo() {
  return (
    <CatalogExample label="Default">
      <RemoteReconnectingBanner host="studio" />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'remote-reconnecting-banner': { catalogExamples: true, Demo: RemoteReconnectingBannerDemo },
  },
};
