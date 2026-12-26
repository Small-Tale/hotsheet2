import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Trash2 } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/** The settings page id Project Settings › AI tools' Backup AI Providers selection is kept under (HS2-ZXPBRX). */
export const AI_BACKUP_SETTINGS_PAGE = 'ai';

/**
 * The Backup AI Providers selection menu (HS2-ZXPBRX), opened by right-click, the keyboard menu key, or
 * the workspace toolbar's "…". It removes the selected backups, one or several at once; the order moves
 * by drag and Alt+Shift+Arrow (HS2-83KTJF).
 */
export function AiBackupProvidersMenu({
  x,
  y,
  selected,
}: {
  x: number;
  y: number;
  /** The selected backups' tool ids and names, in the order tried. */
  selected: readonly { id: string; label: string }[];
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined;
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${only.label}` : `Actions for ${String(selected.length)} Selected Backup Providers`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-ai-backup-menu': '' }}
      items={[
        {
          label: single ? 'Remove' : `Remove ${String(selected.length)} Backup Providers`,
          action: COMMANDS_AND_AI_ACTIONS.removeAiBackup.value,
          tone: 'danger' as const,
          icon: <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />,
          attributes: { 'data-tools': JSON.stringify(selected.map((tool) => tool.id)) },
        },
      ]}
    />
  );
}
