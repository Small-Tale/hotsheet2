import { CatalogExample } from '@kerfjs/ui/catalog';

import { ProjectSetupWarningBanner } from '../components/project-setup-warning-banner';
import type { DemoModule } from './demo-module';

export function ProjectSetupWarningBannerDemo() {
  return (
    <CatalogExample label="Default">
      <ProjectSetupWarningBanner detail="The development Hot Sheet CLI does not match the current setup templates and may overwrite newer project guidance. Run cargo build -p hotsheet-cli, then reopen the project. No setup files were changed." />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'project-setup-warning-banner': { catalogExamples: true, Demo: ProjectSetupWarningBannerDemo },
  },
};
