import { CatalogExample } from '@kerfjs/ui/catalog';

import { AdvisoryClaimNotice } from '../components/advisory-claim-notice';
import type { DemoModule } from './demo-module';

export function AdvisoryClaimNoticeDemo() {
  return (
    <CatalogExample label="External Advisory State">
      <AdvisoryClaimNotice
        worker="demo-worker"
        loading={false}
        busy={false}
        status={{
          projection: {
            claims: [
              { worker: 'demo-worker', operation_id: 'demo-one', expires_unix_ms: 2_000_000_000_000 },
              { worker: 'other-worker', operation_id: 'demo-two', expires_unix_ms: 2_000_000_000_000 },
            ],
            conflicted: true,
            invalid_markers: 0,
          },
          provisional: true,
          remote_verified: false,
          automatic_handoff_safe: false,
          pending_operation_ids: ['demo-one'],
          pending_operations: [{ operation_id: 'demo-one', state: 'needs_attention' }],
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from workspace-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'advisory-claim-notice': { catalogExamples: true, Demo: AdvisoryClaimNoticeDemo },
  },
};
