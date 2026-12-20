/**
 * HS2-9RNVS5: this browser's own mTLS device certificate, as the server answers `GET /cert-renewal`
 * (docs/contracts/v1/openapi.yaml `DeviceRenewalStatus`, docs/08 §8.2.2). A browser using an
 * OS-installed certificate cannot store a renewal itself, so it asks the host to renew, and once the
 * host approves it collects the renewal once as a password-protected `.p12` with the passphrase shown
 * once. Everything here is pure.
 */
import { DAY_SECONDS, daysLeftPhrase } from './remote-session-lifetime';

/** The states a device sees for its own certificate. */
export type DeviceCertificateState = 'ok' | 'reminder' | 'renewal_requested' | 'awaiting_device';

export interface DeviceCertificateStatus {
  name: string;
  issued_at: number;
  expires_at: number;
  state: DeviceCertificateState;
  reminder_days_left: number | null;
  renewal_requested_at: number | null;
  /** An approved renewal waits for this certificate. */
  ready: boolean;
  /** When this certificate collected its renewal as a one-time `.p12`. */
  collected_at: number | null;
}

const STATES: readonly string[] = ['ok', 'reminder', 'renewal_requested', 'awaiting_device'];

const integer = (value: unknown) => typeof value === 'number' && Number.isInteger(value);
const optionalInteger = (value: unknown): number | null => (integer(value) ? (value as number) : null);

/** Parse the server's answer, or `undefined` for anything that is not one (another server's shape). */
export function parseDeviceCertificateStatus(value: unknown): DeviceCertificateStatus | undefined {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return undefined;
  const body = value as Record<string, unknown>;
  if (typeof body.name !== 'string' || body.name === '') return undefined;
  if (!integer(body.issued_at) || !integer(body.expires_at)) return undefined;
  if (typeof body.state !== 'string' || !STATES.includes(body.state)) return undefined;
  if (typeof body.ready !== 'boolean') return undefined;
  return {
    name: body.name,
    issued_at: body.issued_at as number,
    expires_at: body.expires_at as number,
    state: body.state as DeviceCertificateState,
    reminder_days_left: optionalInteger(body.reminder_days_left),
    renewal_requested_at: optionalInteger(body.renewal_requested_at),
    ready: body.ready,
    collected_at: optionalInteger(body.collected_at),
  };
}

/** Whether a page loaded over `protocol` may read its own certificate: only HTTPS carries a client
 * certificate, so a plain-HTTP or desktop page never asks. */
export const deviceCertificateReadable = (protocol: string) => protocol === 'https:';

/** What the banner offers: ask the host, download the approved renewal, or nothing more to do here. */
export type DeviceCertificateAction = 'request' | 'download' | 'none';

/** The banner to show for this browser's certificate. */
export interface DeviceCertificateNotice {
  /** Renew Soon, Renewal Requested, Renewal Ready or Renewal Downloaded. */
  stage: 'reminder' | 'requested' | 'ready' | 'downloaded';
  title: string;
  detail: string;
  action: DeviceCertificateAction;
}

/** Whole days before `expires_at`, never negative. */
function daysBefore(expiresAt: number, now: number) {
  return Math.max(0, Math.ceil((expiresAt - now) / DAY_SECONDS));
}

/**
 * The banner for `status` at `now` (seconds), or `undefined` when nothing needs attention: a certificate
 * outside its reminder days. `formatTime` names the download time.
 */
export function deviceCertificateNotice(
  status: DeviceCertificateStatus | undefined,
  now: number,
  formatTime: (seconds: number) => string,
): DeviceCertificateNotice | undefined {
  if (!status) return undefined;
  const expires = daysLeftPhrase(daysBefore(status.expires_at, now));
  if (status.state === 'awaiting_device' && status.collected_at !== null)
    return {
      stage: 'downloaded',
      title: 'Import the renewed certificate',
      detail: `Downloaded ${formatTime(status.collected_at)}. Import ${renewalPackageName(status.name)} into this computer’s or browser’s certificate store with its passphrase, then restart the browser. If the download was lost, ask the host to renew the certificate again.`,
      action: 'none',
    };
  if (status.state === 'awaiting_device' && status.ready)
    return {
      stage: 'ready',
      title: 'Renewed certificate ready',
      detail: `The host renewed the certificate ${status.name}. Download it once, import it into this computer’s or browser’s certificate store, then restart the browser. The current certificate expires ${expires}.`,
      action: 'download',
    };
  if (status.state === 'renewal_requested')
    return {
      stage: 'requested',
      title: 'Certificate renewal requested',
      detail: `The certificate ${status.name} expires ${expires}. The host approves the renewal in App Settings → Devices; then download it here.`,
      action: 'none',
    };
  if (status.state === 'reminder')
    return {
      stage: 'reminder',
      title: 'Renew this browser’s certificate',
      detail: `The certificate ${status.name} expires ${expires}. Ask the host to renew it, then download the renewal here.`,
      action: 'request',
    };
  return undefined;
}

/** The status after this page collected its `.p12` at `now`, until the server reports it again. */
export function collectedStatus(status: DeviceCertificateStatus, now: number): DeviceCertificateStatus {
  return { ...status, ready: false, collected_at: now };
}

/** The `.p12` file this certificate's renewal downloads as (`hotsheet_tls::p12_file_name`). */
export const renewalPackageName = (name: string) => `${name}-renewal.p12`;

/** Why the server refused `POST /cert-renewal/fetch-p12`, in words the person can act on. */
export function devicePackageRefusal(code: string | undefined, message: string | undefined): string {
  if (code === 'already_collected')
    return 'This renewal was already downloaded, so it cannot be downloaded again. Ask the host to renew the certificate again (App Settings → Devices → Renew Certificate), then download the new one here.';
  if (code === 'no_renewal')
    return 'The host has not approved a renewal for this certificate yet. Ask the host to renew it, then try again.';
  if (code === 'certificate_required' || code === 'certificate_unknown')
    return 'This browser did not present a certificate the host recognizes. Reload the page and choose the Hot Sheet certificate.';
  return message ?? 'The host refused the download.';
}
