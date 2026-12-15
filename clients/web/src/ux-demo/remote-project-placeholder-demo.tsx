import { CatalogExample } from '@kerfjs/ui/catalog';

import { RemoteProjectPlaceholder } from '../components/remote-project-placeholder';
import type { DemoModule } from './demo-module';

/** The remembered remote tab's workspace while it opens and while its server does not answer (HS2-EJ5K09, HS2-WNK73S). */
export function RemoteProjectPlaceholderDemo() {
  return (
    <>
      <CatalogExample label="Loading">
        <RemoteProjectPlaceholder projectId="remote:demo-loading" name="Studio · alpha" phase="loading" />
      </CatalogExample>
      <CatalogExample label="Reconnecting">
        <RemoteProjectPlaceholder projectId="remote:demo-waiting" name="Studio · alpha" phase="reconnecting" />
      </CatalogExample>
      <CatalogExample label="Waiting for Keychain">
        <RemoteProjectPlaceholder
          projectId="remote:demo-keychain"
          name="Studio · alpha"
          hostName="Studio"
          phase="loading"
          credentialAccess={{ host: 'peer', phase: 'waiting' }}
        />
      </CatalogExample>
      <CatalogExample label="Keychain Access Declined">
        <RemoteProjectPlaceholder
          projectId="remote:demo-keychain-declined"
          name="Studio · alpha"
          phase="reconnecting"
          connecting
          credentialAccess={{ host: 'local', phase: 'denied' }}
        />
      </CatalogExample>
      <CatalogExample label="Expired">
        <RemoteProjectPlaceholder
          projectId="remote:demo-expired"
          name="Studio · alpha"
          phase="expired"
          bindingId="demo-binding"
        />
      </CatalogExample>
      <CatalogExample label="Renewal Requested">
        <RemoteProjectPlaceholder
          projectId="remote:demo-requested"
          name="Studio · alpha"
          phase="expired"
          bindingId="demo-binding"
          renewalRequested
        />
      </CatalogExample>
      <CatalogExample label="Revoked">
        <RemoteProjectPlaceholder
          projectId="remote:demo-revoked"
          name="Studio · alpha"
          phase="revoked"
          bindingId="demo-binding"
        />
      </CatalogExample>
      <CatalogExample label="Other Failure">
        <RemoteProjectPlaceholder
          projectId="remote:demo-error"
          name="Studio · alpha"
          phase="reconnecting"
          error="The remote server’s certificate is not trusted."
        />
      </CatalogExample>
      <CatalogExample label="Retrying">
        <RemoteProjectPlaceholder
          projectId="remote:demo-retrying"
          name="Studio · alpha"
          phase="reconnecting"
          connecting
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
    'remote-project-placeholder': { catalogExamples: true, Demo: RemoteProjectPlaceholderDemo },
  },
};
