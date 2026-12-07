import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Pencil, Trash2 } from 'lucide';

import { contextMenuAnchor, type TriggeredMenuState } from '../context-menu-position';

/** The saved view menu: at the pointer, or anchored to the row's menu button (HS2-52JZA3). */
export interface SavedViewContextMenuState extends TriggeredMenuState {
  id: string;
  label: string;
}

export function SavedViewContextMenu({ id, label, x, y }: SavedViewContextMenuState) {
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={`${label} View Actions`}
      rootAttributes={{ 'data-context-menu': 'saved-view', 'data-saved-view-id': id }}
      items={[
        {
          label: 'Edit View…',
          action: 'edit-saved-view',
          icon: <LucideIcon icon={Pencil} name="pencil" />,
          attributes: { 'data-item-id': id },
        },
        {
          label: 'Delete View…',
          action: 'delete-saved-view',
          tone: 'danger',
          icon: <LucideIcon icon={Trash2} name="trash-2" />,
          attributes: { 'data-item-id': id },
        },
      ]}
    />
  );
}
