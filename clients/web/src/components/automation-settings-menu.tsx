import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Copy, Pencil, Power, PowerOff, Trash2 } from 'lucide';

import { type AutomationSelectedRule, automationSelectionId } from '../automation-selection';
import { contextMenuAnchor } from '../context-menu-position';
import { AUTOMATION_ACTIONS } from '../interaction-attrs/automation';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

const plural = (count: number) => `${String(count)} ${count === 1 ? 'Rule' : 'Rules'}`;
const selectionOf = (rules: readonly AutomationSelectedRule[]) =>
  JSON.stringify(rules.map((rule) => automationSelectionId(rule.kind, rule.id)));

/**
 * Turn On for the selected rules that are off and Turn Off for those that are on (HS2-549969). One rule
 * shows only the verb that applies; several show each verb that changes some of them, with its count.
 */
function switchItems(selected: readonly AutomationSelectedRule[], saving: boolean): PopupMenuEntry[] {
  const single = selected.length === 1,
    off = selected.filter((rule) => !rule.enabled),
    on = selected.filter((rule) => rule.enabled);
  return [
    ...(off.length > 0
      ? [
          {
            label: single ? 'Turn On' : `Turn On ${plural(off.length)}`,
            action: AUTOMATION_ACTIONS.turnOnAutomationRules.value,
            icon: <LucideIcon icon={Power} name="power" />,
            disabled: saving,
            attributes: { 'data-automation-selection': selectionOf(off) },
          },
        ]
      : []),
    ...(on.length > 0
      ? [
          {
            label: single ? 'Turn Off' : `Turn Off ${plural(on.length)}`,
            action: AUTOMATION_ACTIONS.turnOffAutomationRules.value,
            icon: <LucideIcon icon={PowerOff} name="power-off" />,
            disabled: saving,
            attributes: { 'data-automation-selection': selectionOf(on) },
          },
        ]
      : []),
  ];
}

/**
 * The Automation selection menu (HS2-549969), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". It replaces each row's "…" menu and on/off Switch, because a selectable Kerf
 * row cannot hold a Switch (KF-78V29D; HS2-K64NXN revisits). One own rule gets Edit…, Turn On or Turn
 * Off, and Delete…; one built-in rule gets Customize… and Turn On or Turn Off. Edit…, Customize… and
 * Delete… act on one rule at a time, so a selection of several shows them disabled; Turn On and Turn
 * Off act on the whole selection. Verbs that write wait while a write of their kind runs.
 */
export function AutomationSettingsMenu({
  x,
  y,
  selected,
  saving = false,
  builtInsSaving = false,
}: {
  x: number;
  y: number;
  /** The selected rules, in display order. */
  selected: readonly AutomationSelectedRule[];
  /** A write of the project's own rules is running. */
  saving?: boolean;
  /** A write of the built-in rules is running. */
  builtInsSaving?: boolean;
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined,
    own = selected.some((rule) => rule.kind === 'rule'),
    builtIn = selected.some((rule) => rule.kind === 'built-in'),
    writing = (own && saving) || (builtIn && builtInsSaving);
  const ownAttributes = single && only.kind === 'rule' ? { 'data-automation-rule': only.id } : {};
  const items: PopupMenuEntry[] = [
    ...(own
      ? [
          {
            label: 'Edit…',
            action: AUTOMATION_ACTIONS.editAutomationRule.value,
            icon: <LucideIcon icon={Pencil} name="pencil" />,
            disabled: !single,
            attributes: ownAttributes,
          },
        ]
      : []),
    ...(builtIn
      ? [
          {
            label: 'Customize…',
            action: AUTOMATION_ACTIONS.customizeAutomationRule.value,
            icon: <LucideIcon icon={Copy} name="copy" />,
            disabled: !single,
            attributes: single && only.kind === 'built-in' ? { 'data-automation-built-in': only.id } : {},
          },
        ]
      : []),
    ...switchItems(selected, writing),
    ...(own
      ? [
          { kind: 'divider' as const },
          {
            label: 'Delete…',
            action: AUTOMATION_ACTIONS.deleteAutomationRule.value,
            tone: 'danger' as const,
            icon: <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />,
            disabled: !single || saving,
            attributes: ownAttributes,
          },
        ]
      : []),
  ];
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${only.name}` : `Actions for ${String(selected.length)} Selected Rules`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-automation-settings-menu': '' }}
      items={items}
    />
  );
}
