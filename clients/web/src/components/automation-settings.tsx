import { Button } from '@kerfjs/ui/button';
import { uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Switch } from '@kerfjs/ui/switch';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs';
import { ArrowDown, ArrowUp, Ellipsis, Pencil, Trash2 } from 'lucide';

import type { AutomationRule } from '../api';
import { type AutomationCommandChoice, automationRuleHint, BUILT_IN_GROUP_RULE_ID } from '../automation-rules';
import type { ProjectSwitchFeedback } from '../features/project-switch-setting';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';

export interface AutomationSettingsProps {
  /** The project's own rules in order; undefined until the first read answers. */
  rules?: readonly AutomationRule[];
  /** A failed read's or write's message, shown with the last list. */
  error?: string;
  failed?: 'read' | 'write';
  /** A list write is running; the rows' controls wait for it. */
  saving?: boolean;
  /** The project's saved commands, to name the command a session rule starts. */
  commands?: readonly AutomationCommandChoice[];
  /**
   * The built-in Group new tickets rule (`auto_group_new_tickets`, HS2-FN018Q); absent while the
   * Automatic ticket grouping feature is off (HS2-3GJZGG).
   */
  builtIn?: ProjectSwitchFeedback;
  /** The built-in rule's scope chip (HS2-KGAA88). */
  builtInScope?: SafeHtml;
}

const BUILT_IN_HINT = "When any ticket is created · Then group it with this project's preferred AI tools, in order";

/**
 * Project Settings › Automation (HS2-Q60S9A; HS2-S54KA4 Design v1 with the 2026-12-07 decisions):
 * the built-in Group new tickets rule first, then the project's own rules in the order they run.
 * Each rule is an on/off Switch whose hint reads "When … · Then …", with a "…" menu (Edit…, Move
 * Up, Move Down, Delete…), in its own row of a Kerf grouped List so a separator divides the rules
 * (HS2-ZTCBEY, HS2-5F2DF7). New Rule… sits in the settings heading's action slot.
 */
export function AutomationSettings({
  rules,
  error,
  failed,
  saving = false,
  commands = [],
  builtIn,
  builtInScope,
}: AutomationSettingsProps) {
  const own = rules ?? [];
  return (
    <section class="automation-settings" data-component="automation-settings" aria-busy={saving ? 'true' : 'false'}>
      <List gap="m">
        {/* Block copy keeps the item inset so it lines up with the framed rule list's edge (HS2-ZTCBEY,
            as HS2-9DY7Q8). */}
        <Text tone="quiet" size="compact">
          Rules run in order on each new ticket. Each matching rule starts an AI session for it, one after another.
        </Text>
        {!!error && (
          <StateBanner
            tone="danger"
            title={failed === 'read' ? 'Automation rules could not be loaded' : 'Automation rules could not be saved'}
            detail={error}
            copyLayout="stacked"
            action={
              failed === 'read' ? (
                <Button size="compact" action={AUTOMATION_ACTIONS.retryAutomationRules.value}>
                  Retry
                </Button>
              ) : undefined
            }
          />
        )}
        {(builtIn || own.length > 0) && (
          // A Kerf grouped List of static rows (KF-CQYM8J, HS2-5F2DF7): each rule names itself and its
          // "When … · Then …" hint; its "…" menu and then its Switch (hidden label) trail, so every track
          // lines up at the row's end (HS2-MPWBX4). Rule order is changed from each rule's menu (HS2-6ZC49J tracks dragging).
          <List
            presentation="grouped"
            surface="base"
            landmark="group"
            ariaLabel="Automation Rules"
            rootAttributes={{ 'data-automation-rules': '' }}
          >
            {builtIn && (
              <ListItem
                label="Group new tickets"
                multiline
                description={
                  <List gap="xs">
                    <span>{BUILT_IN_HINT}</span>
                    {builtInScope}
                    {!!builtIn.saveError && (
                      <Text tone="danger" size="compact" flush>
                        {builtIn.saveError}
                      </Text>
                    )}
                    {!!builtIn.readError && builtIn.readError !== builtIn.saveError && (
                      <Text tone="danger" size="compact" role="alert" flush>
                        {builtIn.readError}
                      </Text>
                    )}
                  </List>
                }
                rootAttributes={{
                  'data-key': BUILT_IN_GROUP_RULE_ID,
                  'data-automation-rule-row': BUILT_IN_GROUP_RULE_ID,
                }}
                trailing={
                  <Switch
                    labelPlacement="hidden"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets.value}
                    checked={builtIn.checked}
                    label="Group new tickets"
                    rootAttributes={{ 'data-feature': 'auto-grouping' }}
                  />
                }
              />
            )}
            {own.map((rule, index) => {
              const attributes = { 'data-automation-rule': rule.id };
              return (
                <ListItem
                  label={rule.name}
                  description={automationRuleHint(rule, commands)}
                  multiline
                  rootAttributes={{ 'data-key': rule.id, 'data-automation-rule-row': rule.id }}
                  trailing={
                    <>
                      <PopupMenu
                        label={`${rule.name} Rule Actions`}
                        caret={false}
                        disabled={saving}
                        icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                        rootAttributes={{ 'data-automation-rule-menu': rule.id }}
                        items={[
                          {
                            label: 'Edit…',
                            icon: <LucideIcon name="pencil" icon={Pencil} />,
                            action: AUTOMATION_ACTIONS.editAutomationRule.value,
                            attributes,
                          },
                          { kind: 'divider' },
                          {
                            label: 'Move Up',
                            icon: <LucideIcon name="arrow-up" icon={ArrowUp} />,
                            disabled: index === 0,
                            action: AUTOMATION_ACTIONS.moveAutomationRuleUp.value,
                            attributes,
                          },
                          {
                            label: 'Move Down',
                            icon: <LucideIcon name="arrow-down" icon={ArrowDown} />,
                            disabled: index === own.length - 1,
                            action: AUTOMATION_ACTIONS.moveAutomationRuleDown.value,
                            attributes,
                          },
                          { kind: 'divider' },
                          {
                            label: 'Delete…',
                            icon: <LucideIcon name="trash-2" icon={Trash2} color={uiColor('danger-on-quiet')} />,
                            tone: 'danger',
                            action: AUTOMATION_ACTIONS.deleteAutomationRule.value,
                            attributes,
                          },
                        ]}
                      />
                      <Switch
                        labelPlacement="hidden"
                        action={AUTOMATION_ACTIONS.toggleAutomationRule.value}
                        checked={rule.enabled}
                        disabled={saving}
                        label={rule.name}
                        rootAttributes={attributes}
                      />
                    </>
                  }
                />
              );
            })}
          </List>
        )}
        {rules === undefined && !error && <EmptyState title="Loading Automation Rules…" busy />}
        {rules !== undefined && own.length === 0 && (
          <Text tone="quiet" size="compact">
            No other rules yet. Use New Rule… to start an AI session for new tickets.
          </Text>
        )}
      </List>
    </section>
  );
}
