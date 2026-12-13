import { CatalogExample } from '@kerfjs/ui/catalog';

import { ClientUpdateNoticeBanner } from '../components/client-update-notice-banner';
import type { DemoModule } from './demo-module';

export function ClientUpdateNoticeBannerDemo() {
  return (
    <>
      <CatalogExample label="Newer Client Available">
        <ClientUpdateNoticeBanner />
      </CatalogExample>
      <CatalogExample label="Incompatible Server Protocol">
        <ClientUpdateNoticeBanner rebuildServerName="Studio Mac" />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'client-update-notice-banner': { catalogExamples: true, Demo: ClientUpdateNoticeBannerDemo },
  },
};
