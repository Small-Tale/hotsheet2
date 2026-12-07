import { CatalogExample } from '@kerfjs/ui/catalog';

import type { RepositorySizeReport } from '../api';
import { RepositorySizeBanner } from '../components/repository-size-banner';
import type { DemoModule } from './demo-module';
import { repositorySizeDemoState } from './repository-size-demo';

function readyReport(name: string): RepositorySizeReport | undefined {
  const state = repositorySizeDemoState(name);
  return state.status === 'ready' ? state.report : undefined;
}

/** The project shell strip shown while a repository is over a GitHub limit (HS2-P1GYWH). */
export function RepositorySizeBannerDemo() {
  return (
    <>
      <CatalogExample
        label="Over Soft Limit"
        note="Shown above the project workspace once the project's repository size has loaded. Dismiss hides it for this level until the project reopens."
        viewport={{ width: 'full' }}
      >
        {RepositorySizeBanner({ report: readyReport('warning'), projectId: 'hotsheet2-1a2b3c' })}
      </CatalogExample>
      <CatalogExample
        label="Over Hard Limit"
        note="A warning dismissed earlier shows again when the repository crosses the hard limit."
        viewport={{ width: 'full' }}
      >
        {RepositorySizeBanner({ report: readyReport('critical'), dismissed: 'warning', projectId: 'hotsheet2-1a2b3c' })}
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from repository-size-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'repository-size-banner': { catalogExamples: true, Demo: RepositorySizeBannerDemo } },
};
