import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import './quick-ticket-composer.css';

import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Plus } from 'lucide';

import { SEARCH_AND_COMPOSER_ACTIONS, SEARCH_AND_COMPOSER_TARGETS } from '../interaction-attrs/search-and-composer';
import { SHELL_AND_GLOBAL_TARGETS } from '../interaction-attrs/shell-and-global';
import { NEW_TICKET_LAUNCHER_DROP_KEY } from '../ticket-drop-target';

/**
 * The pill that opens the quick ticket composer and accepts dropped tickets or files. `size`
 * `compact` is the shorter trigger a narrow heading toolbar uses, such as the ticket rail's
 * (HS2-8FS5BJ); `default` is the workspace tab bar's.
 */
export function QuickTicketLauncher({
  attachmentsEnabled = true,
  label = 'New ticket…',
  size = 'default',
  dropTarget = false,
  disabledReason,
}: {
  attachmentsEnabled?: boolean;
  label?: string;
  size?: 'default' | 'compact';
  dropTarget?: boolean;
  /** Disable the launcher and its drop target while the selected project is not ready (HS2-H0QGK7). */
  disabledReason?: string;
} = {}) {
  // The app-owned drop shell carries drag feedback without styling Kerf's Button root. A disabled
  // launcher keeps its place and size but carries neither the action nor the drop targets.
  return (
    <span
      class="quick-ticket-composer__launcher"
      data-size={size}
      data-component="quick-ticket-composer-launcher"
      {...(disabledReason
        ? {}
        : {
            ...SEARCH_AND_COMPOSER_ACTIONS.expandTicketComposer.attrs,
            ...SEARCH_AND_COMPOSER_TARGETS.newTicketDropTarget.attrs,
            ...SHELL_AND_GLOBAL_TARGETS.duplicateTicketDropAction.attrs,
            'data-ticket-drop-key': NEW_TICKET_LAUNCHER_DROP_KEY,
          })}
      data-dragging-ticket={dropTarget && !disabledReason ? 'true' : undefined}
    >
      <Button
        tone="brand"
        shape="pill"
        size={size}
        disabled={Boolean(disabledReason)}
        icon={<LucideIcon size="s" icon={Plus} name="plus" />}
        title={
          disabledReason ??
          (attachmentsEnabled
            ? 'Create a new ticket, drop tickets to duplicate, or drop attachment files here'
            : 'Create a new ticket or drop tickets to duplicate')
        }
      >
        {label}
      </Button>
    </span>
  );
}
