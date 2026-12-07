import { CatalogExample } from '@kerfjs/ui/catalog';

import { ProviderSetupForm } from '../components/provider-setup-form';
import type { DemoModule } from './demo-module';

export function ProviderSetupFormDemo() {
  return (
    <CatalogExample label="GitHub, Authorized">
      <ProviderSetupForm
        kind="github"
        defaultChoice
        auth={{
          session: 'demo',
          userCode: 'ABCD-EFGH',
          verificationUri: 'https://github.com/login/device',
          state: 'authorized',
          repositories: ['small-tale/hotsheet2'],
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'provider-setup-form': { catalogExamples: true, Demo: ProviderSetupFormDemo },
  },
};
