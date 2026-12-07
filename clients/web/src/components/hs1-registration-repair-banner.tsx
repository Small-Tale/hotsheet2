import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Database } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { ShellBanner } from './shell-banner';

export function Hs1RegistrationRepairBanner({
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  hostActionsAvailable?: boolean;
} = {}) {
  const reason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable);
  return (
    <ShellBanner
      component="hs1-cleanup-banner"
      title="Hot Sheet 1 may reopen this imported project"
      detail={['An old saved-project or channel registration remains after the local database was removed.', reason]
        .filter(Boolean)
        .join(' ')}
      tone="warning"
      actionPlacement="below"
      icon={<LucideIcon icon={Database} name="database" />}
      action={
        <>
          <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.dismissHs1Cleanup.attrs}>
            Dismiss
          </button>
          <button
            type="button"
            {...PROJECT_LIFECYCLE_ACTIONS.removeHs1Data.attrs}
            disabled={Boolean(reason)}
            title={reason}
          >
            Repair Old App Registration…
          </button>
        </>
      }
    />
  );
}
