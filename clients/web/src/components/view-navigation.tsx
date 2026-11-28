import './view-navigation.css';

import { Badge } from '@kerfjs/ui/badge';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LoadingSpinner } from '@kerfjs/ui/loading-spinner';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import {
  Archive,
  Clock3,
  Ellipsis,
  FileWarning,
  type IconNode,
  Layers3,
  Pencil,
  Plus,
  Search,
  ShieldAlert,
  Trash2,
} from 'lucide';

import { contextMenuAnchor, type TriggeredMenuState } from '../context-menu-position';
import { viewTicketDropKey } from '../ticket-drop-target';

export interface ViewNavigationItem {
  id: string;
  label: string;
  count?: number;
  countPartial?: boolean;
  countLoading?: boolean;
  searchCount?: boolean;
  attention?: boolean;
  icon: 'needs-review' | 'all' | 'backlog' | 'archive' | 'trash' | 'errors' | 'custom';
  manageable?: boolean;
}
export interface ViewNavigationProps {
  items: ViewNavigationItem[];
  selectedId: string;
  /** The view row a dragged ticket is over (HS2-G8EK08), rendered so a re-render mid-drag keeps it. */
  dropTargetId?: string;
  /** Offer Add view; false while the Ticket groups and saved views feature is off (HS2-3GJZGG). */
  addView?: boolean;
}
/** The saved view menu: at the pointer, or anchored to the row's menu button (HS2-52JZA3). */
export interface SavedViewContextMenuState extends TriggeredMenuState {
  id: string;
  label: string;
}
const icons: Record<ViewNavigationItem['icon'], [IconNode, string]> = {
  'needs-review': [ShieldAlert, 'shield-alert'],
  all: [Layers3, 'layers-3'],
  backlog: [Clock3, 'clock-3'],
  archive: [Archive, 'archive'],
  trash: [Trash2, 'trash-2'],
  errors: [FileWarning, 'file-warning'],
  custom: [Search, 'search'],
};
export function ViewNavigation({ items, selectedId, dropTargetId, addView = true }: ViewNavigationProps) {
  return (
    <nav class="view-navigation" data-component="view-navigation" aria-label="Ticket Views">
      <List gap="2xs">
        {addView ? (
          <ListHeader
            label="Views"
            action="add-view"
            actionLabel="Add view"
            actionIcon={<LucideIcon icon={Plus} name="plus" />}
          />
        ) : (
          <ListHeader label="Views" />
        )}
        <List gap="none" className="view-navigation__list">
          {items.map((item) => {
            const [icon, name] = icons[item.icon],
              count =
                item.countLoading || item.count !== undefined ? (
                  <span
                    class="view-navigation__count"
                    data-attention={String(Boolean(item.attention))}
                    data-search-count={item.searchCount ? 'true' : undefined}
                  >
                    {item.countLoading ? (
                      <LoadingSpinner size={9.92} label="Searching this view" />
                    ) : (
                      <>
                        <Badge
                          appearance="quiet"
                          size="compact"
                          tone={item.attention ? 'danger' : 'neutral'}
                          label={
                            item.countPartial
                              ? `At least ${item.count} results; a ticket source is unavailable`
                              : item.searchCount
                                ? `${item.count} search results`
                                : undefined
                          }
                        >
                          {item.searchCount ? (
                            <Row gap="2xs" vAlign="middle">
                              <LucideIcon size={9.92} icon={Search} name="search" />
                              <span>{String(item.count)}</span>
                            </Row>
                          ) : (
                            String(item.count)
                          )}
                        </Badge>
                      </>
                    )}
                  </span>
                ) : undefined,
              dropStatus =
                item.id === 'backlog'
                  ? 'backlog'
                  : item.id === 'archive'
                    ? 'archive'
                    : item.id === 'trash'
                      ? 'deleted'
                      : item.id === 'all'
                        ? 'not_started'
                        : undefined;
            return (
              <div
                class="view-navigation__item"
                data-view-tone={item.id === 'errors' ? 'danger' : undefined}
                data-saved-view-id={item.manageable ? item.id : undefined}
                data-saved-view-label={item.manageable ? item.label : undefined}
              >
                {item.manageable ? (
                  <ListActionRow
                    action="select-view"
                    itemId={item.id}
                    selected={item.id === selectedId}
                    icon={<LucideIcon icon={icon} name={name} />}
                    label={item.label}
                    status={count}
                    trailingAction="open-saved-view-menu"
                    trailingActionLabel={`More Actions for ${item.label}`}
                    trailingActionTitle={`More Actions for ${item.label}`}
                    trailingActionIcon={<LucideIcon size={14.4} icon={Ellipsis} name="ellipsis" />}
                    trailingActionAttributes={{
                      'data-item-label': item.label,
                      'aria-haspopup': 'menu',
                    }}
                  />
                ) : (
                  <ListItem
                    action="select-view"
                    itemId={item.id}
                    rootAttributes={{
                      'data-ticket-drop-status': dropStatus,
                      'data-ticket-drop-key': dropStatus ? viewTicketDropKey(item.id) : undefined,
                      'data-dragging-ticket': dropStatus && item.id === dropTargetId ? 'true' : undefined,
                    }}
                    state={dropStatus && item.id === dropTargetId ? 'drag-target' : undefined}
                    selected={item.id === selectedId}
                    icon={<LucideIcon icon={icon} name={name} />}
                    label={item.label}
                    trailing={count}
                  />
                )}
              </div>
            );
          })}
        </List>
      </List>
    </nav>
  );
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
