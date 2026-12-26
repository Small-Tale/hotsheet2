import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Pencil, Unlink } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/** The settings page id Project Settings › Ticket sources' selection is kept under (HS2-PWVG2Q). */
export const TICKET_SOURCES_SETTINGS_PAGE = 'sources';

/** One selected source as the menu needs it. */
export interface TicketSourcesMenuSource {
  readonly connectionId: string;
  readonly name: string;
  readonly provider: string;
  /** A Hot Sheet Git source, which this page edits but never removes. */
  readonly nativeStore: boolean;
}

/**
 * The Ticket sources selection menu (HS2-PWVG2Q), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". One source gets Edit… and, for a source from another provider, Remove from
 * This Project…, which opens the source's editor at its removal confirmation (HS2-SM9PM8). Both act on
 * one source at a time, so several selected sources see them disabled.
 */
export function TicketSourcesSettingsMenu({
  x,
  y,
  selected,
}: {
  x: number;
  y: number;
  /** The selected sources, in display order. */
  selected: readonly TicketSourcesMenuSource[];
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined,
    removable = single ? !only.nativeStore : selected.some((source) => !source.nativeStore);
  const items: PopupMenuEntry[] = [
    {
      label: 'Edit…',
      action: COMMANDS_AND_AI_ACTIONS.editProviderConnection.value,
      icon: <LucideIcon icon={Pencil} name="pencil" />,
      disabled: !single,
      attributes: single ? { 'data-item-id': only.connectionId, 'data-source-provider': only.provider } : {},
    },
    ...(removable
      ? [
          {
            label: 'Remove from This Project…',
            action: COMMANDS_AND_AI_ACTIONS.removeProjectSource.value,
            tone: 'danger' as const,
            icon: <LucideIcon icon={Unlink} name="unlink" color={uiColor('danger-on-quiet')} />,
            disabled: !single,
            attributes: single ? { 'data-source-id': only.connectionId } : {},
          },
        ]
      : []),
  ];
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${only.name}` : `Actions for ${String(selected.length)} Selected Sources`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-ticket-sources-menu': '' }}
      items={items}
    />
  );
}
