import { describe, expect, it, vi } from 'vitest';

import { parseP12Export } from '../remote-devices-model';
import { defined } from '../test-defined';
import {
  base64Bytes,
  createRemoteDevices,
  REMOTE_DEVICES_BACKOFF,
  REMOTE_DEVICES_PATH,
  renewalFileName,
} from './remote-devices';

const list = (revision: number, extra: Record<string, unknown> = {}) => ({
  server_id: 'synthetic-server',
  revision,
  pair_ttl_seconds: 900,
  manager: { local: true },
  devices: [],
  pending: [],
  ...extra,
});

/** A scripted host: each GET waits for the test to answer it, as a real long poll waits for a change. */
function scriptedHost() {
  const calls: { path: string; method: string; body?: unknown; answer: (response: Response) => void }[] = [];
  const waiters: (() => void)[] = [];
  const request = vi.fn<typeof fetch>(
    (input, init) =>
      new Promise<Response>((resolve, reject) => {
        const path = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
        const method = init?.method ?? 'GET';
        init?.signal?.addEventListener(
          'abort',
          () => {
            reject(new DOMException('aborted', 'AbortError'));
          },
          {
            once: true,
          },
        );
        calls.push({
          path,
          method,
          body: typeof init?.body === 'string' ? JSON.parse(init.body) : undefined,
          answer: resolve,
        });
        waiters.splice(0).forEach((wake) => {
          wake();
        });
      }),
  );
  let consumed = 0;
  /** The next request the controller sent, in order, waiting for it when it has not been sent yet. */
  const next = async () => {
    while (calls.length <= consumed) await new Promise<void>((resolve) => waiters.push(resolve));
    return calls[consumed++];
  };
  return { request, calls, next };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('HS2-DXM0YN remote devices controller', () => {
  it('loads, then follows the list with a cursor long poll and no fixed-interval request', async () => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true });
    devices.start();
    expect(devices.state.value).toBe('loading');
    const first = await host.next();
    expect(first?.path).toBe(REMOTE_DEVICES_PATH);
    defined(first).answer(Response.json(list(41)));
    const poll = await host.next();
    expect(poll?.path).toBe(`${REMOTE_DEVICES_PATH}/changes?after=41`);
    expect(devices.state.value).toBe('ready');
    expect(devices.list.value?.revision).toBe(41);
    // While the long poll is unanswered the controller makes no other request.
    await settle();
    expect(host.calls).toHaveLength(2);
    defined(poll).answer(
      Response.json(
        list(42, {
          pending: [
            { id: 'P1', label: 'Safari on iPhone', origin: 'https://h', created_at: 1, expires_at: 2, approved: false },
          ],
        }),
      ),
    );
    const again = await host.next();
    expect(again?.path).toBe(`${REMOTE_DEVICES_PATH}/changes?after=42`);
    expect(devices.list.value?.pending[0]?.label).toBe('Safari on iPhone');
    // A repeated start keeps the one running poll.
    devices.start();
    await settle();
    expect(host.calls).toHaveLength(3);
    devices.stop();
    await settle();
    expect(host.calls).toHaveLength(3);
    expect(devices.state.value).toBe('ready');
  });

  it('reopens from the last cursor after stop and start', async () => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true });
    devices.start();
    defined(await host.next()).answer(Response.json(list(7)));
    await host.next();
    devices.stop();
    devices.start();
    expect(devices.state.value).toBe('ready');
    expect((await host.next())?.path).toBe(`${REMOTE_DEVICES_PATH}/changes?after=7`);
    devices.stop();
  });

  it('backs off after failures, bounded at the maximum, and resets after an answer', async () => {
    const host = scriptedHost();
    const waits: number[] = [];
    const devices = createRemoteDevices({
      request: host.request,
      canManage: () => true,
      wait: async (ms) => {
        waits.push(ms);
      },
    });
    devices.start();
    for (let attempt = 0; attempt < 7; attempt += 1)
      defined(await host.next()).answer(Response.json({ error: 'server unavailable' }, { status: 503 }));
    expect(devices.readError.value).toBe('Could not load the device list. server unavailable');
    defined(await host.next()).answer(Response.json(list(3)));
    defined(await host.next()).answer(new Response('not json', { status: 502 }));
    await host.next();
    expect(waits).toEqual([1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000, REMOTE_DEVICES_BACKOFF.initialMs]);
    devices.stop();
  });

  it('clears a load failure once the list arrives', async () => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, wait: async () => {} });
    devices.start();
    defined(await host.next()).answer(Response.json({ unexpected: true }));
    const retry = await host.next();
    expect(devices.readError.value).toMatch(/^Could not load the device list\. The host returned an invalid/);
    defined(retry).answer(Response.json(list(1)));
    await host.next();
    expect(devices.readError.value).toBe('');
    devices.stop();
  });

  it.each([401, 403])('stops and explains on %i instead of retrying', async (status) => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true });
    devices.start();
    defined(await host.next()).answer(Response.json(list(1)));
    defined(await host.next()).answer(Response.json({ error: 'administrator access required' }, { status }));
    await settle();
    expect(devices.state.value).toBe('forbidden');
    expect(devices.list.value).toBeUndefined();
    expect(host.calls).toHaveLength(2);
    devices.stop();
    expect(devices.state.value).toBe('idle');
  });

  it('HS2-A3TDNH asks the page to re-read its grants after a refusal, and restarts once the grant returns', async () => {
    const host = scriptedHost();
    let admin = true;
    const onForbidden = vi.fn();
    const devices = createRemoteDevices({ request: host.request, canManage: () => admin, onForbidden });
    devices.start();
    defined(await host.next()).answer(Response.json(list(1)));
    // The grant went elsewhere; the server wakes the long poll and refuses it.
    defined(await host.next()).answer(Response.json({ error: 'administrator access required' }, { status: 403 }));
    await settle();
    expect(devices.state.value).toBe('forbidden');
    expect(onForbidden).toHaveBeenCalledTimes(1);
    // The category still shows; the effect re-runs start while the grant is still missing.
    admin = false;
    devices.start();
    expect(host.calls).toHaveLength(2);
    // The grant comes back while the category shows: the same start follows again from scratch.
    admin = true;
    devices.start();
    expect(devices.state.value).toBe('loading');
    const reload = await host.next();
    expect(reload?.path).toBe(REMOTE_DEVICES_PATH);
    defined(reload).answer(Response.json(list(7)));
    await host.next();
    expect(devices.state.value).toBe('ready');
    devices.stop();
  });

  it('HS2-A3TDNH drops the list and the running poll as soon as the page learns the grant is gone', async () => {
    const host = scriptedHost();
    let admin = true;
    const devices = createRemoteDevices({ request: host.request, canManage: () => admin });
    // Repeated grant changes while the category shows: removed, added, removed, added.
    for (const [round, revision] of [10, 20].entries()) {
      admin = true;
      devices.start();
      const first = await host.next();
      expect(first?.path).toBe(REMOTE_DEVICES_PATH);
      defined(first).answer(Response.json(list(revision)));
      const poll = await host.next();
      expect(devices.list.value?.revision).toBe(revision);
      admin = false;
      devices.start();
      expect(devices.state.value).toBe('forbidden');
      expect(devices.list.value).toBeUndefined();
      // The poll was aborted, not left to answer into a refused view.
      defined(poll).answer(Response.json(list(revision + 1)));
      await settle();
      expect(devices.list.value, `round ${String(round)}`).toBeUndefined();
      expect(devices.state.value).toBe('forbidden');
    }
    devices.stop();
    expect(devices.state.value).toBe('idle');
  });

  it('never requests the list for a session without the admin grant', () => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => false });
    devices.start();
    expect(devices.state.value).toBe('forbidden');
    expect(host.request).not.toHaveBeenCalled();
  });

  it('sends each change once, marks it busy, and reports a refusal in place', async () => {
    const host = scriptedHost();
    const showToast = vi.fn();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, showToast });
    const approving = devices.approve('P1', 'read_write');
    expect(devices.busy.value).toEqual(['P1']);
    expect(await devices.approve('P1', 'read_only')).toBe(false);
    const approve = await host.next();
    expect([defined(approve).method, defined(approve).path, defined(approve).body]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/approve`,
      { id: 'P1', role: 'read_write' },
    ]);
    defined(approve).answer(new Response(null, { status: 204 }));
    expect(await approving).toBe(true);
    expect(devices.busy.value).toEqual([]);

    const rejecting = devices.reject('P2');
    const reject = await host.next();
    expect([defined(reject).method, defined(reject).path, defined(reject).body]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/reject`,
      { id: 'P2' },
    ]);
    defined(reject).answer(Response.json({ error: 'pairing request not found or expired' }, { status: 404 }));
    expect(await rejecting).toBe(false);
    expect(devices.writeError.value).toBe('pairing request not found or expired');

    const updating = devices.update('D 1', { admin: true });
    const update = await host.next();
    expect([defined(update).method, defined(update).path, defined(update).body]).toEqual([
      'PATCH',
      `${REMOTE_DEVICES_PATH}/devices/D%201`,
      { admin: true },
    ]);
    expect(devices.writeError.value).toBe('');
    defined(update).answer(Response.json({ error: 'administrator access required' }, { status: 403 }));
    expect(await updating).toBe(false);

    const revoking = devices.revoke('D1');
    const revoke = await host.next();
    expect([defined(revoke).method, defined(revoke).path, defined(revoke).body]).toEqual([
      'DELETE',
      `${REMOTE_DEVICES_PATH}/devices/D1`,
      undefined,
    ]);
    defined(revoke).answer(new Response('', { status: 500 }));
    expect(await revoking).toBe(false);
    expect(devices.writeError.value).toBe('The host refused the change.');

    // HS2-4B0KSD: Renew restarts the device's lifetime in place.
    const renewing = devices.renew('D 1');
    const renew = await host.next();
    expect([defined(renew).method, defined(renew).path]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/devices/D%201/renew`,
    ]);
    defined(renew).answer(Response.json({ id: 'D 1' }));
    expect(await renewing).toBe(true);
    expect(showToast.mock.calls).toEqual([
      ['Could not reject the pairing request. pairing request not found or expired'],
      ['Could not update device access. administrator access required'],
      ['Could not revoke the device. The host refused the change.'],
    ]);
  });

  it('HS2-KT2ZKK retains a write refusal across list recovery and clears it on a successful retry', async () => {
    const host = scriptedHost();
    const showToast = vi.fn();
    const devices = createRemoteDevices({
      request: host.request,
      canManage: () => true,
      wait: async () => {},
      showToast,
    });
    try {
      devices.start();
      defined(await host.next()).answer(Response.json(list(1)));
      defined(await host.next()).answer(Response.json({ error: 'List temporarily unavailable.' }, { status: 503 }));
      const recovery = await host.next();

      const rejecting = devices.reject('P1');
      defined(await host.next()).answer(Response.json({ error: 'Try the pairing request again.' }, { status: 409 }));
      expect(await rejecting).toBe(false);
      expect(devices.readError.value).toBe('Could not load the device list. List temporarily unavailable.');
      expect(devices.writeError.value).toBe('Try the pairing request again.');
      expect(showToast).toHaveBeenCalledExactlyOnceWith(
        'Could not reject the pairing request. Try the pairing request again.',
      );

      defined(recovery).answer(Response.json(list(2)));
      await host.next();
      expect(devices.readError.value).toBe('');
      expect(devices.writeError.value).toBe('Try the pairing request again.');

      const retrying = devices.reject('P1');
      defined(await host.next()).answer(new Response(null, { status: 204 }));
      expect(await retrying).toBe(true);
      expect(devices.writeError.value).toBe('');
      expect(showToast).toHaveBeenCalledTimes(1);
    } finally {
      devices.stop();
    }
  });

  it('HS2-MSXYJN sends each certificate change to its own route, busy by name', async () => {
    const host = scriptedHost();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true });
    const renewing = devices.renewCertificate('synthetic-desk');
    expect(devices.busy.value).toEqual(['certificate:synthetic-desk']);
    expect(await devices.revokeCertificate('synthetic-desk')).toBe(false);
    const renew = await host.next();
    expect([defined(renew).method, defined(renew).path]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/certificates/synthetic-desk/renew`,
    ]);
    defined(renew).answer(Response.json({ name: 'synthetic-desk', state: 'awaiting_device' }));
    expect(await renewing).toBe(true);

    const role = devices.setCertificateRole('synthetic-desk', 'read_only');
    const patch = await host.next();
    expect([defined(patch).method, defined(patch).path, defined(patch).body]).toEqual([
      'PATCH',
      `${REMOTE_DEVICES_PATH}/certificates/synthetic-desk`,
      { role: 'read_only' },
    ]);
    defined(patch).answer(new Response(null, { status: 204 }));
    expect(await role).toBe(true);

    const revoking = devices.revokeCertificate('synthetic-desk');
    const revoke = await host.next();
    expect([defined(revoke).method, defined(revoke).path]).toEqual([
      'DELETE',
      `${REMOTE_DEVICES_PATH}/certificates/synthetic-desk`,
    ]);
    defined(revoke).answer(Response.json({ error: 'certificate not found', code: 'not_found' }, { status: 404 }));
    expect(await revoking).toBe(false);
    expect(devices.writeError.value).toBe('certificate not found');

    const hostRenewal = devices.renewHostCertificate();
    expect(devices.busy.value).toEqual(['host-certificate']);
    const renewHost = await host.next();
    expect([defined(renewHost).method, defined(renewHost).path]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/host-certificate/renew`,
    ]);
    defined(renewHost).answer(Response.json({ state: 'ok' }));
    expect(await hostRenewal).toBe(true);
    expect(devices.writeError.value).toBe('');
  });

  it('HS2-6GZ1XX downloads a renewal once through the host, saves it under the host name and reports refusals', async () => {
    const host = scriptedHost();
    const save = vi.fn<(blob: Blob, fileName: string) => void>();
    const showToast = vi.fn<(message: string) => void>();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, save, showToast });

    // The host answers the bundle; it is saved under the attachment name, never parsed or kept.
    const downloading = devices.downloadCertificateRenewal('synthetic-tablet');
    expect(devices.busy.value).toEqual(['certificate:synthetic-tablet']);
    expect(await devices.downloadCertificateRenewal('synthetic-tablet')).toBe(false);
    const download = await host.next();
    expect([defined(download).method, defined(download).path]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/certificates/synthetic-tablet/export`,
    ]);
    expect(defined(host.request.mock.calls[0])[1]).toMatchObject({ credentials: 'same-origin', cache: 'no-store' });
    defined(download).answer(
      new Response('{"format":"hotsheet-pairing-bundle/v1"}', {
        headers: {
          'content-type': 'application/json',
          'content-disposition': 'attachment; filename="synthetic-tablet-renewal.json"',
        },
      }),
    );
    expect(await downloading).toBe(true);
    expect(devices.busy.value).toEqual([]);
    expect(save).toHaveBeenCalledOnce();
    const [blob, fileName] = defined(save.mock.calls[0]);
    expect(fileName).toBe('synthetic-tablet-renewal.json');
    expect(await blob.text()).toBe('{"format":"hotsheet-pairing-bundle/v1"}');
    expect(showToast).toHaveBeenCalledExactlyOnceWith(
      'Downloaded synthetic-tablet-renewal.json. Copy it privately to synthetic-tablet, import it there, then delete it.',
    );

    // A second download is refused by the host: nothing is saved and the reason shows.
    const again = devices.downloadCertificateRenewal('synthetic-tablet');
    defined(await host.next()).answer(
      Response.json(
        { error: 'this renewal was already downloaded; choose Renew Certificate', code: 'already_exported' },
        { status: 409 },
      ),
    );
    expect(await again).toBe(false);
    expect(save).toHaveBeenCalledOnce();
    expect(devices.writeError.value).toBe('this renewal was already downloaded; choose Renew Certificate');
    expect(showToast).toHaveBeenLastCalledWith(
      'Could not download the renewal. this renewal was already downloaded; choose Renew Certificate',
    );

    // An empty answer is never saved; another command clears the error.
    const empty = devices.downloadCertificateRenewal('synthetic-tablet');
    defined(await host.next()).answer(new Response('', { status: 200 }));
    expect(await empty).toBe(false);
    expect(save).toHaveBeenCalledOnce();
    expect(devices.writeError.value).toBe('The host sent an empty renewal.');
    const renewing = devices.renewCertificate('synthetic-tablet');
    expect(devices.writeError.value).toBe('');
    defined(await host.next()).answer(Response.json({ state: 'export_needed' }));
    expect(await renewing).toBe(true);
  });

  it('HS2-6GZ1XX names a download from the host only when the name is a plain file name', () => {
    expect(renewalFileName('attachment; filename="synthetic-renewal.json"', 'synthetic')).toBe(
      'synthetic-renewal.json',
    );
    for (const disposition of [
      null,
      'attachment',
      'attachment; filename="../escape.json"',
      'attachment; filename=".hidden"',
      'attachment; filename="a b.json"',
    ])
      expect(renewalFileName(disposition, 'synthetic')).toBe('synthetic-renewal.json');
  });
});

describe('HS2-KQ8NEP Download Renewal… with a .p12 choice', () => {
  /** A synthetic answer: placeholder bytes, never key material. */
  const p12Answer = (extra: Record<string, unknown> = {}) => ({
    file_name: 'synthetic-tablet-renewal.p12',
    media_type: 'application/x-pkcs12',
    p12_base64: btoa('synthetic-package'),
    passphrase: 'aaaa-bbbb-cccc-dddd-eeee-ffff',
    friendly_name: 'synthetic-tablet',
    fingerprint: 'f'.repeat(64),
    algorithm: 'pbeWithSHAAnd3-KeyTripleDES-CBC, HMAC-SHA1 MAC',
    ...extra,
  });
  const setup = () => {
    const host = scriptedHost(),
      save = vi.fn<(blob: Blob, fileName: string) => void>(),
      showToast = vi.fn<(message: string) => void>(),
      copy = vi.fn<(text: string) => Promise<void>>(() => Promise.resolve()),
      devices = createRemoteDevices({ request: host.request, canManage: () => true, save, showToast, copy });
    return { host, save, showToast, copy, devices };
  };

  it('downloads the .p12 once, shows its passphrase only while the dialog stays open, and copies it', async () => {
    const { host, save, showToast, copy, devices } = setup();
    devices.writeError.value = 'an older refusal';
    devices.openRenewalDownload('synthetic-tablet');
    expect(devices.renewalDownload.value).toEqual({ name: 'synthetic-tablet', format: 'bundle' });
    expect(devices.writeError.value).toBe('');
    devices.chooseRenewalDownloadFormat('p12');
    expect(devices.renewalDownload.value?.format).toBe('p12');

    const downloading = devices.confirmRenewalDownload();
    expect(devices.busy.value).toEqual(['certificate:synthetic-tablet']);
    // A second press while it downloads sends nothing.
    expect(await devices.confirmRenewalDownload()).toBe(false);
    const call = defined(await host.next());
    expect([call.method, call.path]).toEqual([
      'POST',
      `${REMOTE_DEVICES_PATH}/certificates/synthetic-tablet/export-p12`,
    ]);
    expect(defined(host.request.mock.calls[0])[1]).toMatchObject({ credentials: 'same-origin', cache: 'no-store' });
    call.answer(Response.json(p12Answer()));
    expect(await downloading).toBe(true);
    expect(save).toHaveBeenCalledOnce();
    const [blob, fileName] = defined(save.mock.calls[0]);
    expect(fileName).toBe('synthetic-tablet-renewal.p12');
    expect(blob.type).toBe('application/x-pkcs12');
    expect(await blob.text()).toBe('synthetic-package');
    expect(devices.renewalDownload.value).toEqual({
      name: 'synthetic-tablet',
      format: 'p12',
      downloaded: { fileName: 'synthetic-tablet-renewal.p12', passphrase: 'aaaa-bbbb-cccc-dddd-eeee-ffff' },
    });
    expect(showToast).toHaveBeenLastCalledWith(
      'Downloaded synthetic-tablet-renewal.p12. Copy it privately to synthetic-tablet, import it there with the passphrase, then delete it.',
    );
    // The passphrase never reaches a toast or the region's error.
    expect(showToast.mock.calls.flat().join(' ')).not.toContain('aaaa-bbbb');

    // After the download the format is fixed and Download sends nothing more.
    devices.chooseRenewalDownloadFormat('bundle');
    expect(devices.renewalDownload.value?.format).toBe('p12');
    expect(await devices.confirmRenewalDownload()).toBe(false);
    expect(host.calls).toHaveLength(1);

    expect(await devices.copyRenewalPassphrase()).toBe(true);
    expect(copy).toHaveBeenCalledExactlyOnceWith('aaaa-bbbb-cccc-dddd-eeee-ffff');
    expect(showToast).toHaveBeenLastCalledWith('Copied the passphrase.');
    copy.mockRejectedValueOnce(new Error('Copying is not available in this browser.'));
    expect(await devices.copyRenewalPassphrase()).toBe(false);
    expect(showToast).toHaveBeenLastCalledWith(
      'Could not copy the passphrase. Copying is not available in this browser.',
    );

    // Closing drops it; there is nothing left to copy, and reopening starts from the choice.
    devices.closeRenewalDownload();
    expect(devices.renewalDownload.value).toBeUndefined();
    expect(await devices.copyRenewalPassphrase()).toBe(false);
    expect(copy).toHaveBeenCalledTimes(2);
    devices.openRenewalDownload('synthetic-tablet');
    expect(devices.renewalDownload.value).toEqual({ name: 'synthetic-tablet', format: 'bundle' });
  });

  it('keeps the dialog open with the host reason when the renewal was already downloaded', async () => {
    const { host, save, showToast, devices } = setup();
    devices.openRenewalDownload('synthetic-tablet');
    devices.chooseRenewalDownloadFormat('p12');
    const refused = devices.confirmRenewalDownload();
    defined(await host.next()).answer(
      Response.json(
        { error: 'this renewal was already downloaded; choose Renew Certificate', code: 'already_exported' },
        { status: 409 },
      ),
    );
    expect(await refused).toBe(false);
    expect(save).not.toHaveBeenCalled();
    expect(devices.renewalDownload.value).toEqual({ name: 'synthetic-tablet', format: 'p12' });
    expect(devices.writeError.value).toBe('this renewal was already downloaded; choose Renew Certificate');
    expect(showToast).toHaveBeenLastCalledWith(
      'Could not download the renewal. this renewal was already downloaded; choose Renew Certificate',
    );
  });

  it('downloads the pairing bundle from the same dialog and closes it', async () => {
    const { host, save, devices } = setup();
    devices.openRenewalDownload('synthetic-tablet');
    const downloading = devices.confirmRenewalDownload();
    const call = defined(await host.next());
    expect(call.path).toBe(`${REMOTE_DEVICES_PATH}/certificates/synthetic-tablet/export`);
    call.answer(
      new Response('{"format":"hotsheet-pairing-bundle/v1"}', {
        headers: { 'content-disposition': 'attachment; filename="synthetic-tablet-renewal.json"' },
      }),
    );
    expect(await downloading).toBe(true);
    expect(defined(save.mock.calls[0])[1]).toBe('synthetic-tablet-renewal.json');
    expect(devices.renewalDownload.value).toBeUndefined();

    // A refused bundle keeps the dialog, as the .p12 does.
    devices.openRenewalDownload('synthetic-tablet');
    const refused = devices.confirmRenewalDownload();
    defined(await host.next()).answer(Response.json({ error: 'already downloaded' }, { status: 409 }));
    expect(await refused).toBe(false);
    expect(devices.renewalDownload.value).toEqual({ name: 'synthetic-tablet', format: 'bundle' });
  });

  it('never shows a passphrase in a dialog closed while it downloaded, and stop closes the dialog', async () => {
    const { host, save, devices } = setup();
    devices.openRenewalDownload('synthetic-tablet');
    devices.chooseRenewalDownloadFormat('p12');
    const downloading = devices.confirmRenewalDownload();
    const call = defined(await host.next());
    devices.closeRenewalDownload();
    call.answer(Response.json(p12Answer()));
    expect(await downloading).toBe(true);
    // The file was handed over (the host already recorded the export); its passphrase is gone.
    expect(save).toHaveBeenCalledOnce();
    expect(devices.renewalDownload.value).toBeUndefined();

    devices.openRenewalDownload('synthetic-desk');
    devices.stop();
    expect(devices.renewalDownload.value).toBeUndefined();
    // Nothing to choose or confirm without a dialog.
    devices.chooseRenewalDownloadFormat('p12');
    expect(devices.renewalDownload.value).toBeUndefined();
    expect(await devices.confirmRenewalDownload()).toBe(false);
  });

  it('refuses a damaged or empty package without saving it', async () => {
    const { host, save, devices } = setup();
    for (const [answer, message] of [
      [p12Answer({ passphrase: undefined }), 'The host returned an invalid .p12 package (passphrase).'],
      [p12Answer({ p12_base64: 'not base64!' }), 'The host sent a damaged package.'],
      [p12Answer({ p12_base64: '' }), 'The host returned an invalid .p12 package (p12_base64).'],
      [p12Answer({ p12_base64: '====' }), 'The host sent a damaged package.'],
    ] as const) {
      devices.openRenewalDownload('synthetic-tablet');
      devices.chooseRenewalDownloadFormat('p12');
      const downloading = devices.confirmRenewalDownload();
      defined(await host.next()).answer(Response.json(answer));
      expect(await downloading).toBe(false);
      expect(devices.writeError.value).toBe(message);
      expect(devices.renewalDownload.value?.downloaded).toBeUndefined();
    }
    expect(save).not.toHaveBeenCalled();
  });

  it('decodes only standard base64 and parses only a complete answer', () => {
    expect(Array.from(base64Bytes(btoa('\u0000\u00ff')))).toEqual([0, 255]);
    for (const bad of ['abc', 'ab-c', 'YQ==YQ==', 'Y Q==']) expect(() => base64Bytes(bad), bad).toThrow();
    expect(() => parseP12Export(null)).toThrow('(body)');
    expect(() => parseP12Export([])).toThrow('(body)');
    expect(() => parseP12Export(p12Answer({ file_name: 7 }))).toThrow('(file_name)');
    expect(parseP12Export(p12Answer()).friendly_name).toBe('synthetic-tablet');
  });

  it('names a .p12 from the host only with the .p12 extension', () => {
    expect(renewalFileName('attachment; filename="synthetic-renewal.p12"', 'synthetic', '.p12')).toBe(
      'synthetic-renewal.p12',
    );
    expect(renewalFileName('attachment; filename="synthetic-renewal.json"', 'synthetic', '.p12')).toBe(
      'synthetic-renewal.p12',
    );
    expect(renewalFileName('attachment; filename="synthetic-renewal.p12"', 'synthetic')).toBe('synthetic-renewal.json');
  });
});

describe('HS2-KQ8NEP one-time device enrollment', () => {
  const draft = { name: 'synthetic-phone', role: 'read_only' as const, host: '127.0.0.1' };
  const view = { ...draft, id: '01ARZ3NDEKTSV4RRFFQ69G5FAV', expires_at: 600, phase: 'ready' as const };
  const fingerprint = 'a'.repeat(64),
    url = `https://127.0.0.1:12345/enroll/${'A'.repeat(43)}#ca-sha256=${fingerprint}`,
    passphrase = 'synthetic-only-passphrase';
  const epoch = 'synthetic-enrollment-epoch';
  const answer = { ...view, url, passphrase, ca_fingerprint: fingerprint, epoch, revision: 2 };
  const snapshot = (revision: number, enrollment?: unknown, extra: Record<string, unknown> = {}) =>
    list(revision, {
      enrollment_hosts: ['localhost', '127.0.0.1'],
      enrollment_epoch: epoch,
      ...(enrollment ? { enrollment } : {}),
      ...extra,
    });

  it('creates one explicit enrollment, forgets the link on redemption and keeps the passphrase until Done', async () => {
    const host = scriptedHost(),
      copy = vi.fn<(text: string) => Promise<void>>().mockResolvedValue(undefined);
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, copy });
    devices.start();
    defined(await host.next()).answer(Response.json(snapshot(1)));
    const poll = defined(await host.next());
    devices.openEnrollment();
    devices.editEnrollment(draft);
    const start = devices.confirmEnrollment(draft),
      call = defined(await host.next());
    expect(call.path).toBe(`${REMOTE_DEVICES_PATH}/enrollment`);
    expect(call.body).toEqual({ ...draft, ttl_seconds: 600 });
    expect(await devices.confirmEnrollment(draft)).toBe(false);
    call.answer(Response.json(answer, { status: 201 }));
    expect(await start).toBe(true);
    expect(devices.enrollment.value?.url === url).toBe(true);
    expect(await devices.copyEnrollmentValue('url')).toBe(true);
    expect(copy).toHaveBeenCalledOnce();
    poll.answer(Response.json(snapshot(2, { ...view, phase: 'redeeming' })));
    const next = defined(await host.next());
    expect(devices.enrollment.value?.url).toBeUndefined();
    expect(await devices.copyEnrollmentValue('url')).toBe(false);
    next.answer(Response.json(snapshot(3, { ...view, phase: 'downloaded' })));
    await host.next();
    expect(devices.enrollment.value?.view?.phase).toBe('downloaded');
    expect(devices.enrollment.value?.passphrase === passphrase).toBe(true);
    expect(await devices.copyEnrollmentValue('passphrase')).toBe(true);
    devices.closeEnrollment();
    expect(devices.enrollment.value).toBeUndefined();
    expect(await devices.copyEnrollmentValue('passphrase')).toBe(false);
    expect(host.calls.filter((call) => call.method === 'DELETE')).toHaveLength(0);
    devices.stop();
  });

  it('uses exact terminal history and the receipt cursor, clears ambiguous replacement/restart even when a name and role are reused', async () => {
    for (const outcome of ['downloaded', 'cancelled', 'restarted'] as const) {
      const host = scriptedHost(),
        devices = createRemoteDevices({ request: host.request, canManage: () => true });
      devices.start();
      defined(await host.next()).answer(Response.json(snapshot(1)));
      const poll = defined(await host.next());
      devices.openEnrollment();
      devices.editEnrollment(draft);
      const start = devices.confirmEnrollment(draft),
        call = defined(await host.next());
      // A repeated browser change while submitting must not replace the input object or cancel its answer.
      devices.editEnrollment(draft);
      call.answer(Response.json({ ...answer, revision: 4 }, { status: 201 }));
      await start;
      expect(devices.enrollment.value?.url === url).toBe(true);
      poll.answer(Response.json(snapshot(2, { ...view, id: 'old-enrollment' })));
      const next = defined(await host.next());
      expect(devices.enrollment.value?.url === url).toBe(true);
      // A different enrollment can issue a certificate with the very same name and role. Only
      // the previous enrollment's exact terminal status permits retaining the old passphrase.
      const certificates = [
        {
          name: draft.name,
          fingerprint: 'synthetic-fingerprint',
          role: draft.role,
          issued_at: 1,
          expires_at: 90,
          state: 'ok',
        },
      ];
      const result =
        outcome === 'restarted'
          ? snapshot(1, undefined, { enrollment_epoch: 'restarted', certificates })
          : snapshot(
              5,
              { ...view, id: 'new-enrollment' },
              { certificates, enrollment_history: [{ ...view, phase: outcome }] },
            );
      next.answer(Response.json(result));
      await host.next();
      expect(devices.enrollment.value?.url).toBeUndefined();
      expect(devices.enrollment.value?.passphrase === passphrase).toBe(outcome === 'downloaded');
      if (outcome === 'restarted') expect(devices.enrollment.value?.unavailable).toBe(true);
      else expect(devices.enrollment.value?.view?.phase).toBe(outcome);
      devices.closeEnrollment();
      expect(host.calls.filter((call) => call.method === 'DELETE')).toHaveLength(0);
      devices.stop();
    }
  });

  it('cancels a late start answer after close and leaves external enrollment alone unless explicitly cancelled', async () => {
    const host = scriptedHost(),
      devices = createRemoteDevices({ request: host.request, canManage: () => true });
    devices.start();
    defined(await host.next()).answer(Response.json(snapshot(1)));
    const poll = defined(await host.next());
    devices.openEnrollment();
    devices.editEnrollment(draft);
    const start = devices.confirmEnrollment(draft),
      call = defined(await host.next());
    devices.closeEnrollment();
    call.answer(Response.json(answer, { status: 201 }));
    const cancel = defined(await host.next());
    expect(cancel.method).toBe('DELETE');
    expect(cancel.path).toBe(`${REMOTE_DEVICES_PATH}/enrollment/${view.id}`);
    cancel.answer(new Response(null, { status: 204 }));
    await start;
    expect(devices.enrollment.value).toBeUndefined();
    poll.answer(Response.json(snapshot(2, view)));
    await host.next();
    devices.openEnrollment();
    expect(devices.enrollment.value?.view?.id).toBe(view.id);
    expect(devices.enrollment.value?.url).toBeUndefined();
    devices.closeEnrollment(false);
    expect(host.calls.filter((call) => call.method === 'DELETE')).toHaveLength(1);
    devices.openEnrollment();
    devices.closeEnrollment();
    const explicit = defined(await host.next());
    expect(explicit.method).toBe('DELETE');
    explicit.answer(new Response(null, { status: 204 }));
    devices.stop();
  });

  it('drops all ephemeral values when an enrollment expires or host access disappears', async () => {
    const host = scriptedHost(),
      devices = createRemoteDevices({ request: host.request, canManage: () => true });
    devices.start();
    defined(await host.next()).answer(Response.json(snapshot(1)));
    const poll = defined(await host.next());
    devices.openEnrollment();
    devices.editEnrollment(draft);
    const start = devices.confirmEnrollment(draft);
    defined(await host.next()).answer(Response.json(answer, { status: 201 }));
    await start;
    poll.answer(Response.json(snapshot(2, { ...view, phase: 'expired' })));
    const next = defined(await host.next());
    expect(devices.enrollment.value?.view?.phase).toBe('expired');
    expect(devices.enrollment.value?.url).toBeUndefined();
    expect(devices.enrollment.value?.passphrase).toBeUndefined();
    next.answer(Response.json(list(3, { manager: { local: false } })));
    await host.next();
    expect(devices.enrollment.value).toBeUndefined();
    devices.openEnrollment();
    expect(devices.enrollment.value).toBeUndefined();
    devices.stop();
  });
});

describe('HS2-6348BN batch commands for selected Devices rows', () => {
  /** A host that answers the first list read, holds the long poll, and refuses the paths in `refuse`. */
  function batchHost(refuse: readonly string[] = []) {
    const writes: { method: string; path: string; body?: unknown }[] = [];
    let reads = 0;
    const request = vi.fn<typeof fetch>((input, init) => {
      const path = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      const method = init?.method ?? 'GET';
      if (method === 'GET') {
        reads += 1;
        return reads === 1
          ? Promise.resolve(
              Response.json(
                list(1, {
                  pending: [
                    { id: 'P1', label: 'Request one', origin: 'o', created_at: 1, expires_at: 2, approved: false },
                    { id: 'P2', label: 'Request two', origin: 'o', created_at: 1, expires_at: 2, approved: false },
                  ],
                }),
              ),
            )
          : new Promise<Response>(() => undefined);
      }
      writes.push({ method, path, body: typeof init?.body === 'string' ? JSON.parse(init.body) : undefined });
      return Promise.resolve(
        refuse.includes(path) ? Response.json({ error: 'refused by host' }, { status: 409 }) : new Response(null),
      );
    });
    return { request, writes, reads: () => reads };
  }

  it('sends one change per row, marks every row busy, and needs no toast when all succeed', async () => {
    const host = batchHost(),
      showToast = vi.fn();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, showToast });
    devices.start();
    await settle();
    const done = devices.approveMany(['P1', 'P2', 'P1'], 'read_only');
    expect(devices.busy.value).toEqual(['P1', 'P2']);
    expect(await done).toBe(2);
    expect(devices.busy.value).toEqual([]);
    expect(host.writes).toEqual([
      { method: 'POST', path: `${REMOTE_DEVICES_PATH}/approve`, body: { id: 'P1', role: 'read_only' } },
      { method: 'POST', path: `${REMOTE_DEVICES_PATH}/approve`, body: { id: 'P2', role: 'read_only' } },
    ]);
    expect(showToast).not.toHaveBeenCalled();
    // The long poll reports the new list; the batch reads nothing more itself.
    expect(host.reads()).toBe(2);

    host.writes.length = 0;
    expect(await devices.rejectMany(['P1', 'P2'])).toBe(2);
    expect(await devices.renewMany(['D1', 'D2'])).toBe(2);
    expect(await devices.revokeMany(['D1', 'D2'])).toBe(2);
    expect(await devices.renewCertificates(['a b', 'c'])).toBe(2);
    expect(await devices.revokeCertificates(['a b', 'c'])).toBe(2);
    expect(host.writes.map((write) => `${write.method} ${write.path}`)).toEqual([
      `POST ${REMOTE_DEVICES_PATH}/reject`,
      `POST ${REMOTE_DEVICES_PATH}/reject`,
      `POST ${REMOTE_DEVICES_PATH}/devices/D1/renew`,
      `POST ${REMOTE_DEVICES_PATH}/devices/D2/renew`,
      `DELETE ${REMOTE_DEVICES_PATH}/devices/D1`,
      `DELETE ${REMOTE_DEVICES_PATH}/devices/D2`,
      `POST ${REMOTE_DEVICES_PATH}/certificates/a%20b/renew`,
      `POST ${REMOTE_DEVICES_PATH}/certificates/c/renew`,
      `DELETE ${REMOTE_DEVICES_PATH}/certificates/a%20b`,
      `DELETE ${REMOTE_DEVICES_PATH}/certificates/c`,
    ]);
    devices.stop();
  });

  it('keeps going past a refusal, then shows one toast naming it and keeps it in place', async () => {
    const host = batchHost([`${REMOTE_DEVICES_PATH}/reject`]),
      showToast = vi.fn();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, showToast });
    devices.start();
    await settle();
    expect(await devices.rejectMany(['P1', 'P2'])).toBe(0);
    expect(host.writes).toHaveLength(2);
    expect(showToast).toHaveBeenCalledTimes(1);
    expect(showToast).toHaveBeenCalledWith(
      'Could not reject every pairing request. 2 of 2 refused. Request one: refused by host · Request two: refused by host',
    );
    expect(devices.writeError.value).toBe('Request one: refused by host · Request two: refused by host');
    devices.stop();
  });

  it('runs one row as the single command and skips rows already busy', async () => {
    const host = batchHost([`${REMOTE_DEVICES_PATH}/devices/D1/renew`]),
      showToast = vi.fn();
    const devices = createRemoteDevices({ request: host.request, canManage: () => true, showToast });
    expect(await devices.renewMany(['D1'])).toBe(0);
    // The single command's own toast.
    expect(showToast).toHaveBeenCalledWith('Could not renew the device. refused by host');
    expect(await devices.renewMany([])).toBe(0);
    const held = devices.revoke('D3');
    expect(await devices.revokeMany(['D3'])).toBe(0);
    await held;
    expect(host.writes.map((write) => write.path)).toEqual([
      `${REMOTE_DEVICES_PATH}/devices/D1/renew`,
      `${REMOTE_DEVICES_PATH}/devices/D3`,
    ]);
  });
});
