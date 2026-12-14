import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationCenter } from '../components/notification-center';
import { trackReactiveRead } from '../track-reactive-read';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import {
  notificationCenterDemo,
  notificationCenterDemoPending,
  resetNotificationCenterDemo,
} from './permission-components-demo';

export function NotificationCenterDemo() {
  trackReactiveRead(notificationCenterDemo.revision.value);
  return (
    <CatalogExample
      label="Pending and History"
      viewport={{ width: 'full', height: 'app', layout: 'flex-column' }}
      rootAttributes={{ 'data-notification-center-demo': '' }}
    >
      <NotificationCenter
        pending={[...notificationCenterDemo.pending.value]}
        history={[...notificationCenterDemo.history.value]}
        countdowns={{ [notificationCenterDemoPending.key]: '0:13' }}
      />
      <DemoEvent>{notificationCenterDemo.event.value}</DemoEvent>
    </CatalogExample>
  );
}

export function NotificationCenterSettings() {
  return (
    <DemoSettingsForm settings="notification-center">
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/**
 * The Notifications queue's catalog entry (HS2-RCVZZ9). Its state and decisions live with the
 * permission request demo, whose wiring routes each card action to the demo it belongs to
 * (split out by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'notification-center': {
      catalogExamples: true,
      Demo: NotificationCenterDemo,
      Settings: NotificationCenterSettings,
      reset: resetNotificationCenterDemo,
    },
  },
};
