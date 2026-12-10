import './settings-item-list.css';

import type { KerfUiContent } from '@kerfjs/ui';
import { List } from '@kerfjs/ui/list';

export interface SettingsItemListProps {
  /** The rows: Kerf `ListItem` or `ListActionRow`s. The grouped List draws the separators, so rows set no `divider`. */
  children?: KerfUiContent;
  /** `multiline` gives each row the tall, padded height of a row with detail lines (Ticket sources). */
  density?: 'default' | 'multiline';
  /** Hooks for the page's own tests, on the wrapper. */
  rootAttributes?: Record<string, string>;
}

/**
 * The white, framed list with separators that settings collections share (HS2-MM4VN2): Ticket
 * sources' card, reused by Ticket groups, so settings lists look and select alike. Kerf's grouped
 * `List` owns the card, separators, and corner clip, and insets a focused row's ring so the clip
 * never cuts it (KF-CQYM8J, HS2-XAVQH2), as Settings › Automation does. The wrapper sets only
 * public row tokens; each row stays a Kerf list item.
 */
export function SettingsItemList({ children, density = 'default', rootAttributes = {} }: SettingsItemListProps) {
  return (
    <div class="settings-item-list" data-density={density} {...rootAttributes}>
      <List presentation="grouped" surface="base">
        {children}
      </List>
    </div>
  );
}
