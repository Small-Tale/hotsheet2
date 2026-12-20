import { describe, expect, it } from 'vitest';

import {
  collectedStatus,
  deviceCertificateNotice,
  deviceCertificateReadable,
  type DeviceCertificateStatus,
  devicePackageRefusal,
  parseDeviceCertificateStatus,
  renewalPackageName,
} from './device-certificate-model';

const DAY = 86_400;
const NOW = 1_800_000_000;
const time = (seconds: number) => `t${String(seconds)}`;

function status(extra: Partial<DeviceCertificateStatus> = {}): DeviceCertificateStatus {
  return {
    name: 'synthetic-browser',
    issued_at: NOW - 50 * DAY,
    expires_at: NOW + 40 * DAY,
    state: 'ok',
    reminder_days_left: null,
    renewal_requested_at: null,
    ready: false,
    collected_at: null,
    ...extra,
  };
}

describe('HS2-9RNVS5 device certificate model', () => {
  it('parses the server answer and refuses anything else', () => {
    const answer = { ...status({ state: 'reminder', reminder_days_left: 40 }) };
    expect(parseDeviceCertificateStatus(answer)).toEqual(answer);
    // An older server sends no collected_at: read as not collected.
    const older: Record<string, unknown> = { ...answer };
    delete older.collected_at;
    expect(parseDeviceCertificateStatus(older)?.collected_at).toBeNull();
    for (const broken of [
      undefined,
      null,
      [],
      'x',
      { ...answer, name: '' },
      { ...answer, name: 3 },
      { ...answer, expires_at: '1' },
      { ...answer, issued_at: 1.5 },
      { ...answer, state: 'revoked' },
      { ...answer, ready: 'yes' },
    ])
      expect(parseDeviceCertificateStatus(broken)).toBeUndefined();
    expect(parseDeviceCertificateStatus({ ...answer, collected_at: 'soon', renewal_requested_at: 'x' })).toMatchObject({
      collected_at: null,
      renewal_requested_at: null,
    });
  });

  it('shows nothing outside the reminder days and each stage inside them', () => {
    expect(deviceCertificateNotice(undefined, NOW, time)).toBeUndefined();
    expect(deviceCertificateNotice(status(), NOW, time)).toBeUndefined();

    const reminder = deviceCertificateNotice(status({ state: 'reminder', reminder_days_left: 40 }), NOW, time);
    expect(reminder).toMatchObject({ stage: 'reminder', action: 'request', title: 'Renew this browser’s certificate' });
    expect(reminder?.detail).toContain('expires in 40 days');

    const requested = deviceCertificateNotice(
      status({ state: 'renewal_requested', renewal_requested_at: NOW - 60, expires_at: NOW + DAY }),
      NOW,
      time,
    );
    expect(requested).toMatchObject({ stage: 'requested', action: 'none' });
    expect(requested?.detail).toContain('expires tomorrow');

    const ready = deviceCertificateNotice(status({ state: 'awaiting_device', ready: true }), NOW, time);
    expect(ready).toMatchObject({ stage: 'ready', action: 'download', title: 'Renewed certificate ready' });
    expect(ready?.detail).toContain('restart the browser');

    const downloaded = deviceCertificateNotice(
      status({ state: 'awaiting_device', ready: false, collected_at: NOW - 5 }),
      NOW,
      time,
    );
    expect(downloaded).toMatchObject({ stage: 'downloaded', action: 'none' });
    expect(downloaded?.detail).toContain(`Downloaded t${String(NOW - 5)}`);
    expect(downloaded?.detail).toContain('synthetic-browser-renewal.p12');
    expect(downloaded?.detail).toContain('renew the certificate again');

    // Approved but neither ready nor collected (an older server's answer after a PEM fetch): nothing to offer.
    expect(deviceCertificateNotice(status({ state: 'awaiting_device', ready: false }), NOW, time)).toBeUndefined();
    // Past expiry the phrase never goes negative.
    expect(deviceCertificateNotice(status({ state: 'reminder', expires_at: NOW - DAY }), NOW, time)?.detail).toContain(
      'expires today',
    );
  });

  it('moves to downloaded once collected, and back is only the server’s to say', () => {
    const ready = status({ state: 'awaiting_device', ready: true });
    const collected = collectedStatus(ready, NOW);
    expect(collected).toEqual({ ...ready, ready: false, collected_at: NOW });
    expect(deviceCertificateNotice(collected, NOW, time)?.stage).toBe('downloaded');
  });

  it('names each refusal in words the person can act on', () => {
    expect(devicePackageRefusal('already_collected', 'x')).toContain('already downloaded');
    expect(devicePackageRefusal('already_collected', 'x')).toContain('Renew Certificate');
    expect(devicePackageRefusal('no_renewal', undefined)).toContain('not approved');
    expect(devicePackageRefusal('certificate_required', undefined)).toContain('certificate');
    expect(devicePackageRefusal('certificate_unknown', undefined)).toContain('recognizes');
    expect(devicePackageRefusal('other', 'The host is busy.')).toBe('The host is busy.');
    expect(devicePackageRefusal(undefined, undefined)).toBe('The host refused the download.');
  });

  it('reads its certificate only over HTTPS, and names the package like the server', () => {
    expect(deviceCertificateReadable('https:')).toBe(true);
    for (const protocol of ['http:', 'tauri:', 'file:', '']) expect(deviceCertificateReadable(protocol)).toBe(false);
    expect(renewalPackageName('synthetic-browser')).toBe('synthetic-browser-renewal.p12');
  });
});
