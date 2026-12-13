import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { CircleFadingArrowUp, ShieldAlert } from 'lucide';

import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { ShellBanner } from './shell-banner';

/**
 * The host now serves a newer web client than the bundle this page loaded (HS2-KPJWBK). It is a
 * persistent, dismissible info strip, never an automatic reload: Reload first flushes unsaved text
 * edits through the same path as leaving the page (HS2-RE1PS6).
 */
export function ClientUpdateNoticeBanner({ rebuildServerName }: { rebuildServerName?: string } = {}) {
  const rebuild = rebuildServerName !== undefined;
  return (
    <ShellBanner
      component="client-update-notice-banner"
      title={
        rebuild ? `${rebuildServerName} uses an incompatible protocol.` : 'A newer version of Hot Sheet is available'
      }
      detail={
        rebuild
          ? 'Rebuild and restart Hot Sheet on that machine.'
          : 'Reload to use it. Unsaved edits are saved before the page reloads.'
      }
      tone={rebuild ? 'warning' : 'info'}
      actionPlacement="below"
      icon={
        rebuild ? (
          <LucideIcon icon={ShieldAlert} name="shield-alert" />
        ) : (
          <LucideIcon icon={CircleFadingArrowUp} name="circle-fading-arrow-up" />
        )
      }
      action={
        rebuild ? undefined : (
          <>
            <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.dismissClientUpdateNotice.attrs}>
              Dismiss
            </button>
            <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.reloadForClientUpdate.attrs}>
              Reload
            </button>
          </>
        )
      }
    />
  );
}
