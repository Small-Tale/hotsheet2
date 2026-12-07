import { CatalogExample } from '@kerfjs/ui/catalog';

import { RemoteApprovalReminderBanner } from '../components/remote-approval-reminder-banner';
import type { DemoModule } from './demo-module';

/** A remote approval nearing its 90-day limit, before and after Renew (HS2-4B0KSD). */
export function RemoteApprovalReminderBannerDemo() {
  return (
    <>
      <CatalogExample label="Reminder">
        <RemoteApprovalReminderBanner
          reminder={{ scope: 'demo-binding', name: 'Studio', day: 65, daysLeft: 25, requested: false }}
        />
      </CatalogExample>
      <CatalogExample label="Renewal Requested">
        <RemoteApprovalReminderBanner
          reminder={{ scope: 'browser', name: 'this browser', day: 89, daysLeft: 1, requested: true }}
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
    'remote-approval-reminder-banner': { catalogExamples: true, Demo: RemoteApprovalReminderBannerDemo },
  },
};
