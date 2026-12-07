import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Trash2 } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { ShellBanner } from './shell-banner';

export function Hs1CleanupBanner({
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  hostActionsAvailable?: boolean;
} = {}) {
  const reason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable);
  return (
    <ShellBanner
      component="hs1-cleanup-banner"
      title="Hot Sheet 1 import is safely backed up"
      detail={['The old local Hot Sheet 1 files can now be removed.', reason].filter(Boolean).join(' ')}
      tone="success"
      actionPlacement="below"
      icon={<LucideIcon icon={Trash2} name="trash-2" />}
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
            Delete Old Files…
          </button>
        </>
      }
    />
  );
}
