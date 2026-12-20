import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { KeyRound } from 'lucide';

import type { DeviceCertificateNotice } from '../device-certificate-model';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { ShellBanner } from './shell-banner';

/**
 * This browser's own mTLS device certificate needs attention (HS2-9RNVS5, docs/08 §8.2.2): Renew Soon
 * offers Request Renewal, an approved renewal offers Download Renewed Certificate…, and a requested or
 * downloaded renewal says what happens next. `busy` marks the action while its request runs.
 */
export function DeviceCertificateBanner({ notice, busy = false }: { notice: DeviceCertificateNotice; busy?: boolean }) {
  const action =
    notice.action === 'request' ? (
      <Button
        size="compact"
        shape="pill"
        action={NOTIFICATIONS_AND_LINKS_ACTIONS.requestDeviceCertificateRenewal.value}
        loading={busy}
        disabled={busy}
      >
        Request Renewal
      </Button>
    ) : notice.action === 'download' ? (
      <Button
        size="compact"
        shape="pill"
        action={NOTIFICATIONS_AND_LINKS_ACTIONS.openDeviceCertificateDownload.value}
        disabled={busy}
      >
        Download Renewed Certificate…
      </Button>
    ) : undefined;
  return (
    <ShellBanner
      component="device-certificate-banner"
      title={notice.title}
      detail={notice.detail}
      tone={notice.stage === 'reminder' ? 'warning' : 'info'}
      actionPlacement="below"
      icon={<LucideIcon icon={KeyRound} name="key-round" />}
      action={action}
      rootAttributes={{ 'data-device-certificate-stage': notice.stage }}
    />
  );
}
