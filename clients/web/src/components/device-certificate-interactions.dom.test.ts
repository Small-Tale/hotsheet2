import { afterEach, describe, expect, it, vi } from 'vitest';

import { deviceCertificateNotice, type DeviceCertificateStatus } from '../device-certificate-model';
import { createDeviceCertificateRenewal } from '../features/device-certificate-renewal';
import { DeviceCertificateBanner } from './device-certificate-banner';
import { DeviceCertificateDialog } from './device-certificate-dialog';
import { wireDeviceCertificateRenewal } from './device-certificate-interactions';

const NOW = 1_800_000_000;
const PASSPHRASE = 'aaaa-bbbb-cccc-dddd-eeee-ffff';

afterEach(() => {
  document.body.replaceChildren();
});

function status(extra: Partial<DeviceCertificateStatus> = {}): DeviceCertificateStatus {
  return {
    name: 'synthetic-browser',
    issued_at: NOW - 50 * 86_400,
    expires_at: NOW + 40 * 86_400,
    state: 'reminder',
    reminder_days_left: 40,
    renewal_requested_at: null,
    ready: false,
    collected_at: null,
    ...extra,
  };
}

/** Render the shipped banner and dialog from the controller's signals, as the shell and app do. */
function render(renewal: ReturnType<typeof createDeviceCertificateRenewal>) {
  const notice = deviceCertificateNotice(renewal.status.value, NOW, String),
    dialog = renewal.dialog.value,
    current = renewal.status.value;
  document.body.innerHTML =
    (notice ? String(DeviceCertificateBanner({ notice, busy: renewal.busy.value })) : '') +
    (dialog && current
      ? String(
          DeviceCertificateDialog({
            name: current.name,
            dialog,
            downloading: renewal.busy.value,
            error: renewal.error.value,
          }),
        )
      : '');
}

const click = (selector: string) => {
  const target = document.querySelector<HTMLElement>(selector);
  if (!target) throw new Error(`missing ${selector}`);
  target.click();
};
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe('HS2-9RNVS5 this browser’s certificate banner and download dialog', () => {
  it('requests, downloads once, shows the passphrase once, copies it, and drops it on Done', async () => {
    const answers = [
      Response.json(status({ state: 'renewal_requested', renewal_requested_at: NOW }), { status: 202 }),
      Response.json({
        file_name: 'synthetic-browser-renewal.p12',
        media_type: 'application/x-pkcs12',
        p12_base64: btoa('synthetic-package'),
        passphrase: PASSPHRASE,
        friendly_name: 'synthetic-browser',
        fingerprint: 'f'.repeat(64),
      }),
    ];
    const request = vi.fn<typeof fetch>(() => Promise.resolve(answers.shift() ?? new Response(null, { status: 500 })));
    const save = vi.fn(),
      copy = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    const renewal = createDeviceCertificateRenewal({ request, save, copy, now: () => NOW });
    renewal.status.value = status();
    const dispose = wireDeviceCertificateRenewal(document.body, renewal);

    render(renewal);
    expect(
      document.querySelector('[data-device-certificate-stage]')?.getAttribute('data-device-certificate-stage'),
    ).toBe('reminder');
    click('[data-action="request-device-certificate-renewal"]');
    await settle();
    render(renewal);
    expect(document.querySelector('[data-device-certificate-stage="requested"]')).not.toBeNull();
    expect(document.querySelector('[data-action="request-device-certificate-renewal"]')).toBeNull();

    // The host approved; the page learns it on its next read.
    renewal.status.value = status({ state: 'awaiting_device', ready: true });
    render(renewal);
    click('[data-action="open-device-certificate-download"]');
    render(renewal);
    const dialog = document.querySelector('[data-dialog-component="device-certificate-dialog"]');
    expect(dialog?.getAttribute('data-renewal-download-state')).toBe('choosing');
    expect(document.body.textContent).not.toContain(PASSPHRASE);

    click('[data-action="confirm-device-certificate-download"]');
    await settle();
    await settle();
    render(renewal);
    expect(save).toHaveBeenCalledTimes(1);
    expect(
      document
        .querySelector('[data-dialog-component="device-certificate-dialog"]')
        ?.getAttribute('data-renewal-download-state'),
    ).toBe('downloaded');
    expect(document.querySelector('[data-renewal-passphrase]')?.outerHTML).toContain(PASSPHRASE);
    expect(document.querySelector('[data-device-certificate-stage="downloaded"]')).not.toBeNull();

    click('[data-action="copy-device-certificate-passphrase"]');
    expect(copy).toHaveBeenCalledWith(PASSPHRASE);

    click('[data-action="close-device-certificate-download"]');
    render(renewal);
    expect(document.querySelector('[data-dialog-component="device-certificate-dialog"]')).toBeNull();
    expect(document.body.innerHTML).not.toContain(PASSPHRASE);

    // Escape or the close button asks the dialog to close; the controller drops it in the same turn.
    renewal.openDownload();
    render(renewal);
    document
      .querySelector('[data-dialog-component="device-certificate-dialog"]')
      ?.dispatchEvent(new Event('kui-request-close', { bubbles: true }));
    expect(renewal.dialog.value).toBeUndefined();

    dispose();
    renewal.openDownload();
    render(renewal);
    click('[data-action="close-device-certificate-download"]');
    expect(renewal.dialog.value).toEqual({});
  });
});
