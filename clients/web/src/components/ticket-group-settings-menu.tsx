import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { GitMerge, List as ListIcon, Pencil, Trash2 } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { TICKET_GROUP_SETTINGS_ACTIONS } from '../interaction-attrs/ticket-groups';
import type { CheckoutGroupSummary } from '../server-response-parsers';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

export interface TicketGroupSettingsMenuProps {
  x: number;
  y: number;
  /** Every group the page lists. */
  groups: readonly CheckoutGroupSummary[];
  /** The selected groups, in display order; the menu acts on them. */
  selected: readonly CheckoutGroupSummary[];
  /** A merge or delete is running in some project, so no other one may start: the reason the
   * Merge and Delete entries show (HS2-1S8MTK). */
  busyReason?: string;
}

/**
 * The Ticket groups selection menu (HS2-CK4088, HS2-D66S3D, HS2-4RBNTY), opened by right-click, the
 * keyboard menu key, or the workspace toolbar's "…". One selected group offers View tickets, Rename…,
 * Merge into…, and Delete group…; two or more offer Merge Groups… (into one of them) and Delete Groups….
 */
export function TicketGroupSettingsMenu({ x, y, groups, selected, busyReason }: TicketGroupSettingsMenuProps) {
  // HS2-1S8MTK: while any project's group change runs, Merge and Delete wait with its reason.
  const busyState = busyReason ? { disabled: true, disabledReason: busyReason } : {},
    deleteIcon = <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />,
    mergeIcon = <LucideIcon icon={GitMerge} name="git-merge" />;
  let label: string, items: PopupMenuEntry[];
  const [only] = selected;
  if (selected.length === 1 && only) {
    const group = only,
      attributes = { 'data-group-id': group.id },
      destinations = groups.filter((other) => other.id !== group.id && !other.legacy);
    label = `${group.name} Group Actions`;
    items = [
      {
        label: 'View tickets',
        action: TICKET_GROUP_SETTINGS_ACTIONS.viewGroupTickets.value,
        icon: <LucideIcon icon={ListIcon} name="list" />,
        attributes,
      },
      {
        label: 'Rename…',
        action: TICKET_GROUP_SETTINGS_ACTIONS.renameSettingsGroup.value,
        icon: <LucideIcon icon={Pencil} name="pencil" />,
        attributes,
      },
      {
        label: 'Merge into…',
        action: TICKET_GROUP_SETTINGS_ACTIONS.mergeSettingsGroup.value,
        icon: mergeIcon,
        attributes,
        ...(destinations.length === 0
          ? { disabled: true, disabledReason: 'There is no other group to merge into.' }
          : busyState),
      },
      { kind: 'divider' },
      {
        label: 'Delete group…',
        action: TICKET_GROUP_SETTINGS_ACTIONS.deleteSettingsGroup.value,
        icon: deleteIcon,
        tone: 'danger',
        attributes,
        ...busyState,
      },
    ];
  } else {
    label = `Actions for ${selected.length} Selected Groups`;
    items = [
      {
        label: 'Merge Groups…',
        action: TICKET_GROUP_SETTINGS_ACTIONS.mergeSelectedGroups.value,
        icon: mergeIcon,
        // A group still stored by name (legacy) cannot receive members, so one id group must be selected.
        ...(selected.every((group) => group.legacy)
          ? { disabled: true, disabledReason: 'Select a group that can receive tickets.' }
          : busyState),
      },
      { kind: 'divider' },
      {
        label: 'Delete Groups…',
        action: TICKET_GROUP_SETTINGS_ACTIONS.deleteSelectedGroups.value,
        icon: deleteIcon,
        tone: 'danger',
        ...busyState,
      },
    ];
  }
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={label}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-ticket-group-settings-menu': '' }}
      items={items}
    />
  );
}
