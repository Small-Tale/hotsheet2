import { Text } from '@kerfjs/ui/text';

import type { ClaimEtaPresentation } from '../active-ticket-work';

/** The time-left label remains beside the holder when the ring moves to the activity slot. */
export function ClaimEta({ eta }: { eta: ClaimEtaPresentation }) {
  return (
    <Text variant="span" tone="quiet" size="compact" wrap="nowrap" data-claim-eta={eta.kind} title={eta.title}>
      {eta.label}
    </Text>
  );
}
