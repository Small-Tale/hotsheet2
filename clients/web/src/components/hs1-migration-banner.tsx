import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Database } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { ShellBanner } from './shell-banner';

export function Hs1MigrationBanner({
  databasePath,
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  databasePath: string;
  hostActionsAvailable?: boolean;
}) {
  const reason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable);
  return (
    <ShellBanner
      component="hs1-migration-banner"
      title="Hot Sheet 1 data is available to import"
      detail={[databasePath, reason].filter(Boolean).join(' ')}
      tone="info"
      icon={<LucideIcon icon={Database} name="database" />}
      action={
        <button
          type="button"
          {...PROJECT_LIFECYCLE_ACTIONS.openHs1Migration.attrs}
          disabled={Boolean(reason)}
          title={reason}
        >
          Import…
        </button>
      }
    />
  );
}
