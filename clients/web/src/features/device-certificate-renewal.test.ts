import { describe, expect, it, vi } from 'vitest';

import type { DeviceCertificateStatus } from '../device-certificate-model';
import { createDeviceCertificateRenewal, DEVICE_CERTIFICATE_PATHS } from './device-certificate-renewal';

const DAY = 86_400;
const NOW = 1_800_000_000;
const PASSPHRASE = 'aaaa-bbbb-cccc-dddd-eeee-ffff';

function status(extra: Partial<DeviceCertificateStatus> = {}): DeviceCertificateStatus {
  return {
    name: 'synthetic-browser',
    issued_at: NOW - 50 * DAY,
    expires_at: NOW + 40 * DAY,
    state: 'reminder',
    reminder_days_left: 40,
    renewal_requested_at: null,
    ready: false,
    collected_at: null,
    ...extra,
  };
}

const p12Answer = (extra: Record<string, unknown> = {}) => ({
  file_name: 'synthetic-browser-renewal.p12',
  media_type: 'application/x-pkcs12',
  p12_base64: btoa('synthetic-package'),
  passphrase: PASSPHRASE,
  friendly_name: 'synthetic-browser',
  fingerprint: 'f'.repeat(64),
  algorithm: 'pbeWithSHAAnd3-KeyTripleDES-CBC, HMAC-SHA1 MAC',
  ...extra,
});

/** The device routes as a scripted server: each answer is queued in order. */
function server(...answers: Response[]) {
  const request = vi.fn<typeof fetch>(() => {
    const next = answers.shift();
    return next ? Promise.resolve(next) : Promise.reject(new Error('unexpected request'));
  });
  return request;
}

const pathOf = (call: Parameters<typeof fetch>) => (typeof call[0] === 'string' ? call[0] : '');

describe('HS2-9RNVS5 this browser’s certificate renewal', () => {
  it('reads its certificate once and stays hidden on any refusal', async () => {
    const request = server(Response.json(status()));
    const renewal = createDeviceCertificateRenewal({ request });
    await renewal.load();
    await renewal.load();
    expect(request).toHaveBeenCalledTimes(1);
    expect(pathOf(request.mock.calls[0] ?? [''])).toBe(DEVICE_CERTIFICATE_PATHS.status);
    expect(request.mock.calls[0]?.[1]).toMatchObject({ credentials: 'same-origin', cache: 'no-store' });
    expect(renewal.status.value?.name).toBe('synthetic-browser');

    for (const answer of [
      Response.json({ error: 'a device certificate is required', code: 'certificate_required' }, { status: 401 }),
      Response.json({ error: 'not found' }, { status: 404 }),
      new Response('<html>', { status: 200 }),
    ]) {
      const hidden = createDeviceCertificateRenewal({ request: server(answer) });
      await hidden.load();
      expect(hidden.status.value).toBeUndefined();
    }
    const offline = createDeviceCertificateRenewal({
      request: vi.fn<typeof fetch>().mockRejectedValue(new Error('x')),
    });
    await offline.load();
    expect(offline.status.value).toBeUndefined();
  });

  it('requests a renewal, reports the server’s new state, and reports a refusal', async () => {
    const showToast = vi.fn();
    const request = server(
      Response.json(status()),
      Response.json(status({ state: 'renewal_requested', renewal_requested_at: NOW }), { status: 202 }),
      Response.json({ error: 'certificate storage failed' }, { status: 500 }),
    );
    const renewal = createDeviceCertificateRenewal({ request, showToast });
    await renewal.load();
    const pending = renewal.requestRenewal();
    expect(renewal.busy.value).toBe(true);
    // A second click while the first runs sends nothing.
    expect(await renewal.requestRenewal()).toBe(false);
    expect(await pending).toBe(true);
    expect(request.mock.calls[1]?.[1]).toMatchObject({ method: 'POST' });
    expect(renewal.status.value?.state).toBe('renewal_requested');
    expect(renewal.busy.value).toBe(false);
    expect(showToast).toHaveBeenLastCalledWith('Asked the host to renew this browser’s certificate.');

    expect(await renewal.requestRenewal()).toBe(false);
    expect(renewal.status.value?.state).toBe('renewal_requested');
    expect(showToast).toHaveBeenLastCalledWith('Could not request the renewal. certificate storage failed');
  });

  it('downloads the .p12 once, shows its passphrase only in the open dialog, and copies it', async () => {
    const showToast = vi.fn(),
      save = vi.fn<(blob: Blob, fileName: string) => void>(),
      copy = vi.fn<(text: string) => Promise<void>>().mockResolvedValueOnce().mockRejectedValueOnce(new Error('No.'));
    const request = server(
      Response.json(status({ state: 'awaiting_device', ready: true, reminder_days_left: null })),
      Response.json(p12Answer()),
    );
    const renewal = createDeviceCertificateRenewal({ request, showToast, save, copy, now: () => NOW });
    await renewal.load();
    // Nothing to download before the dialog opens.
    expect(await renewal.confirmDownload()).toBe(false);
    renewal.openDownload();
    expect(renewal.dialog.value).toEqual({});
    expect(await renewal.confirmDownload()).toBe(true);
    expect(pathOf(request.mock.calls[1] ?? [''])).toBe(DEVICE_CERTIFICATE_PATHS.packageP12);
    expect(request.mock.calls[1]?.[1]).toMatchObject({ method: 'POST', cache: 'no-store' });
    const [blob, fileName] = save.mock.calls[0] ?? [];
    expect(fileName).toBe('synthetic-browser-renewal.p12');
    expect(blob?.type).toBe('application/x-pkcs12');
    expect(await blob?.text()).toBe('synthetic-package');
    expect(renewal.dialog.value).toEqual({
      downloaded: { fileName: 'synthetic-browser-renewal.p12', passphrase: PASSPHRASE },
    });
    expect(renewal.status.value).toMatchObject({ ready: false, collected_at: NOW });
    // The passphrase never reaches a toast or the dialog's error.
    expect(JSON.stringify(showToast.mock.calls)).not.toContain(PASSPHRASE);
    expect(renewal.error.value).toBe('');
    // A second confirm in the downloaded dialog sends nothing.
    expect(await renewal.confirmDownload()).toBe(false);
    expect(request).toHaveBeenCalledTimes(2);

    expect(await renewal.copyPassphrase()).toBe(true);
    expect(copy).toHaveBeenCalledWith(PASSPHRASE);
    expect(showToast).toHaveBeenLastCalledWith('Copied the passphrase.');
    expect(await renewal.copyPassphrase()).toBe(false);
    expect(showToast).toHaveBeenLastCalledWith('Could not copy the passphrase. No.');

    // Done drops the passphrase; nothing keeps it.
    renewal.closeDownload();
    expect(renewal.dialog.value).toBeUndefined();
    expect(await renewal.copyPassphrase()).toBe(false);
    expect(JSON.stringify(renewal.status.value)).not.toContain(PASSPHRASE);
  });

  it('never shows a passphrase in a dialog closed while the download ran', async () => {
    let answer: (response: Response) => void = () => undefined;
    const request = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(status({ state: 'awaiting_device', ready: true })))
      .mockReturnValueOnce(
        new Promise<Response>((resolve) => {
          answer = resolve;
        }),
      );
    const save = vi.fn();
    const renewal = createDeviceCertificateRenewal({ request, save, now: () => NOW });
    await renewal.load();
    renewal.openDownload();
    const pending = renewal.confirmDownload();
    renewal.closeDownload();
    answer(Response.json(p12Answer()));
    expect(await pending).toBe(true);
    expect(save).toHaveBeenCalledTimes(1);
    expect(renewal.dialog.value).toBeUndefined();
    expect(renewal.status.value?.collected_at).toBe(NOW);
  });

  it('shows a refusal in the dialog: already collected ends the offer, not approved keeps it', async () => {
    const request = server(
      Response.json(status({ state: 'awaiting_device', ready: true })),
      Response.json({ error: 'not approved', code: 'no_renewal' }, { status: 409 }),
      Response.json({ error: 'already collected', code: 'already_collected' }, { status: 409 }),
      Response.json({ error: 'x' }),
    );
    const save = vi.fn();
    const renewal = createDeviceCertificateRenewal({ request, save });
    await renewal.load();
    renewal.openDownload();
    expect(await renewal.confirmDownload()).toBe(false);
    expect(renewal.error.value).toContain('not approved a renewal');
    expect(renewal.status.value?.ready).toBe(true);
    expect(renewal.dialog.value).toEqual({});

    expect(await renewal.confirmDownload()).toBe(false);
    expect(renewal.error.value).toContain('already downloaded');
    expect(renewal.status.value?.ready).toBe(false);
    expect(renewal.dialog.value).toEqual({});

    // A malformed success names the missing field and saves nothing.
    expect(await renewal.confirmDownload()).toBe(false);
    expect(renewal.error.value).toContain('invalid .p12 package');
    expect(save).not.toHaveBeenCalled();

    // Closing clears the refusal; reopening starts clean.
    renewal.closeDownload();
    expect(renewal.error.value).toBe('');
    renewal.openDownload();
    expect(renewal.error.value).toBe('');
  });

  it('refuses a damaged package without saving it', async () => {
    const save = vi.fn();
    const renewal = createDeviceCertificateRenewal({
      request: server(
        Response.json(status({ state: 'awaiting_device', ready: true })),
        Response.json(p12Answer({ p12_base64: 'not base64!' })),
      ),
      save,
    });
    await renewal.load();
    renewal.openDownload();
    expect(await renewal.confirmDownload()).toBe(false);
    expect(renewal.error.value).toBe('The host sent a damaged package.');
    expect(save).not.toHaveBeenCalled();
    expect(renewal.status.value?.collected_at).toBeNull();
  });
});
