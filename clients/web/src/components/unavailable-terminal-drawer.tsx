import '@kerfjs/ui/layout.css';

import { Button } from '@kerfjs/ui/button';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';

import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import type { UnavailableRegionMessage } from '../project-unavailable-shell';

/**
 * The terminal drawer's content while the selected project is not ready (HS2-H0QGK7): an empty state
 * with the drawer's own Hide action, since the project's terminal toolbar is not available.
 */
export function UnavailableTerminalDrawer({ message }: { message: UnavailableRegionMessage }) {
  return (
    <List fill hAlign="center" vAlign="middle" rootAttributes={{ 'data-project-unavailable-region': 'drawer' }}>
      <EmptyState
        title={message.title}
        detail={message.detail}
        action={
          <Button size="compact" action={TERMINALS_ACTIONS.toggleTerminalDrawer.value}>
            Hide Terminal Drawer
          </Button>
        }
      />
    </List>
  );
}
