import { describe, expect, it, vi } from 'vitest';

import { defined } from '../test-defined';
import { createRemoteDevices, REMOTE_DEVICES_BACKOFF, REMOTE_DEVICES_PATH, renewalFileName } from './remote-devices';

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
