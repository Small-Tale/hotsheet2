import { signal } from 'kerfjs';

import { copyText } from '../copy-text';
import {
  collectedStatus,
  type DeviceCertificateStatus,
  devicePackageRefusal,
  parseDeviceCertificateStatus,
  renewalPackageName,
} from '../device-certificate-model';
import { errorCodeOf, errorMessageOf, errorText } from '../json-value';
import { parseP12Export } from '../remote-devices-model';
import { base64Bytes, renewalFileName, saveDownload } from './remote-devices';

/** The device routes this page asks over its own mTLS connection (HS2-MSXYJN, HS2-9RNVS5). */
export const DEVICE_CERTIFICATE_PATHS = {
  status: '/cert-renewal',
  packageP12: '/cert-renewal/fetch-p12',
} as const;

/** The open Download Renewed Certificate… dialog; after the download it carries the passphrase once. */
export interface DeviceCertificateDialog {
  /** The downloaded file's name and the server's generated passphrase, once it answered. */
  downloaded?: { fileName: string; passphrase: string };
}

/**
 * This browser's own mTLS device certificate (HS2-9RNVS5, docs/08 §8.2.2). `load` reads
 * `GET /cert-renewal` once; it answers only when this page's requests reach the server over a verified
 * client certificate, so on any other connection (a paired session through the browser host, the
 * desktop app) the answer is a refusal and nothing shows. Nothing polls: `load` runs once per page, and
 * a request or download reports the server's new state in its own answer.
 *
 * Request Renewal asks the host (`POST /cert-renewal`). Once the host approves, Download Renewed
 * Certificate… collects the renewal once as a password-protected `.p12` (`POST /cert-renewal/fetch-p12`),
 * saves it through a one-off object URL, and shows the server's generated passphrase in the dialog only.
 * Closing the dialog drops the passphrase; it never reaches a toast or storage. A refusal (already
 * collected) stays in the dialog, where the person looks.
 */
export function createDeviceCertificateRenewal(
  dependencies: {
    request?: typeof fetch;
    showToast?: (message: string) => void;
    /** Saves the downloaded `.p12`; the browser's download by default. */
    save?: (blob: Blob, fileName: string) => void;
    /** Copies the passphrase; called synchronously from the click. */
    copy?: (text: string) => Promise<void>;
    /** Wall-clock seconds; injected for tests. */
    now?: () => number;
  } = {},
) {
  const request = dependencies.request ?? ((input, init) => fetch(input, init)),
    save = dependencies.save ?? saveDownload,
    copy = dependencies.copy ?? copyText,
    now = dependencies.now ?? (() => Math.floor(Date.now() / 1000));
  const status = signal<DeviceCertificateStatus | undefined>(undefined),
    dialog = signal<DeviceCertificateDialog | undefined>(undefined),
    busy = signal(false),
    error = signal('');
  let loaded = false;

  /** Read this page's own certificate once; any refusal or other answer leaves the banner hidden. */
  async function load() {
    if (loaded) return;
    loaded = true;
    try {
      const response = await request(DEVICE_CERTIFICATE_PATHS.status, {
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { accept: 'application/json' },
      });
      if (!response.ok) return;
      status.value = parseDeviceCertificateStatus(await response.json().catch(() => undefined));
    } catch {
      // No certificate surface on a page that cannot reach the device routes.
    }
  }

  /** Request Renewal: the host sees it as a Renewal Requested row, a badge and a notice. */
  async function requestRenewal() {
    if (busy.value) return false;
    busy.value = true;
    try {
      const response = await request(DEVICE_CERTIFICATE_PATHS.status, {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
      });
      const body: unknown = await response.json().catch(() => undefined);
      if (!response.ok) throw new Error(errorMessageOf(body) ?? 'The host did not accept the renewal request.');
      const next = parseDeviceCertificateStatus(body);
      if (next) status.value = next;
      dependencies.showToast?.('Asked the host to renew this browser’s certificate.');
      return true;
    } catch (reason) {
      dependencies.showToast?.(`Could not request the renewal. ${errorText(reason)}`.trim());
      return false;
    } finally {
      busy.value = false;
    }
  }

  /** Download Renewed Certificate… opens the dialog that says what downloads. */
  function openDownload() {
    error.value = '';
    dialog.value = {};
  }

  /** Close the dialog; a shown passphrase is dropped with it and never kept. */
  function closeDownload() {
    dialog.value = undefined;
    error.value = '';
  }

  /** Collect the renewal once, save the `.p12`, and show its passphrase in the dialog. */
  async function confirmDownload() {
    const open = dialog.value,
      current = status.value;
    if (!open || open.downloaded || !current || busy.value) return false;
    busy.value = true;
    error.value = '';
    try {
      const response = await request(DEVICE_CERTIFICATE_PATHS.packageP12, {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
      });
      const body: unknown = await response.json().catch(() => undefined);
      if (!response.ok) {
        const code = errorCodeOf(body);
        // A repeat means the key already left: nothing more waits for this page.
        if (code === 'already_collected' && current.collected_at === null) status.value = { ...current, ready: false };
        throw new Error(devicePackageRefusal(code, errorMessageOf(body)));
      }
      const answer = parseP12Export(body),
        bytes = base64Bytes(answer.p12_base64),
        fileName = renewalFileName(`attachment; filename="${answer.file_name}"`, current.name, '.p12');
      save(new Blob([bytes], { type: answer.media_type }), fileName);
      status.value = collectedStatus(current, now());
      // Shown only while this dialog stays open; a dialog closed meanwhile never shows it.
      if (dialog.value === open) dialog.value = { downloaded: { fileName, passphrase: answer.passphrase } };
      return true;
    } catch (reason) {
      error.value = errorText(reason) || `Could not download ${renewalPackageName(current.name)}.`;
      return false;
    } finally {
      busy.value = false;
    }
  }

  /** Copy the shown passphrase. Call it from the click, before any await, so Safari allows it. */
  function copyPassphrase() {
    const passphrase = dialog.value?.downloaded?.passphrase;
    if (!passphrase) return Promise.resolve(false);
    return copy(passphrase).then(
      () => {
        dependencies.showToast?.('Copied the passphrase.');
        return true;
      },
      (reason: unknown) => {
        dependencies.showToast?.(`Could not copy the passphrase. ${errorText(reason)}`.trim());
        return false;
      },
    );
  }

  return {
    status,
    dialog,
    busy,
    error,
    load,
    requestRenewal,
    openDownload,
    closeDownload,
    confirmDownload,
    copyPassphrase,
  };
}

export type DeviceCertificateRenewal = ReturnType<typeof createDeviceCertificateRenewal>;
