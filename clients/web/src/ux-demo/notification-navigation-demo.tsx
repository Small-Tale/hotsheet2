import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationNavigation } from '../components/notification-navigation';
import type { DemoModule } from './demo-module';

export function NotificationNavigationDemo() {
  return (
    <>
      <CatalogExample label="Active" viewport={{ width: 'sidebar' }}>
        <NotificationNavigation selected="pending" counts={{ pending: 3, day: 5, week: 12 }} collapseControl />
      </CatalogExample>
      {/* Paused: the footer offers Resume instead of Pause (HS2-QYA9SC). */}
      <CatalogExample label="Paused" viewport={{ width: 'sidebar' }} rootAttributes={{ 'data-demo-variant': 'paused' }}>
        <NotificationNavigation selected="pending" counts={{ pending: 3, day: 5, week: 12 }} paused collapseControl />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'notification-navigation': { catalogExamples: true, Demo: NotificationNavigationDemo },
  },
};
