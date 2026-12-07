import { CatalogExample } from '@kerfjs/ui/catalog';

import { AccountsSettings } from '../components/accounts-settings';
import type { DemoModule } from './demo-module';
import { DEMO_ACCOUNTS } from './fixtures';

export function AccountsSettingsDemo() {
  return (
    <>
      <CatalogExample label="Signed-In Accounts">
        <AccountsSettings accounts={DEMO_ACCOUNTS} signingOut={undefined} />
      </CatalogExample>
      <CatalogExample label="Server Unreachable">
        <AccountsSettings accounts={[]} error="Could not reach the Hot Sheet server." />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'accounts-settings': { catalogExamples: true, Demo: AccountsSettingsDemo },
  },
};
