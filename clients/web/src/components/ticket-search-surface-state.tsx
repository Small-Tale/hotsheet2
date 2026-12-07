import '@kerfjs/ui/search-field.css';

import { type SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { computed, type ReadonlySignal } from 'kerfjs';

import { activeDatePrefix } from '../inline-search';

/**
 * The declarative state of one field's floating surfaces, read by `wireTicketSearchFields`, which
 * opens and closes the Kerf anchored surfaces to match (HS2-8TE69P). An empty `data-date-prefix`,
 * or `data-surfaces-open="false"`, means no date helper.
 */
export function TicketSearchSurfaceState({
  id,
  model,
  open,
  helpOpen,
}: {
  id: string;
  model: SearchFieldModel;
  open: boolean;
  helpOpen: boolean;
}) {
  return (
    <span
      hidden
      data-ticket-search-surface-state
      data-ticket-search-for={id}
      data-surfaces-open={String(open)}
      data-date-prefix={typedDatePrefix(model)}
      data-help-open={String(open && helpOpen)}
    />
  );
}

const typedDatePrefixes = new WeakMap<SearchFieldModel, ReadonlySignal<string>>();

/**
 * The lifecycle date filter being typed, bound straight onto the surface marker's attribute: the
 * field's render never reads the per-keystroke model state, so typing does not re-render the host
 * (HS2-X72PD6). One stable `computed` per model keeps the binding from going stale.
 */
function typedDatePrefix(model: SearchFieldModel): ReadonlySignal<string> {
  let prefix = typedDatePrefixes.get(model);
  if (!prefix) {
    prefix = computed(() => activeDatePrefix(model.state.value.query) ?? '');
    typedDatePrefixes.set(model, prefix);
  }
  return prefix;
}
