import { type CssForegroundColor, foregroundColorVar } from '@kerfjs/ui/css-values';
import { LoadingSpinner } from '@kerfjs/ui/loading-spinner';

/** The live-claim spinner's pixel size, converted to rem by Kerf. */
export const ACTIVE_CLAIM_SPINNER_SIZE = 16.8;

/**
 * The live-claim activity spinner shared by ticket rows and the inspector/reader header (HS2-XQMDQB,
 * HS2-QKNQXC). Kerf owns its size and color through LoadingSpinner props. Since Kerf beta.139 the spinner
 * rotates its whole svg box with `transform` (KF-M4WWRW), which WebKit and Chromium composite, so an idle
 * app showing live claims does no per-frame repaint or style work (HS2-GFZYCZ, HS2-Y913AE).
 */
export function ActiveClaimSpinner({
  label,
  color = foregroundColorVar('--hs-ticket-state-up-next'),
}: {
  label: string;
  color?: CssForegroundColor;
}) {
  return <LoadingSpinner label={label} size={ACTIVE_CLAIM_SPINNER_SIZE} color={color} />;
}
