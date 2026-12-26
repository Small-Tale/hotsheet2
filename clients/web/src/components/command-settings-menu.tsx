import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { CalendarClock, Pencil, Trash2 } from 'lucide';

import type { CommandDefinition } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/** The settings page id Project Settings › Commands' selection is kept under (HS2-8VAEM7). */
export const COMMAND_SETTINGS_PAGE = 'commands';

const deleteIcon = <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />;

/**
 * The Commands selection menu (HS2-8VAEM7), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". One command gets the commands its row "…" held (Edit, Schedule… for an AI
 * command where scheduling is available, Delete); several get Delete N Commands.
 */
export function CommandSettingsMenu({
  x,
  y,
  selected,
  scheduled,
  schedulable,
}: {
  x: number;
  y: number;
  /** The selected commands, in display order. */
  selected: readonly CommandDefinition[];
  /** Whether the one selected command already has a schedule. */
  scheduled: boolean;
  /** Whether the one selected command can be scheduled (an AI command with scheduling available). */
  schedulable: boolean;
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined,
    label = only?.title || 'Untitled command';
  const items: PopupMenuEntry[] = single
    ? [
        {
          label: 'Edit',
          action: COMMANDS_AND_AI_ACTIONS.editCommandSetting.value,
          icon: <LucideIcon icon={Pencil} name="pencil" />,
          attributes: { 'data-command-id': only.id },
        },
        ...(schedulable
          ? [
              {
                label: scheduled ? 'Manage Schedule…' : 'Schedule…',
                action: COMMANDS_AND_AI_ACTIONS.openCommandSchedule.value,
                // A time on a calendar: the schedule runs at a local time on chosen dates (HS2-W3ZXHK).
                icon: <LucideIcon icon={CalendarClock} name="calendar-clock" />,
                attributes: { 'data-command-id': only.id },
              },
            ]
          : []),
        {
          label: 'Delete',
          action: COMMANDS_AND_AI_ACTIONS.deleteCommandSetting.value,
          tone: 'danger',
          icon: deleteIcon,
          attributes: { 'data-command-ids': JSON.stringify([only.id]) },
        },
      ]
    : [
        {
          label: `Delete ${String(selected.length)} Commands`,
          action: COMMANDS_AND_AI_ACTIONS.deleteCommandSetting.value,
          tone: 'danger',
          icon: deleteIcon,
          attributes: { 'data-command-ids': JSON.stringify(selected.map((command) => command.id)) },
        },
      ];
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${label}` : `Actions for ${String(selected.length)} Selected Commands`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-command-settings-menu': '' }}
      items={items}
    />
  );
}
