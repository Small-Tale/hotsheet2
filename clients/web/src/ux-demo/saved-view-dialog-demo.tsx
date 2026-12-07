import { CatalogExample } from '@kerfjs/ui/catalog';

import { SavedViewDialog } from '../components/saved-view-dialog';
import type { DemoModule } from './demo-module';
import { savedViewDemoSearchModel, ticketSearchDemoHelpIsOpen } from './ticket-search-field-demo';

export function SavedViewDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <SavedViewDialog
        open
        mode="create"
        name="Blocked bugs"
        searchModel={savedViewDemoSearchModel}
        helpOpen={ticketSearchDemoHelpIsOpen('saved-view-query')}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'saved-view-dialog': { catalogExamples: true, Demo: SavedViewDialogDemo },
  },
};
