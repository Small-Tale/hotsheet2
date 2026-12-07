import { CatalogExample } from '@kerfjs/ui/catalog';

import { SourceStaleNoticeBanner } from '../components/source-stale-notice-banner';
import type { DemoModule } from './demo-module';

export function SourceStaleNoticeBannerDemo() {
  return (
    <CatalogExample label="Newer Local Source">
      <SourceStaleNoticeBanner />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'source-stale-notice-banner': { catalogExamples: true, Demo: SourceStaleNoticeBannerDemo },
  },
};
