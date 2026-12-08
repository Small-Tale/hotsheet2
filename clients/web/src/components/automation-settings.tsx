import { Button } from '@kerfjs/ui/button';
import { flex, px, uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { FramedList, FramedListRow } from '@kerfjs/ui/framed-list';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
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
 * Up, Move Down, Delete…), in its own Kerf FramedListRow so a divider separates the rules
 * (HS2-ZTCBEY). New Rule… sits in the settings heading's action slot.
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
          // Kerf's settings rows: one framed surface whose rows own the inset and the divider between rules
          // (HS2-ZTCBEY). Rule order is changed from each rule's menu until Kerf can drag a FramedListRow
          // that holds a Switch (KF-WYGJVF, HS2-6ZC49J).
          <FramedList surface="base" label="Automation Rules" rootAttributes={{ 'data-automation-rules': '' }}>
            {builtIn && (
              <FramedListRow
                rootAttributes={{
                  'data-key': BUILT_IN_GROUP_RULE_ID,
                  'data-automation-rule-row': BUILT_IN_GROUP_RULE_ID,
                }}
              >
                <List gap="xs">
                  <Switch
                    labelPlacement="start"
                    action={NOTIFICATIONS_AND_LINKS_ACTIONS.toggleAutoGroupNewTickets.value}
                    checked={builtIn.checked}
                    label="Group new tickets"
                    hint={BUILT_IN_HINT}
                    rootAttributes={{ 'data-feature': 'auto-grouping' }}
                  />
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
              </FramedListRow>
            )}
            {own.map((rule, index) => {
              const attributes = { 'data-automation-rule': rule.id };
              return (
                <FramedListRow rootAttributes={{ 'data-key': rule.id, 'data-automation-rule-row': rule.id }}>
                  <Row gap="xs" vAlign="top" wrap={false}>
                    {/* A zero basis gives the rule's copy only the room its "…" leaves, so a long name
                        never squeezes the trigger (WebKit shrank it to 18px at phone width, HS2-ZTCBEY).
                        The switch trails its label (HS2-MPWBX4) and the "…" stays at the row's end.
                        Interim: a rule's track sits left of the built-in rule's until the menu can be
                        the Switch's labelAccessory without growing the label line (KF-X0ZDR2). */}
                    <List flex={flex(1, 1, px(0))}>
                      <Switch
                        labelPlacement="start"
                        action={AUTOMATION_ACTIONS.toggleAutomationRule.value}
                        checked={rule.enabled}
                        disabled={saving}
                        label={rule.name}
                        hint={automationRuleHint(rule, commands)}
                        rootAttributes={attributes}
                      />
                    </List>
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
                  </Row>
                </FramedListRow>
              );
            })}
          </FramedList>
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
