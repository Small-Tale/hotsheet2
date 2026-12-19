import { afterEach, describe, expect, it, vi } from 'vitest';

import { browserSessionGrants, resetBrowserSessionGrants } from './client-origin';
import {
  readBrowserPairing,
  readRemoteSession,
  redeemBrowserPairing,
  REMOTE_AUTH_PATHS,
  remoteAuthAccessDenied,
  remoteAuthFailureMessage,
  requestBrowserPairing,
  requestBrowserRenewal,
} from './remote-auth-client';
import { defined } from './test-defined';

const PAIRING = { id: 'p1', server_id: 's1', challenge: 'c1', expires_at: 1_800_000_000 };
const GRANTS = { local: false, admin: false };
const answer = (status: number, body?: unknown) =>
  vi
    .fn<typeof fetch>()
    .mockResolvedValue(body === undefined ? new Response(null, { status }) : Response.json(body, { status }));

afterEach(() => {
  resetBrowserSessionGrants();
});

describe('remote-auth client (HS2-D2J7X7)', () => {
  it('reads a usable session, records its grants, and maps every failure to its screen', async () => {
    const ok = answer(200, GRANTS);
    expect(await readRemoteSession({ fetcher: ok })).toBe('ok');
    expect(ok).toHaveBeenCalledWith(REMOTE_AUTH_PATHS.session, { credentials: 'same-origin' });
    expect(browserSessionGrants()).toBeDefined();
    expect(await readRemoteSession({ fetcher: answer(401, { code: 'session_expired' }) })).toBe('expired');
    expect(await readRemoteSession({ fetcher: answer(401, { code: 'session_revoked' }) })).toBe('revoked');
    expect(await readRemoteSession({ fetcher: answer(401, { code: 'other' }) })).toBe('pair');
    expect(await readRemoteSession({ fetcher: answer(401) })).toBe('pair');
    expect(await readRemoteSession({ fetcher: answer(502) })).toBe('unreachable');
    expect(
      await readRemoteSession({ fetcher: vi.fn<typeof fetch>().mockRejectedValue(new TypeError('offline')) }),
    ).toBe('unreachable');
  });

  it('passes the abort signal, and an aborted read is unreachable rather than an error', async () => {
    const controller = new AbortController();
    const fetcher = vi.fn<typeof fetch>((_input, init) => {
      const signal = init?.signal;
      return new Promise<Response>((_resolve, reject) => {
        signal?.addEventListener('abort', () => {
          reject(new DOMException('aborted', 'AbortError'));
        });
      });
    });
    const pending = readRemoteSession({ fetcher, signal: controller.signal });
    controller.abort();
    expect(await pending).toBe('unreachable');
    expect(defined(fetcher.mock.calls[0])[1]?.signal).toBe(controller.signal);
  });

  it('requests a renewal: accepted with its body, a 401 with its screen, anything else refused', async () => {
    const ok = answer(200, { expires_at: 5 });
    expect(await requestBrowserRenewal({ fetcher: ok })).toEqual({ ok: true, body: { expires_at: 5 } });
    expect(ok).toHaveBeenCalledWith(REMOTE_AUTH_PATHS.renewal, {
      method: 'POST',
      credentials: 'same-origin',
    });
    expect(await requestBrowserRenewal({ fetcher: answer(200) })).toEqual({ ok: true, body: undefined });
    expect(await requestBrowserRenewal({ fetcher: answer(401, { code: 'session_revoked' }) })).toEqual({
      ok: false,
      status: 401,
      mode: 'revoked',
    });
    expect(await requestBrowserRenewal({ fetcher: answer(503) })).toEqual({ ok: false, status: 503 });
  });

  it('requests a pairing and refuses an invalid or rate-limited answer with its message', async () => {
    const ok = answer(200, PAIRING);
    expect(await requestBrowserPairing('Synthetic laptop', { fetcher: ok })).toEqual(PAIRING);
    expect(JSON.parse(defined(ok.mock.calls[0])[1]?.body as string)).toEqual({ label: 'Synthetic laptop' });
    await expect(requestBrowserPairing('x', { fetcher: answer(429) })).rejects.toThrow(
      'Too many requests. Wait a minute and try again.',
    );
    await expect(requestBrowserPairing('x', { fetcher: answer(500) })).rejects.toThrow('Could not request access.');
    await expect(requestBrowserPairing('x', { fetcher: answer(200, { id: '' }) })).rejects.toThrow(
      'Could not request access.',
    );
    expect(await readBrowserPairing(Response.json({ ...PAIRING, expires_at: 1.5 }))).toBeUndefined();
  });

  it('redeems an approved pairing, records the grants, and names each refusal', async () => {
    const ok = answer(200, GRANTS);
    await redeemBrowserPairing(PAIRING, { fetcher: ok });
    expect(JSON.parse(defined(ok.mock.calls[0])[1]?.body as string)).toEqual({ id: 'p1', challenge: 'c1' });
    expect(browserSessionGrants()).toBeDefined();
    resetBrowserSessionGrants();
    await expect(redeemBrowserPairing(PAIRING, { fetcher: answer(409) })).rejects.toThrow('Waiting for host approval.');
    await expect(redeemBrowserPairing(PAIRING, { fetcher: answer(410) })).rejects.toThrow(
      'Request expired. Start again.',
    );
    await expect(redeemBrowserPairing(PAIRING, { fetcher: answer(403) })).rejects.toThrow('Access was not granted.');
    expect(browserSessionGrants()).toBeUndefined();
  });

  it('treats 401 and 403 alone as a missing grant, and keeps one message table', () => {
    expect([200, 401, 403, 404, 503].map(remoteAuthAccessDenied)).toEqual([false, true, true, false, false]);
    expect(remoteAuthFailureMessage('pair', 429)).toBe('Too many requests. Wait a minute and try again.');
    expect(remoteAuthFailureMessage('redeem', 500)).toBe('Access was not granted.');
  });
});
