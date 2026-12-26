import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { X } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS } from '../interaction-attrs/notifications-and-links';
import { type RegisteredProject, registeredProjectName } from '../registered-projects-model';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/**
 * The Projects selection menu (HS2-622N6C), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". It removes the selected projects from Hot Sheet, one or several at once.
 */
export function RegisteredProjectsSettingsMenu({
  x,
  y,
  selected,
}: {
  x: number;
  y: number;
  /** The selected projects, in display order. */
  selected: readonly RegisteredProject[];
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined;
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${registeredProjectName(only)}` : `Actions for ${selected.length} Selected Projects`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-registered-projects-menu': '' }}
      items={[
        {
          label: single ? 'Remove from Hot Sheet' : `Remove ${selected.length} Projects from Hot Sheet`,
          action: ACTIONS.removeRegisteredProject.value,
          tone: 'danger' as const,
          icon: <LucideIcon icon={X} name="x" color={uiColor('danger-on-quiet')} />,
          attributes: { 'data-project-ids': JSON.stringify(selected.map((project) => project.id)) },
        },
      ]}
    />
  );
}
