import { CatalogExample } from '@kerfjs/ui/catalog';

import { AppEmptyState } from '../components/app-empty-state';
import { AppMessageState } from '../components/app-message-state';
import { ProjectOpeningState } from '../components/project-opening-state';
import { ProjectRestoreState } from '../components/project-restore-state';
import type { DemoModule } from './demo-module';

export function AppEmptyStateDemo() {
  return (
    <>
      <CatalogExample label="No Project Open">
        <AppEmptyState />
      </CatalogExample>
      <CatalogExample label="Restoring">
        <ProjectRestoreState />
      </CatalogExample>
      <CatalogExample label="Opening Project">
        <ProjectOpeningState name="alpha" />
      </CatalogExample>
      <CatalogExample label="Message">
        <AppMessageState title="Project unavailable" message="Open another project to continue working." />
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
    'app-empty-state': { catalogExamples: true, Demo: AppEmptyStateDemo },
  },
};
