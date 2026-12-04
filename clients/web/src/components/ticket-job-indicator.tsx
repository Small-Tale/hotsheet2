import { Badge } from '@kerfjs/ui/badge';

import type { TicketJobIndicatorPresentation } from '../ticket-jobs';

/** A read-only Job badge; a live Job never creates a ticket claim or changes its workflow. */
export function TicketJobIndicator({ indicator }: { indicator: TicketJobIndicatorPresentation }) {
  return (
    <Badge
      size="compact"
      appearance="outline"
      label={indicator.label}
      title={indicator.label}
      rootAttributes={{ 'data-ticket-jobs': String(indicator.count) }}
    >
      {indicator.count === 1 ? 'Job' : `${indicator.count} Jobs`}
    </Badge>
  );
}
