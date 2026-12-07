import { CatalogExample } from '@kerfjs/ui/catalog';

import { ConnectionStateBanner } from '../components/connection-state-banner';
import { shellEvent } from './app-shell-demo';
import { DemoEvent } from './components/demo-event';
import { type DemoModule } from './demo-module';

export function ConnectionStateBannerDemo() {
  return (
    <>
      <CatalogExample label="Connecting">
        <ConnectionStateBanner state="connecting" detail="Establishing a secure session." />
      </CatalogExample>
      <CatalogExample label="Reconnecting">
        <ConnectionStateBanner state="reconnecting" detail="Showing the latest cached project state." />
      </CatalogExample>
      <CatalogExample label="Offline">
        <ConnectionStateBanner state="offline" detail="Changes will remain local until reconnection." />
      </CatalogExample>
      <CatalogExample label="Incompatible">
        <ConnectionStateBanner state="incompatible" detail="This client requires Hot Sheet Server 2.4 or later." />
      </CatalogExample>
      <CatalogExample label="Authentication">
        <ConnectionStateBanner state="authentication" detail="Your saved credential is no longer accepted." />
        <DemoEvent>{shellEvent.value}</DemoEvent>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-shell-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'connection-state-banner': { catalogExamples: true, Demo: ConnectionStateBannerDemo },
  },
};
