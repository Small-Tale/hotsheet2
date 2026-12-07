import type { AttrSpec } from 'kerfjs';

import { FlowBackButton } from './flow-back-button';

/**
 * The "Ticket source types" back control at the top of a ticket-source setup screen. The provider
 * form and the ticket-source setup dialog's other screens (the remote backup form) compose it
 * with their own back action (HS2-WP69TD).
 */
export function ProviderSetupBackButton({ action }: { action: AttrSpec<'data-action'> }) {
  // The one chevron back affordance shared by multi-screen setup dialogs (HS2-WJ4JDW).
  return <FlowBackButton action={action.value} label="Ticket source types" />;
}
