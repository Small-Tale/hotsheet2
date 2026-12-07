import { CatalogExample } from '@kerfjs/ui/catalog';

import { BootFailureScreen } from '../components/boot-failure-screen';
import type { DemoModule } from './demo-module';

/** Synthetic causes in the shapes `bootFailureMessage` produces; no customer content. */
const SHORT_CAUSE = 'TypeError: Failed to fetch dynamically imported module';
const LONG_CAUSE =
  'Error: The Hot Sheet server answered 503 for /api/projects while it was still starting; the request id was 7f3c2a9e-0b1d-4c55-9e7a-31b2c4d5e6f7 and the retry budget of 5 attempts ran out';

export const demoModule: DemoModule = {
  entries: {
    'boot-failure-screen': {
      catalogExamples: true,
      Demo: () => (
        <>
          <CatalogExample label="Start Failed" viewport={{ width: 'full', height: 'tall' }}>
            <BootFailureScreen message={SHORT_CAUSE} />
          </CatalogExample>
          {/* A long, unbroken cause wraps inside the open Technical Details (HS2-C10P75). */}
          <CatalogExample label="Technical Details Open" viewport={{ width: 'full', height: 'tall' }}>
            <BootFailureScreen message={LONG_CAUSE} detailsOpen />
          </CatalogExample>
        </>
      ),
    },
  },
};
