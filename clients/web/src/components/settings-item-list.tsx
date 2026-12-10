import './settings-item-list.css';

import type { KerfUiContent } from '@kerfjs/ui';
import { List } from '@kerfjs/ui/list';

export interface SettingsItemListProps {
  /** The rows: Kerf `ListItem` or `ListActionRow`s, each after the first with `divider="before"`. */
  children?: KerfUiContent;
  /** `multiline` gives each row the tall, padded height of a row with detail lines (Ticket sources). */
  density?: 'default' | 'multiline';
  /** Hooks for the page's own tests, on the frame. */
  rootAttributes?: Record<string, string>;
}

/**
 * The white, framed list with separators that settings collections share (HS2-MM4VN2): Ticket
 * sources' card, reused by Ticket groups, so settings lists look and select alike. The frame owns
 * only public Kerf tokens around a Kerf `List`; each row stays a Kerf list item.
 */
export function SettingsItemList({ children, density = 'default', rootAttributes = {} }: SettingsItemListProps) {
  return (
    <div class="settings-item-list" data-density={density} {...rootAttributes}>
      <List>{children}</List>
    </div>
  );
}
