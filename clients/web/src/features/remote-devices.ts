import { signal } from 'kerfjs';

import { canManageRemoteDevices } from '../client-origin';
import { copyText } from '../copy-text';
import { errorText } from '../json-value';
import { bridgeErrorMessage } from '../local-bridge-client';
import { remoteAuthAccessDenied } from '../remote-auth-client';
import {
  type DeviceEnrollment,
  parseP12Export,
  parseRemoteDeviceList,
  parseStartedEnrollment,
  type RemoteDeviceChange,
  type RemoteDeviceList,
  type RemoteDeviceRole,
} from '../remote-devices-model';

/** The bridge paths App Settings → Devices uses (HS2-DXM0YN). */
export const REMOTE_DEVICES_PATH = '/__hotsheet/remote-auth/owner';

/** The busy key of the host certificate row (HS2-MSXYJN). */
export const HOST_CERTIFICATE_ID = 'host-certificate';

/** Where the Devices category stands: not shown, loading, showing a list, or refused. */
export type RemoteDevicesState = 'idle' | 'loading' | 'ready' | 'forbidden';

/** Failure backoff for the device-list long poll: 1 s doubling to 30 s, reset by any answer. */
export const REMOTE_DEVICES_BACKOFF = { initialMs: 1_000, maxMs: 30_000 } as const;

/** HS2-6GZ1XX: the attachment name the host gave a renewal download, when it is a plain file name with
 * the expected extension (`.p12` for HS2-KQ8NEP); otherwise the name `hotsheet-cli cert export` users know. */
export function renewalFileName(disposition: string | null, name: string, extension = '.json'): string {
  const given = disposition ? /filename="([A-Za-z0-9._-]{1,128})"/.exec(disposition)?.[1] : undefined;
  return given && !given.startsWith('.') && given.endsWith(extension) ? given : `${name}-renewal${extension}`;
}

/** HS2-KQ8NEP: the two files Download Renewal… offers: the pairing bundle Hot Sheet imports, or a
 * password-protected `.p12` a phone, Keychain Access or a browser imports. */
export type RenewalDownloadFormat = 'bundle' | 'p12';

/** HS2-KQ8NEP: the open Download Renewal… dialog. After a `.p12` download it carries the host's
 * generated passphrase, shown this once; closing the dialog drops it. */
export interface RenewalDownloadDialog {
  name: string;
  format: RenewalDownloadFormat;
  /** The downloaded `.p12` file's name and its passphrase, once the host answered. */
  downloaded?: { fileName: string; passphrase: string };
}

export const DEVICE_ENROLLMENT_ID = 'device-enrollment';

export interface EnrollmentDraft {
  name: string;
  role: RemoteDeviceRole;
  host: string;
}

export interface EnrollmentDialog {
  draft: EnrollmentDraft;
  view?: DeviceEnrollment;
  /** Secrets remain only in the dialog which started enrollment. After redemption retain the
   * passphrase until Done, so the phone can import its newly downloaded file. */
  url?: string;
  passphrase?: string;
  caFingerprint?: string;
  owned?: boolean;
  /** The start receipt establishes which server and list cursor can supersede this view. */
  epoch?: string;
  serverId?: string;
  receiptRevision?: number;
  receiptReadGeneration?: number;
  unavailable?: boolean;
}

const activeEnrollment = (view?: DeviceEnrollment) => view?.phase === 'ready' || view?.phase === 'redeeming';

function defaultEnrollmentHost(hosts: readonly string[]): string {
  return hosts.find((host) => host !== 'localhost' && !host.startsWith('127.') && host !== '::1') ?? hosts[0] ?? '';
}

/** Decode standard base64 into bytes; refuses anything else (HS2-KQ8NEP). */
export function base64Bytes(text: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(text) || text.length % 4 !== 0)
    throw new Error('The host sent a damaged package.');
  return Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
}

/** Hand `blob` to the browser as a download named `fileName`, then drop the object URL so the key
 * material does not stay addressable (HS2-6GZ1XX). The desktop app saves it to Downloads. */
export function saveDownload(blob: Blob, fileName: string): void {
  const url = URL.createObjectURL(blob),
    link = document.createElement('a');
  link.href = url;
  link.download = fileName;
  link.hidden = true;
  document.body.append(link);
  link.click();
  link.remove();
  // The browser starts the download from the click; release the URL after this task.
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, 0);
}

/** Wait `ms` unless `signal` aborts first. */
function pause(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener(
      'abort',
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });
}

/**
 * App Settings → Devices (HS2-DXM0YN): the host's paired and pending browser devices. While the
 * category shows, one genuine long poll (`/remote-auth/owner/changes?after=<revision>`) keeps the list
 * current; a failure retries with bounded backoff, and nothing polls on a fixed interval. A 401 or
 * 403 means this session lacks the admin grant, which the category explains instead of retrying, and
 * asks the page to re-read its grants (`onForbidden`). `start` re-checks the grant on every call, so
 * the runtime effect that calls it follows a grant changed elsewhere without a reload (HS2-A3TDNH).
 */
export function createRemoteDevices(
  dependencies: {
    request?: typeof fetch;
    canManage?: () => boolean;
    /** A gated read answered 401 or 403: this page's grants may be stale (HS2-A3TDNH). */
    onForbidden?: () => void;
    showToast?: (message: string) => void;
    wait?: (ms: number, signal: AbortSignal) => Promise<void>;
    /** Saves a downloaded file; the browser's download by default (HS2-6GZ1XX). */
    save?: (blob: Blob, fileName: string) => void;
    /** Copies the `.p12` passphrase; called synchronously from the click (HS2-KQ8NEP). */
    copy?: (text: string) => Promise<void>;
  } = {},
) {
  const request = dependencies.request ?? ((input, init) => fetch(input, init)),
    canManage = dependencies.canManage ?? (() => canManageRemoteDevices()),
    wait = dependencies.wait ?? pause,
    save = dependencies.save ?? saveDownload,
    copy = dependencies.copy ?? copyText,
    onForbidden = dependencies.onForbidden;
  const list = signal<RemoteDeviceList | undefined>(undefined),
    state = signal<RemoteDevicesState>('idle'),
    readError = signal(''),
    writeError = signal(''),
    busy = signal<readonly string[]>([]),
    renewalDownload = signal<RenewalDownloadDialog | undefined>(undefined),
    enrollment = signal<EnrollmentDialog | undefined>(undefined);
  let enrollmentDialog: EnrollmentDialog | undefined;
  let readGeneration = 0;
  let running: AbortController | undefined;
  // A plain mirror of `list`: `start` runs inside the runtime's category effect, which must not
  // subscribe to every list update.
  let current: RemoteDeviceList | undefined;

  async function read(path: string, abort: AbortSignal): Promise<'ok' | 'forbidden' | 'failed' | 'aborted'> {
    const generation = ++readGeneration;
    try {
      const response = await request(path, { credentials: 'same-origin', signal: abort });
      if (remoteAuthAccessDenied(response.status)) return 'forbidden';
      const body: unknown = await response.json().catch(() => undefined);
      if (!response.ok) throw new Error(bridgeErrorMessage(body) ?? 'Could not load the device list.');
      const next = parseRemoteDeviceList(body);
      if (abort.aborted) return 'aborted';
      current = next;
      list.value = next;
      observeEnrollment(next, generation);
      state.value = 'ready';
      readError.value = '';
      return 'ok';
    } catch (reason) {
      if (abort.aborted) return 'aborted';
      readError.value = `Could not load the device list. ${errorText(reason)}`.trim();
      return 'failed';
    }
  }

  async function follow(abort: AbortSignal) {
    let backoff: number = REMOTE_DEVICES_BACKOFF.initialMs;
    while (!abort.aborted) {
      const outcome = await read(
        current ? `${REMOTE_DEVICES_PATH}/changes?after=${String(current.revision)}` : REMOTE_DEVICES_PATH,
        abort,
      );
      if (outcome === 'aborted') return;
      if (outcome === 'forbidden') {
        refuse();
        onForbidden?.();
        return;
      }
      if (outcome === 'ok') backoff = REMOTE_DEVICES_BACKOFF.initialMs;
      else {
        await wait(backoff, abort);
        backoff = Math.min(backoff * 2, REMOTE_DEVICES_BACKOFF.maxMs);
      }
    }
  }

  /** Show the refusal: stop following and drop the list this session may no longer see. A later
   * `start` with the grant back follows again. */
  function refuse() {
    running?.abort();
    running = undefined;
    current = undefined;
    list.value = undefined;
    state.value = 'forbidden';
    setEnrollment(undefined);
  }

  /** Begin following the list when the category shows; a second call keeps the running poll. Each call
   * re-checks the admin grant, so a caller re-running on a grant change starts or refuses (HS2-A3TDNH). */
  function start() {
    if (!canManage()) {
      refuse();
      return;
    }
    if (running) return;
    running = new AbortController();
    if (!current) state.value = 'loading';
    void follow(running.signal);
  }

  /** Stop following when the category hides. The last list stays for the next opening. */
  function stop() {
    running?.abort();
    running = undefined;
    // HS2-KQ8NEP: leaving the category closes Download Renewal… and forgets any passphrase.
    renewalDownload.value = undefined;
    closeEnrollment(false);
    // Written, never read: this runs inside the runtime's category effect.
    state.value = current ? 'ready' : 'idle';
  }

  /** Run one change; the long poll then reports the server's new list. */
  function change(id: string, failure: string, method: 'POST' | 'PATCH' | 'DELETE', path: string, body?: unknown) {
    return run(id, failure, async () => {
      await send(path, {
        method,
        ...(body === undefined ? {} : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }),
      });
    });
  }

  /** One request; a refusal throws the host's message. */
  async function send(path: string, init: RequestInit) {
    const response = await request(path, { ...init, credentials: 'same-origin' });
    if (!response.ok) {
      const answer: unknown = await response.json().catch(() => undefined);
      throw new Error(bridgeErrorMessage(answer) ?? 'The host refused the change.');
    }
    return response;
  }

  /** HS2-6GZ1XX: Download Renewal. The host hands the renewal over once; the long poll then shows the
   * row waiting for the device. Nothing is kept: the blob goes straight to the download. */
  function downloadCertificateRenewal(name: string) {
    return run(`certificate:${name}`, 'Could not download the renewal.', async () => {
      const response = await send(`${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}/export`, {
          method: 'POST',
          cache: 'no-store',
        }),
        blob = await response.blob();
      if (blob.size === 0) throw new Error('The host sent an empty renewal.');
      const fileName = renewalFileName(response.headers.get('content-disposition'), name);
      save(blob, fileName);
      dependencies.showToast?.(
        `Downloaded ${fileName}. Copy it privately to ${name}, import it there, then delete it.`,
      );
    });
  }

  /** HS2-KQ8NEP: Download Renewal… opens the format choice; the pairing bundle is the default. */
  function openRenewalDownload(name: string) {
    writeError.value = '';
    renewalDownload.value = { name, format: 'bundle' };
  }

  /** Choose the file format, until the download happened. */
  function chooseRenewalDownloadFormat(format: RenewalDownloadFormat) {
    const dialog = renewalDownload.value;
    if (dialog && !dialog.downloaded) renewalDownload.value = { ...dialog, format };
  }

  /** Close the dialog; a shown passphrase is dropped with it and never kept. */
  function closeRenewalDownload() {
    renewalDownload.value = undefined;
  }

  /** Download in the chosen format. The bundle closes the dialog; a `.p12` keeps it open to show its
   * passphrase once. A refusal keeps the dialog and shows the host's reason. */
  async function confirmRenewalDownload() {
    const dialog = renewalDownload.value;
    if (!dialog || dialog.downloaded) return false;
    if (dialog.format === 'bundle') {
      const done = await downloadCertificateRenewal(dialog.name);
      if (done && renewalDownload.value === dialog) renewalDownload.value = undefined;
      return done;
    }
    return run(`certificate:${dialog.name}`, 'Could not download the renewal.', async () => {
      const response = await send(`${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(dialog.name)}/export-p12`, {
          method: 'POST',
          cache: 'no-store',
        }),
        answer = parseP12Export(await response.json().catch(() => undefined)),
        // A non-empty, well-formed base64 field always holds at least one byte.
        bytes = base64Bytes(answer.p12_base64);
      const fileName = renewalFileName(`attachment; filename="${answer.file_name}"`, dialog.name, '.p12');
      save(new Blob([bytes], { type: answer.media_type }), fileName);
      // Shown only while this dialog stays open; a dialog closed meanwhile never shows it.
      if (renewalDownload.value === dialog)
        renewalDownload.value = { ...dialog, downloaded: { fileName, passphrase: answer.passphrase } };
      dependencies.showToast?.(
        `Downloaded ${fileName}. Copy it privately to ${dialog.name}, import it there with the passphrase, then delete it.`,
      );
    });
  }

  /** Copy the shown passphrase. Call it from the click, before any await, so Safari allows it. */
  function copyRenewalPassphrase() {
    const passphrase = renewalDownload.value?.downloaded?.passphrase;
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

  function setEnrollment(dialog: EnrollmentDialog | undefined) {
    enrollmentDialog = dialog;
    enrollment.value = dialog;
  }

  function observeEnrollment(next: RemoteDeviceList, generation: number) {
    const dialog = enrollmentDialog;
    if (!next.manager.local) {
      setEnrollment(undefined);
      return;
    }
    if (!dialog?.view) return;
    const previous = dialog.view;
    const differentHost = dialog.serverId !== next.server_id;
    const differentEpoch = dialog.epoch !== next.enrollment_epoch;
    // The outstanding long poll can predate the POST response or even belong to the host
    // before a restart. A subsequent read establishes the authoritative epoch.
    if (differentHost || differentEpoch) {
      if (generation <= (dialog.receiptReadGeneration ?? 0)) return;
    } else if (next.revision < (dialog.receiptRevision ?? 0) && next.enrollment?.id !== dialog.view.id) return;
    if (differentHost) {
      setEnrollment(undefined);
      return;
    }
    if (dialog.unavailable || !activeEnrollment(previous)) return;
    const view =
      next.enrollment?.id === previous.id
        ? next.enrollment
        : next.enrollment_history?.find((entry) => entry.id === previous.id);
    if (differentEpoch || !view) {
      // An unknown or restarted enrollment cannot establish that this particular package was
      // issued. Do not infer identity or retain an old passphrase from a reused name and role.
      setEnrollment({ ...dialog, unavailable: true, url: undefined, caFingerprint: undefined, passphrase: undefined });
      return;
    }
    if (view.phase === dialog.view.phase || view.phase === 'ready') return;
    if (view.phase === 'redeeming' || view.phase === 'downloaded') {
      setEnrollment({ ...dialog, view, url: undefined });
    } else {
      setEnrollment({ ...dialog, view, url: undefined, passphrase: undefined, caFingerprint: undefined });
    }
  }

  function openEnrollment() {
    const hosts = current?.enrollment_hosts;
    if (!current?.manager.local || !hosts?.length) return;
    writeError.value = '';
    const view = current.enrollment;
    setEnrollment(
      activeEnrollment(view) && view
        ? {
            draft: { name: view.name, role: view.role, host: view.host },
            view,
            epoch: current.enrollment_epoch,
            serverId: current.server_id,
            receiptRevision: current.revision,
          }
        : {
            draft: { name: '', role: 'read_only', host: defaultEnrollmentHost(hosts) },
          },
    );
  }

  function editEnrollment(draft: EnrollmentDraft) {
    const dialog = enrollmentDialog;
    if (!dialog || dialog.view || busy.value.includes(DEVICE_ENROLLMENT_ID)) return;
    if (dialog.draft.name === draft.name && dialog.draft.role === draft.role && dialog.draft.host === draft.host)
      return;
    setEnrollment({ ...dialog, draft });
  }

  async function cancelEnrollment(id: string) {
    try {
      await send(`${REMOTE_DEVICES_PATH}/enrollment/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        cache: 'no-store',
      });
      return true;
    } catch (reason) {
      const message = errorText(reason);
      writeError.value = message;
      dependencies.showToast?.(`Could not cancel enrollment. ${message}`);
      return false;
    }
  }

  /** A closed form never reveals a late answer. Cancel an owned unredeemed link when leaving
   * Settings; an enrollment started by the CLI or another manager needs explicit cancellation. */
  function closeEnrollment(explicit = true) {
    const dialog = enrollmentDialog;
    setEnrollment(undefined);
    if (dialog?.view?.phase === 'ready' && !dialog.unavailable && (dialog.owned || explicit))
      void cancelEnrollment(dialog.view.id);
  }

  async function confirmEnrollment(draft: EnrollmentDraft) {
    const dialog = enrollmentDialog;
    if (!dialog || dialog.view || !current?.manager.local) return false;
    const serverId = current.server_id;
    return run(DEVICE_ENROLLMENT_ID, 'Could not start device enrollment.', async () => {
      const response = await send(`${REMOTE_DEVICES_PATH}/enrollment`, {
        method: 'POST',
        cache: 'no-store',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ ...draft, ttl_seconds: 600 }),
      });
      const answer = parseStartedEnrollment(await response.json().catch(() => undefined));
      if (enrollmentDialog !== dialog) {
        await cancelEnrollment(answer.id);
        return;
      }
      const { url, passphrase, ca_fingerprint, epoch, revision, ...view } = answer;
      setEnrollment({
        draft,
        view,
        url,
        passphrase,
        caFingerprint: ca_fingerprint,
        owned: true,
        epoch,
        serverId,
        receiptRevision: revision,
        receiptReadGeneration: readGeneration,
      });
      if (current) observeEnrollment(current, readGeneration);
    });
  }

  function copyEnrollmentValue(field: 'url' | 'passphrase') {
    const value = enrollmentDialog?.[field];
    if (!value) return Promise.resolve(false);
    return copy(value).then(
      () => {
        dependencies.showToast?.(field === 'url' ? 'Copied the enrollment link.' : 'Copied the passphrase.');
        return true;
      },
      (reason: unknown) => {
        dependencies.showToast?.(`Could not copy. ${errorText(reason)}`.trim());
        return false;
      },
    );
  }

  /**
   * Run one change per selected row (HS2-6348BN): one at a time, so a refusal stops none of the others,
   * with every row marked busy, then one toast naming the refusals. One row is the single `change`. The
   * long poll then shows the host's new list once. Returns how many the host accepted.
   */
  async function changeMany(
    ids: readonly string[],
    /** The toast lead for one row, then for several. */
    failure: readonly [one: string, many: string],
    method: 'POST' | 'DELETE',
    path: (id: string) => string,
    body?: (id: string) => unknown,
    busyId: (id: string) => string = (id) => id,
  ) {
    const pending = [...new Set(ids)].filter((id) => !busy.value.includes(busyId(id)));
    const [only] = pending;
    if (only === undefined) return 0;
    if (pending.length === 1) return (await change(busyId(only), failure[0], method, path(only), body?.(only))) ? 1 : 0;
    const marks = pending.map(busyId);
    busy.value = [...busy.value, ...marks];
    writeError.value = '';
    let accepted = 0;
    const refusals: string[] = [];
    try {
      for (const id of pending) {
        const payload = body?.(id);
        try {
          await send(path(id), {
            method,
            ...(payload === undefined
              ? {}
              : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(payload) }),
          });
          accepted += 1;
        } catch (reason) {
          refusals.push(`${rowName(id)}: ${errorText(reason)}`);
        }
      }
      if (refusals.length > 0) {
        writeError.value = refusals.join(' · ');
        dependencies.showToast?.(
          `${failure[1]} ${String(refusals.length)} of ${String(pending.length)} refused. ${writeError.value}`,
        );
      }
      return accepted;
    } finally {
      busy.value = busy.value.filter((item) => !marks.includes(item));
    }
  }

  /** A row's name for a refusal message: its label, else its id or certificate name. */
  function rowName(id: string) {
    return (
      current?.pending.find((request) => request.id === id)?.label ??
      current?.devices.find((device) => device.id === id)?.label ??
      id
    );
  }

  /** Run one row command with its busy mark; a failure shows in the region and as a toast. */
  async function run(id: string, failure: string, work: () => Promise<void>) {
    if (busy.value.includes(id)) return false;
    busy.value = [...busy.value, id];
    writeError.value = '';
    try {
      await work();
      return true;
    } catch (reason) {
      const message = errorText(reason);
      writeError.value = message;
      dependencies.showToast?.(`${failure} ${message}`);
      return false;
    } finally {
      busy.value = busy.value.filter((item) => item !== id);
    }
  }

  return {
    list,
    state,
    readError,
    writeError,
    busy,
    start,
    stop,
    approve: (id: string, role: RemoteDeviceRole, grants: { admin?: boolean; local?: boolean } = {}) =>
      change(id, 'Could not approve the pairing request.', 'POST', `${REMOTE_DEVICES_PATH}/approve`, {
        id,
        role,
        ...grants,
      }),
    reject: (id: string) =>
      change(id, 'Could not reject the pairing request.', 'POST', `${REMOTE_DEVICES_PATH}/reject`, { id }),
    update: (id: string, update: RemoteDeviceChange) =>
      change(
        id,
        'Could not update device access.',
        'PATCH',
        `${REMOTE_DEVICES_PATH}/devices/${encodeURIComponent(id)}`,
        update,
      ),
    revoke: (id: string) =>
      change(id, 'Could not revoke the device.', 'DELETE', `${REMOTE_DEVICES_PATH}/devices/${encodeURIComponent(id)}`),
    /** HS2-MSXYJN: approve a certificate renewal the device collects on its next connection. */
    renewCertificate: (name: string) =>
      change(
        `certificate:${name}`,
        'Could not renew the certificate.',
        'POST',
        `${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}/renew`,
      ),
    downloadCertificateRenewal,
    /** HS2-KQ8NEP: the Download Renewal… dialog: its state and commands. */
    enrollment,
    openEnrollment,
    editEnrollment,
    confirmEnrollment,
    closeEnrollment,
    copyEnrollmentValue,
    renewalDownload,
    openRenewalDownload,
    chooseRenewalDownloadFormat,
    confirmRenewalDownload,
    closeRenewalDownload,
    copyRenewalPassphrase,
    /** HS2-MSXYJN: change a certificate's role; the host keeps the others' access. */
    setCertificateRole: (name: string, role: RemoteDeviceRole) =>
      change(
        `certificate:${name}`,
        'Could not change the certificate’s access.',
        'PATCH',
        `${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}`,
        { role },
      ),
    /** HS2-MSXYJN: revoke a device certificate (mid-renewal, both of its certificates). */
    revokeCertificate: (name: string) =>
      change(
        `certificate:${name}`,
        'Could not revoke the certificate.',
        'DELETE',
        `${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}`,
      ),
    /** HS2-MSXYJN: re-sign the host certificate with the same authority; devices keep working. */
    renewHostCertificate: () =>
      change(
        HOST_CERTIFICATE_ID,
        'Could not renew the host certificate.',
        'POST',
        `${REMOTE_DEVICES_PATH}/host-certificate/renew`,
      ),
    /** HS2-6348BN: approve the selected pairing requests with one role. */
    approveMany: (ids: readonly string[], role: RemoteDeviceRole) =>
      changeMany(
        ids,
        ['Could not approve the pairing request.', 'Could not approve every pairing request.'],
        'POST',
        () => `${REMOTE_DEVICES_PATH}/approve`,
        (id) => ({ id, role }),
      ),
    /** HS2-6348BN: reject the selected pairing requests. */
    rejectMany: (ids: readonly string[]) =>
      changeMany(
        ids,
        ['Could not reject the pairing request.', 'Could not reject every pairing request.'],
        'POST',
        () => `${REMOTE_DEVICES_PATH}/reject`,
        (id) => ({ id }),
      ),
    /** HS2-6348BN: renew the selected paired devices. */
    renewMany: (ids: readonly string[]) =>
      changeMany(
        ids,
        ['Could not renew the device.', 'Could not renew every device.'],
        'POST',
        (id) => `${REMOTE_DEVICES_PATH}/devices/${encodeURIComponent(id)}/renew`,
      ),
    /** HS2-6348BN: revoke the selected paired devices. */
    revokeMany: (ids: readonly string[]) =>
      changeMany(
        ids,
        ['Could not revoke the device.', 'Could not revoke every device.'],
        'DELETE',
        (id) => `${REMOTE_DEVICES_PATH}/devices/${encodeURIComponent(id)}`,
      ),
    /** HS2-6348BN: approve renewals for the selected device certificates. */
    renewCertificates: (names: readonly string[]) =>
      changeMany(
        names,
        ['Could not renew the certificate.', 'Could not renew every certificate.'],
        'POST',
        (name) => `${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}/renew`,
        undefined,
        (name) => `certificate:${name}`,
      ),
    /** HS2-6348BN: revoke the selected device certificates. */
    revokeCertificates: (names: readonly string[]) =>
      changeMany(
        names,
        ['Could not revoke the certificate.', 'Could not revoke every certificate.'],
        'DELETE',
        (name) => `${REMOTE_DEVICES_PATH}/certificates/${encodeURIComponent(name)}`,
        undefined,
        (name) => `certificate:${name}`,
      ),
    /** Renew a device in place, before or after it expired (HS2-4B0KSD). */
    renew: (id: string) =>
      change(
        id,
        'Could not renew the device.',
        'POST',
        `${REMOTE_DEVICES_PATH}/devices/${encodeURIComponent(id)}/renew`,
      ),
  };
}

export type RemoteDevices = ReturnType<typeof createRemoteDevices>;
