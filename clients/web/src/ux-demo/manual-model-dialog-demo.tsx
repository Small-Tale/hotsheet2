import { CatalogExample } from '@kerfjs/ui/catalog';

import { ManualModelDialog } from '../components/manual-model-dialog';
import type { DemoModule } from './demo-module';

export function ManualModelDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <ManualModelDialog state={{ target: 'settings', providerName: 'Codex', value: 'gpt-5.6-sol-preview' }} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'manual-model-dialog': { catalogExamples: true, Demo: ManualModelDialogDemo },
  },
};
