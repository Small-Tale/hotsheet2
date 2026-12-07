import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationsPausedBanner } from '../components/notifications-paused-banner';
import type { DemoModule } from './demo-module';

/** Both detail variants of the app-wide notification pause banner (HS2-QYA9SC). */
export function NotificationsPausedBannerDemo() {
  return (
    <>
      <CatalogExample label="Nothing Waiting">
        <NotificationsPausedBanner waiting={0} />
      </CatalogExample>
      <CatalogExample label="Notifications Waiting">
        <NotificationsPausedBanner waiting={3} />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from dialog-layout-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'notifications-paused-banner': { catalogExamples: true, Demo: NotificationsPausedBannerDemo } },
};
