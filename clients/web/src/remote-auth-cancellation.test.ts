import { afterEach, describe, expect, it, vi } from 'vitest';

import { createDevApp } from './dev-server';
import * as projectBridge from './project-bridge';

const ownerPath = '/__hotsheet/remote-auth/owner';
const ownerList = { revision: 7, devices: [], pending: [] };

function gate() {
  let open!: () => void;
  const waiting = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { waiting, open };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

describe('HS2-VVEHJ7 owner-request cancellation', () => {
  it('settles the disconnected request while its independent peer finishes', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', undefined);
    const bothEntered = gate();
    const bootstrapReady = gate();
    const observed = vi.fn<(error: unknown, signal: AbortSignal) => void>();
    const upstream = `data:application/json,${encodeURIComponent(JSON.stringify(ownerList))}`;
    let pending = 0;
    const forward = vi.spyOn(projectBridge, 'browserAuthRequest').mockImplementation(async (_path, request) => {
      if (++pending === 2) bothEntered.open();
      await bootstrapReady.waiting;
      try {
        return await fetch(upstream, { signal: request.signal });
      } catch (error) {
        observed(error, request.signal);
        throw error;
      }
    });
    const app = createDevApp();
    const disconnect = new AbortController();
    const outcomes = Promise.allSettled([
      app.request(ownerPath, { signal: disconnect.signal }),
      app.request(ownerPath),
    ]);

    await bothEntered.waiting;
    // @hono/node-server uses the string form of the socket error as the Web Request abort reason.
    const reason = 'Error: aborted';
    disconnect.abort(reason);
    bootstrapReady.open();

    const [abandoned, live] = await outcomes;
    expect(forward).toHaveBeenCalledTimes(2);
    expect(observed).toHaveBeenCalledTimes(1);
    expect(observed).toHaveBeenCalledWith(reason, expect.objectContaining({ aborted: true, reason }));
    expect(live).toMatchObject({ status: 'fulfilled', value: { status: 200 } });
    if (live.status === 'fulfilled') expect(await live.value.json()).toEqual(ownerList);
    expect(abandoned).toMatchObject({ status: 'fulfilled', value: { status: 204 } });
  });

  it.each([false, true])('preserves a different upstream failure with request canceled: %s', async (cancelled) => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', undefined);
    const upstreamError = new Error('synthetic upstream failure');
    vi.spyOn(projectBridge, 'browserAuthRequest').mockRejectedValue(upstreamError);
    const disconnect = new AbortController();
    if (cancelled) disconnect.abort(new Error(upstreamError.message));

    const app = createDevApp();
    const reported = vi.fn<(error: Error) => void>();
    app.onError((error, context) => {
      reported(error);
      return context.body(null, 502);
    });

    expect((await app.request(ownerPath, { signal: disconnect.signal })).status).toBe(502);
    expect(reported).toHaveBeenCalledTimes(1);
    expect(reported.mock.calls[0]?.[0]).toBe(upstreamError);
  });
});
