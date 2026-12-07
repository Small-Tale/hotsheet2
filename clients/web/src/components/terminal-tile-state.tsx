import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { Badge } from '@kerfjs/ui/badge';

/** A terminal tile's liveness as a labeled Kerf status dot: busy or working (success), idle or ready (neutral), or exited (danger). */
export function TileState({ state }: { state: string }) {
  // The app-owned wrapper keeps the state's hover explanation; Kerf's Badge carries the accessible name.
  return (
    <span class="terminal-tile__state" title={state}>
      <Badge
        size="dot"
        tone={state === 'Busy' || state === 'Working' ? 'success' : state === 'Exited' ? 'danger' : 'neutral'}
        label={state}
      />
    </span>
  );
}
