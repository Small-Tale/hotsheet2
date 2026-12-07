import './ticket-search-field.css';
import '@kerfjs/ui/search-field.css';

import { List } from '@kerfjs/ui/list';
import { SearchField } from '@kerfjs/ui/search-field';
import { type SearchFieldModel } from '@kerfjs/ui/search-field-model';

import { TICKET_SEARCH_ACTIONS, ticketSearchHelpTrailing } from './ticket-search-field';
import { TicketSearchSurfaceState } from './ticket-search-surface-state';

export interface TicketSearchFormFieldProps {
  /** Kerf token-search editor id; also the identity delegated handlers receive. */
  id: string;
  /** Visible form label (Kerf renders it with the same inset and typography as TextField). */
  label: string;
  /** The Kerf-managed search model, registered under `id` in `wireSearchFields({ models })`. */
  model: SearchFieldModel;
  placeholder?: string;
  disabled?: boolean;
  /** Supporting text below the field, referenced by `aria-describedby`. */
  hint?: string;
  /** Marks the field required (`aria-required` plus Kerf's marker); the app validates the value. */
  required?: boolean;
  helpOpen?: boolean;
  help?: boolean;
  clearLabel?: string;
}

/**
 * The ticket search query editor as a form field beside Web Awesome controls (HS2-E40KC0):
 * Kerf's `SearchField presentation="form-field"` (visible label, hint, required marker,
 * full width, no Toolbar) driven by the same managed model, with the syntax-help button. Its
 * date/help surfaces are Kerf anchored surfaces, which stay interactive inside a `wa-dialog`
 * (KF-F52T5D). The app-owned wrapper carries the field id
 * for the shared delegated wiring. Its chips share the grouped field's quieter tint through the same
 * `ticket-search-field__query` hook Kerf renders on the form-field root (KF-5G8WJ0, HS2-RXHZVR).
 */
export function TicketSearchFormField({
  id,
  label,
  model,
  placeholder = 'Search tickets',
  disabled = false,
  hint,
  required = false,
  helpOpen = false,
  help = true,
  clearLabel = 'Clear search',
}: TicketSearchFormFieldProps) {
  return (
    // A Kerf List stacks the field and its surface state (HS2-4GX2YS).
    <List gap="2xs" className="ticket-search-form-field" rootAttributes={{ 'data-ticket-search-for': id }}>
      <SearchField
        presentation="form-field"
        className="ticket-search-field__query"
        id={id}
        label={label}
        model={model}
        placeholder={placeholder}
        disabled={disabled}
        hint={hint}
        required={required}
        editAction={TICKET_SEARCH_ACTIONS.editToken.value}
        removeAction={TICKET_SEARCH_ACTIONS.removeToken.value}
        clearAction={TICKET_SEARCH_ACTIONS.clear.value}
        clearLabel={clearLabel}
        {...ticketSearchHelpTrailing(help, helpOpen)}
      />
      <TicketSearchSurfaceState id={id} model={model} open={!disabled} helpOpen={help && helpOpen} />
    </List>
  );
}
