import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';
import './terminal-session.css';

import { keyFor } from './terminal-card';
import type { TerminalDashboardSession } from './terminal-dashboard';

export function TerminalSession({
  session,
  active = true,
  mobile = false,
  focus = false,
}: {
  session: TerminalDashboardSession;
  active?: boolean;
  /** Phone presentation: the scaled xterm is clipped rather than scrolled by its viewport. */
  mobile?: boolean;
  /** Focus-mode presentation: the viewport drops its inset and fills the focused surface. */
  focus?: boolean;
}) {
  return (
    <section
      class="terminal-session"
      data-key={keyFor(session)}
      data-mobile={String(mobile)}
      data-focus={String(focus)}
      data-component="terminal-session"
      data-terminal-key={keyFor(session)}
      hidden={!active}
      aria-label={`${session.title ?? session.id} Terminal`}
    >
      <div
        class="terminal-viewport terminal-viewport--dedicated"
        data-key={`dedicated-viewport:${keyFor(session)}`}
        data-morph-skip
        data-component="terminal-viewport"
        data-display-mode="interactive"
        data-mount-policy="keep-alive"
        data-project-id={session.projectId}
        data-terminal-id={session.id}
        aria-label={`${session.title ?? session.id} interactive terminal`}
      />
    </section>
  );
}
