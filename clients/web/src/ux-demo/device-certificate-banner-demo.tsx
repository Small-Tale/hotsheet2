import { CatalogExample } from '@kerfjs/ui/catalog';

import { DeviceCertificateBanner } from '../components/device-certificate-banner';
import { DeviceCertificateDialog } from '../components/device-certificate-dialog';
import { wireDeviceCertificateRenewal } from '../components/device-certificate-interactions';
import { deviceCertificateNotice, type DeviceCertificateStatus } from '../device-certificate-model';
import { createDeviceCertificateRenewal } from '../features/device-certificate-renewal';
import type { DemoModule } from './demo-module';

const DAY = 86_400;
const NOW = 1_800_000_000;
const NAME = 'synthetic-browser';

/** A fixed clock and time format, so the catalog renders the same copy every time. */
const time = (seconds: number) => (seconds === NOW ? 'Jan 15, 3:20 PM' : 'Jan 14, 9:05 AM');

function status(state: DeviceCertificateStatus['state'], extra: Partial<DeviceCertificateStatus> = {}) {
  return {
    name: NAME,
    issued_at: NOW - 50 * DAY,
    expires_at: NOW + 40 * DAY,
    state,
    reminder_days_left: state === 'reminder' ? 40 : null,
    renewal_requested_at: state === 'renewal_requested' ? NOW - 3_600 : null,
    ready: state === 'awaiting_device',
    collected_at: null,
    ...extra,
  } satisfies DeviceCertificateStatus;
}

/**
 * The production controller over an in-memory device route: Request Renewal records the request, and
 * the demo approves it at once; the download answers once with placeholder bytes (no key material) and a
 * synthetic passphrase, then refuses as `already_collected`, as the server does. No network request.
 */
function createDemoDevice() {
  let current = status('reminder');
  const json = (body: unknown, code = 200) => Response.json(body, { status: code });
  const request: typeof fetch = (input, init) => {
    const path = typeof input === 'string' ? input : input instanceof URL ? input.pathname : input.url;
    const method = init?.method ?? 'GET';
    if (path.endsWith('/fetch-p12')) {
      if (!current.ready)
        return Promise.resolve(json({ error: 'this renewal was already collected', code: 'already_collected' }, 409));
      current = { ...current, ready: false, collected_at: NOW };
      return Promise.resolve(
        json({
          file_name: `${NAME}-renewal.p12`,
          media_type: 'application/x-pkcs12',
          p12_base64: btoa('synthetic demo package'),
          passphrase: 'demo-only-not-a-real-passphrase',
          friendly_name: NAME,
          fingerprint: '0'.repeat(64),
          algorithm: 'pbeWithSHAAnd3-KeyTripleDES-CBC, HMAC-SHA1 MAC',
        }),
      );
    }
    // The demo host approves a request at once, so the next stage shows.
    if (method === 'POST') current = status('awaiting_device');
    return Promise.resolve(json(current, method === 'POST' ? 202 : 200));
  };
  const renewal = createDeviceCertificateRenewal({ request, now: () => NOW, save: () => undefined });
  return {
    renewal,
    reset: () => {
      current = status('reminder');
      renewal.closeDownload();
      renewal.status.value = current;
    },
  };
}

const device = createDemoDevice();
device.renewal.status.value = status('reminder');

/** This browser's certificate banner in each stage, and an interactive pass through all of them. */
export function DeviceCertificateBannerDemo() {
  const notice = (value: DeviceCertificateStatus) => deviceCertificateNotice(value, NOW, time);
  const live = notice(device.renewal.status.value ?? status('ok')),
    dialog = device.renewal.dialog.value;
  const reminder = notice(status('reminder')),
    requested = notice(status('renewal_requested')),
    ready = notice(status('awaiting_device')),
    downloaded = notice(status('awaiting_device', { ready: false, collected_at: NOW - 3_600 }));
  return (
    <>
      <CatalogExample label="Interactive">
        {live ? <DeviceCertificateBanner notice={live} busy={device.renewal.busy.value} /> : <></>}
        {dialog ? (
          <DeviceCertificateDialog
            name={NAME}
            dialog={dialog}
            downloading={device.renewal.busy.value}
            error={device.renewal.error.value}
          />
        ) : (
          <></>
        )}
      </CatalogExample>
      <CatalogExample label="Renew Soon">{reminder && <DeviceCertificateBanner notice={reminder} />}</CatalogExample>
      <CatalogExample label="Renewal Requested">
        {requested && <DeviceCertificateBanner notice={requested} />}
      </CatalogExample>
      <CatalogExample label="Renewal Ready">{ready && <DeviceCertificateBanner notice={ready} />}</CatalogExample>
      <CatalogExample label="Renewal Downloaded">
        {downloaded && <DeviceCertificateBanner notice={downloaded} />}
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (HS2-9RNVS5): the production controller and handlers over a fixture device. */
export const demoModule: DemoModule = {
  entries: {
    'device-certificate-banner': {
      catalogExamples: true,
      Demo: DeviceCertificateBannerDemo,
      reset: () => {
        device.reset();
      },
    },
  },
  wire: (root) => wireDeviceCertificateRenewal(root, device.renewal),
};
