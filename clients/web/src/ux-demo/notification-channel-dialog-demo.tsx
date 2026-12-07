import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationChannelDialog } from '../components/notification-channel-dialog';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import type { DemoModule } from './demo-module';
import {
  notificationSettingsDemoController as settings,
  resetNotificationSettingsDemo,
} from './notification-settings-demo';

export function NotificationChannelDialogDemo() {
  const editor = settings.channelEditor.value;
  return (
    <CatalogExample align="glyph" label="Interactive">
      <Button action={NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationChannel.value}>Add Channel…</Button>
      <Button
        action={NOTIFICATIONS_AND_LINKS_ACTIONS.editNotificationChannel.value}
        rootAttributes={{ 'data-channel-id': 'phone' }}
      >
        Edit My Phone…
      </Button>
      {editor && settings.notifiers.value ? (
        <NotificationChannelDialog
          editor={editor}
          notifiers={settings.notifiers.value.notifiers}
          channel={settings.config.value?.channels.find((channel) => channel.id === editor.id)}
        />
      ) : null}
    </CatalogExample>
  );
}

/** The catalog entry this file renders; notification-settings-demo.tsx wires its controller (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'notification-channel-dialog': {
      catalogExamples: true,
      Demo: NotificationChannelDialogDemo,
      reset: resetNotificationSettingsDemo,
    },
  },
};
