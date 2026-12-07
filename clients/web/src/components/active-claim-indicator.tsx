import { type CssForegroundColor } from '@kerfjs/ui/css-values';
import { ProgressRing } from '@kerfjs/ui/progress-ring';

import type { ClaimEtaPresentation } from '../active-ticket-work';
import { ActiveClaimSpinner } from './active-claim-spinner';

/** The live-work symbol is determinate while an ETA is on track and indeterminate otherwise. */
export function ActiveClaimIndicator({
  label,
  eta,
  color,
}: {
  label: string;
  eta?: ClaimEtaPresentation;
  color?: CssForegroundColor;
}) {
  return eta?.kind === 'estimate' ? (
    <ProgressRing value={eta.percent} max={100} size="small" label={`${label}; ${eta.label}`} />
  ) : (
    <ActiveClaimSpinner label={label} color={color} />
  );
}
