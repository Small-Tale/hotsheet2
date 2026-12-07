import { CatalogExample } from '@kerfjs/ui/catalog';

import { CodexHooksNoticeBanner } from '../components/codex-hooks-notice-banner';
import type { DemoModule } from './demo-module';

export function CodexHooksNoticeBannerDemo() {
  return (
    <CatalogExample label="Default">
      <CodexHooksNoticeBanner path=".codex/hooks.json" />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'codex-hooks-notice-banner': { catalogExamples: true, Demo: CodexHooksNoticeBannerDemo },
  },
};
