import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { TerminalCard } from './terminal-card';
import type { MobileMagnifiedTerminal, TerminalDashboardSession } from './terminal-dashboard';

/**
 * How a terminal card sizes itself: `grid` takes the tile size its grid sets, and `aspect` takes its
 * container's width and an intrinsic height with a 5:3 viewport (HS2-0X36TX).
 */
export type TerminalCardFit = 'grid' | 'aspect';

export function FixedAspectTerminalCard({
  session,
  mode = 'preview',
  mobile,
  touchClipboard,
  fit = 'grid',
}: {
  session: TerminalDashboardSession;
  mode?: 'preview' | 'magnified';
  mobile?: MobileMagnifiedTerminal;
  /** Touch-first desktop: show the Copy and Paste toolbar actions (HS2-5DHHPV). */
  touchClipboard?: boolean;
  /** `grid` (default) sizes from the enclosing grid; `aspect` fills the container's width at 5:3. */
  fit?: TerminalCardFit;
}) {
  return <TerminalCard session={session} mode={mode} mobile={mobile} touchClipboard={touchClipboard} fit={fit} />;
}
