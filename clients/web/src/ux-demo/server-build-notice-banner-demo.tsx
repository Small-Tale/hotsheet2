import { CatalogExample } from '@kerfjs/ui/catalog';

import { ServerBuildNoticeBanner } from '../components/server-build-notice-banner';
import type { DemoModule } from './demo-module';

export function ServerBuildNoticeBannerDemo() {
  return (
    <CatalogExample label="Busy Server">
      <ServerBuildNoticeBanner detail="The Hot Sheet server running on this machine was started by another host or build and does not match the build this host selected. It is busy with active work; this host will restart it onto its own build when the work finishes. The project stays usable meanwhile." />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'server-build-notice-banner': { catalogExamples: true, Demo: ServerBuildNoticeBannerDemo },
  },
};
