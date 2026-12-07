import './ticket-tag-editor.css';

import { Combobox } from '@kerfjs/ui/combobox';
import { List } from '@kerfjs/ui/list';
import { Text } from '@kerfjs/ui/text';

/**
 * Content of the Add tag surface. Kerf `openAnchoredSurface` owns its chrome, position, focus,
 * and dismissal; Kerf commits Enter, comma, and chosen options, while focusout commits pending text.
 */
export function TicketTagPopoverContent({
  suggestionsId,
  suggestions = [],
}: {
  suggestionsId?: string;
  suggestions?: readonly string[];
}) {
  const id = suggestionsId?.replace(/-suggestions$/, '-input') ?? 'ticket-tag-popover-input';
  return (
    <div class="ticket-tag-editor__surface" data-component="ticket-tag-popover">
      <List gap="m">
        <Text flush lineHeight="tight">
          <strong>Add tag</strong>
        </Text>
        <Combobox
          id={id}
          name="ticket-tag-input"
          label="Tag Name"
          suggestions={suggestions}
          placeholder="Search or create a tag"
          hint="Press Enter to add"
        />
      </List>
    </div>
  );
}
