import { describe, expect, it, vi } from 'vitest';

import { desktopPairingBundleBridge } from './pairing-bundle-bridge';

const local = 'http://127.0.0.1:4175';
const prefix = '/__hotsheet/remotes/bundle';

describe('HS2-P8N4H0 bundle request boundary', () => {
  function bridge() {
    const bundles = { choose: vi.fn().mockResolvedValue(null), connect: vi.fn() };
    return { bundles, app: desktopPairingBundleBridge(bundles, () => true, vi.fn()) };
  }

  it('validates the application origin, content type, and body before calling the host', async () => {
    const { app, bundles } = bridge();
    for (const [route, body] of [
      ['choose', '{}'],
      ['selection/register', '{"address":"https://studio.example.test","label":"Synthetic device"}'],
    ]) {
      const request = (url: string, headers: Record<string, string>, input = body) =>
        app.request(`${url}${prefix}/${route}`, { method: 'POST', headers, body: input });
      const json = { 'content-type': 'application/json' };
      expect((await request(local, { ...json, origin: 'https://elsewhere.example.test' })).status).toBe(403);
      expect((await request(local, { ...json, 'sec-fetch-site': 'cross-site' })).status).toBe(403);
      expect((await request('https://desktop.example.test', json)).status).toBe(403);
      expect((await request(local, { 'content-type': 'text/plain' })).status).toBe(415);
      expect((await request(local, { 'content-type': 'application/json-invalid' })).status).toBe(415);
      expect((await request(local, json, '{')).status).toBe(400);
    }
    expect(bundles.choose).not.toHaveBeenCalled();
    expect(bundles.connect).not.toHaveBeenCalled();
  });

  it('accepts same-origin JSON and keeps chooser cancellation private', async () => {
    const { app, bundles } = bridge();
    const response = await app.request(`${local}${prefix}/choose`, {
      method: 'POST',
      headers: { origin: local, 'content-type': 'application/json; charset=utf-8' },
      body: '{}',
    });
    expect(response.status).toBe(200);
    expect(response.headers.get('cache-control')).toBe('no-store');
    expect(await response.json()).toBeNull();
    expect(bundles.choose).toHaveBeenCalledExactlyOnceWith(undefined);
  });
});
