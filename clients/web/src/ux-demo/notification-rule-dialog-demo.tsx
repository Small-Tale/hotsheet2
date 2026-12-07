import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationRuleDialog } from '../components/notification-rule-dialog';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import type { DemoModule } from './demo-module';
import {
  notificationSettingsDemoController as settings,
  resetNotificationSettingsDemo,
} from './notification-settings-demo';

export function NotificationRuleDialogDemo() {
  const editor = settings.ruleEditor.value;
  return (
    <CatalogExample align="glyph" label="Interactive">
      <Button action={NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationRule.value}>Add Rule…</Button>
      <Button
        action={NOTIFICATIONS_AND_LINKS_ACTIONS.editNotificationRule.value}
        rootAttributes={{ 'data-rule-id': 'attention' }}
      >
        Edit Attention Rule…
      </Button>
      {editor ? (
        <NotificationRuleDialog
          editor={editor}
          channels={settings.config.value?.channels ?? []}
          rule={settings.config.value?.rules.find((rule) => rule.id === editor.id)}
        />
      ) : null}
    </CatalogExample>
  );
}

/** The catalog entry this file renders; notification-settings-demo.tsx wires its controller (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'notification-rule-dialog': {
      catalogExamples: true,
      Demo: NotificationRuleDialogDemo,
      reset: resetNotificationSettingsDemo,
    },
  },
};
