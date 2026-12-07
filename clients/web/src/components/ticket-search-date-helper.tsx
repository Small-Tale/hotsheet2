import './ticket-search-field.css';
import '@kerfjs/ui/search-field.css';

import { Button } from '@kerfjs/ui/button';

import { TICKET_SEARCH_ACTIONS } from './ticket-search-field';

/** Native input names inside a field's date helper, resolved relative to that field. */
export const TICKET_SEARCH_DATE_INPUT = 'ticket-search-date';

export const TICKET_SEARCH_TIME_INPUT = 'ticket-search-time';

/**
 * The lifecycle date helper's content for one field while a trailing lifecycle filter such as
 * `updated-after:` is typed. Kerf `openAnchoredSurface` hosts it; `data-ticket-search-for` tells
 * the shared wiring which field its Apply belongs to.
 */
export function TicketSearchDateHelper({ id, prefix }: { id: string; prefix: string }) {
  return (
    <div
      class="ticket-search-surfaces ticket-search-field__date"
      role="group"
      aria-label="Date and time helper"
      data-ticket-search-for={id}
      data-search-field-keep-open
    >
      <label class="ticket-search-field__date-field">
        <span>Date</span>
        <input name={TICKET_SEARCH_DATE_INPUT} type="date" />
      </label>
      <label class="ticket-search-field__date-field">
        <span>Time (Optional)</span>
        <input name={TICKET_SEARCH_TIME_INPUT} type="time" />
      </label>
      <div class="ticket-search-field__date-apply">
        <Button
          size="compact"
          action={TICKET_SEARCH_ACTIONS.applyDate.value}
          rootAttributes={{ 'data-date-prefix': prefix }}
        >
          Apply
        </Button>
      </div>
    </div>
  );
}
