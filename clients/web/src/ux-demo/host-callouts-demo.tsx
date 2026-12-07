import { CatalogExample } from '@kerfjs/ui/catalog';

import { HostCallouts } from '../components/host-callouts';
import type { DemoModule } from './demo-module';
import { DEMO_HOST_CALLOUTS } from './project-sidebar-demo';

/** Host threshold callouts as Host Stats shows them under its host header (HS2-NJE8DW). */
export function HostCalloutsDemo() {
  return (
    <>
      <CatalogExample label="Warning and Critical" viewport={{ width: 'sidebar' }}>
        <HostCallouts callouts={DEMO_HOST_CALLOUTS} />
      </CatalogExample>
      <CatalogExample label="One Warning" viewport={{ width: 'sidebar' }}>
        <HostCallouts callouts={DEMO_HOST_CALLOUTS.slice(0, 1)} />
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
    'host-callouts': { catalogExamples: true, Demo: HostCalloutsDemo },
  },
};
