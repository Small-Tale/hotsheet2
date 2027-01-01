import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Switch } from '@kerfjs/ui/switch';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs';

import type { AutomationBuiltInRule, AutomationRule } from '../api';
import {
  automationBuiltInHint,
  type AutomationCommandChoice,
  automationRuleHint,
  BUILT_IN_GROUP_RULE_ID,
} from '../automation-rules';
import { AUTOMATION_SETTINGS_PAGE, automationSelectedRules, automationSelectionId } from '../automation-selection';
import type { ProjectSwitchFeedback } from '../features/project-switch-setting';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { AutomationSettingsMenu } from './automation-settings-menu';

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
  /** Hot Sheet's other built-in rules in run order (HS2-FK6PBA); undefined until the first read answers. */
  builtInRules?: readonly AutomationBuiltInRule[];
  /** A built-in rule's Turn On / Turn Off write is running. */
  builtInsSaving?: boolean;
  /** The selected rows' selection ids (HS2-549969), `built-in:<id>` or `rule:<id>`. */
  selectedIds?: readonly string[];
  /** The open selection menu, from right-click, the keyboard menu key, or the toolbar "…". */
  menu?: { x: number; y: number };
}

/** A rule's on/off state in its row (HS2-549969): the row holds no Switch, so a Badge says it. */
function RuleState({ enabled }: { enabled: boolean }) {
  return (
    <Badge tone={enabled ? 'success' : 'neutral'} appearance="quiet" size="compact">
      {enabled ? 'On' : 'Off'}
    </Badge>
  );
}

const selectable = (id: string) => ({
  'data-settings-selectable': 'true',
  'data-settings-page': AUTOMATION_SETTINGS_PAGE,
  'data-settings-item-id': id,
});

const BUILT_IN_HINT = "When any ticket is created · Then group it with this project's preferred AI tools, in order";

/**
 * Project Settings › Automation (HS2-Q60S9A; HS2-S54KA4 Design v1 with the 2026-12-07 decisions):
 * the built-in Group new tickets rule first (its own Switch and scope control), then Hot Sheet's
 * built-in rules, then the project's own rules in the order they run, each in its own row of a Kerf
 * grouped List (HS2-ZTCBEY, HS2-5F2DF7). Rule rows are selectable (HS2-549969, HS2-JK2XD0): each
 * names itself, its "When … · Then …" hint, and an On or Off badge, and its verbs (Edit…, Customize…,
 * Turn On, Turn Off, Delete…) open from right-click, the keyboard menu key, or the workspace toolbar's
 * "…". The project's rules reorder by drag or Alt+Shift+ArrowUp/ArrowDown (HS2-6ZC49J, KF-JN5PSE).
 * New Rule… is the workspace toolbar pill.
 */
export function AutomationSettings({
  rules,
  error,
  failed,
  saving = false,
  commands = [],
  builtIn,
  builtInScope,
  builtInRules = [],
  builtInsSaving = false,
  selectedIds = [],
  menu,
}: AutomationSettingsProps) {
  const own = rules ?? [],
    selected = new Set(selectedIds),
    selectedRules = automationSelectedRules(selectedIds, builtInRules, own);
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
        {(builtIn || builtInRules.length > 0 || own.length > 0) && (
          // A Kerf grouped List (KF-CQYM8J, HS2-5F2DF7): the Group new tickets setting row, then the
          // selectable rule rows, whose On or Off badge sits at the row's end (HS2-549969).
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
            {builtInRules.map((rule) => {
              // HS2-FK6PBA: Hot Sheet's own rules, in the order they run, before the project's. They are not
              // dragged; their selection menu offers Customize…, which copies the rule into New Automation Rule.
              const id = automationSelectionId('built-in', rule.id);
              return (
                <ListItem
                  action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                  itemId={id}
                  pressed={selected.has(id)}
                  label={rule.name}
                  multiline
                  description={
                    rule.caution ? (
                      <List gap="xs">
                        <span>{automationBuiltInHint(rule)}</span>
                        <span>{rule.caution}</span>
                      </List>
                    ) : (
                      automationBuiltInHint(rule)
                    )
                  }
                  status={<RuleState enabled={rule.enabled} />}
                  rootAttributes={{
                    'data-key': rule.id,
                    'data-automation-rule-row': rule.id,
                    'data-automation-enabled': String(rule.enabled),
                    ...selectable(id),
                  }}
                />
              );
            })}
            {own.map((rule) => {
              const id = automationSelectionId('rule', rule.id);
              return (
                // A selectable row that drags and takes Alt+Shift+Arrow (KF-JN5PSE, HS2-6ZC49J); dragging a
                // selected row moves every selected rule. `itemId` stays the rule's own id, which the reorder
                // reports. It stays draggable during a write, so a moved row keeps its focus; writes run one
                // after another.
                <ListItem
                  action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                  itemId={rule.id}
                  pressed={selected.has(id)}
                  label={rule.name}
                  description={automationRuleHint(rule, commands)}
                  multiline
                  draggable
                  status={<RuleState enabled={rule.enabled} />}
                  rootAttributes={{
                    'data-key': rule.id,
                    'data-automation-rule-row': rule.id,
                    'data-automation-enabled': String(rule.enabled),
                    ...selectable(id),
                  }}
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
      {menu && selectedRules.length > 0 && (
        <AutomationSettingsMenu
          x={menu.x}
          y={menu.y}
          selected={selectedRules}
          saving={saving}
          builtInsSaving={builtInsSaving}
        />
      )}
    </section>
  );
}
