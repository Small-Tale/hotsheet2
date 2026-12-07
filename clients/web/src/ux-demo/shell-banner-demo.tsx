import { CatalogExample } from '@kerfjs/ui/catalog';

import { ShellBanner } from '../components/shell-banner';
import type { DemoModule } from './demo-module';

export function ShellBannerDemo() {
  return (
    <>
      <CatalogExample label="Info with Trailing Action">
        <ShellBanner
          component="shell-banner-demo"
          tone="info"
          title="Information strip"
          detail="Info tone with a trailing action."
          action={<button type="button">Action</button>}
        />
      </CatalogExample>
      <CatalogExample label="Success with Action Below">
        <ShellBanner
          component="shell-banner-demo"
          tone="success"
          title="Success strip"
          detail="Success tone with the action below the copy."
          actionPlacement="below"
          action={<button type="button">Dismiss</button>}
        />
      </CatalogExample>
      <CatalogExample label="Warning Without Action">
        <ShellBanner
          component="shell-banner-demo"
          tone="warning"
          title="Warning strip"
          detail="Warning tone, no action."
        />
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
    'shell-banner': { catalogExamples: true, Demo: ShellBannerDemo },
  },
};
