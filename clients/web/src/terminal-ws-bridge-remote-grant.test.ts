import { once } from 'node:events';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { afterEach, describe, expect, it, vi } from 'vitest';
import WebSocket from 'ws';

import { CHANNEL_MUX_PATH } from './realtime-channel-mux';
import { hideRemoteProjects, installProjectWebSocketBridge } from './terminal-ws-bridge';

const grants = vi.hoisted(() => ({ local: false }));

vi.mock('./project-bridge', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./project-bridge')>()),
  // The real session check asks the machine server; here it answers with the test's grants.
  browserAuthRequest: vi.fn(async () => Response.json({ origin: 'http://synthetic.invalid', ...grants })),
}));

const REMOTE = encodeURIComponent('remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:synthetic');
const servers: Server[] = [];

afterEach(async () => {
  vi.unstubAllEnvs();
  await Promise.all(servers.splice(0).map((server) => new Promise((done) => server.close(done))));
});

async function bridge(resolveChannel: (project: string) => string | undefined) {
  vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
  const http = createServer();
  servers.push(http);
  installProjectWebSocketBridge(
    { httpServer: http },
    () => undefined,
    resolveChannel,
    () => undefined,
  );
  await new Promise<void>((done) => {
    http.listen(0, '127.0.0.1', () => {
      done();
    });
  });
  const port = (http.address() as AddressInfo).port;
  const open = (path: string) => {
    const client = new WebSocket(`ws://127.0.0.1:${port}${path}`, {
      headers: { cookie: 'hs2_remote_session=synthetic', origin: `http://127.0.0.1:${port}` },
    });
    client.on('error', () => undefined);
    return client;
  };
  return { open };
}

describe('HS2-F04J42 cross-server tabs on a remote-mode host need the local grant', () => {
  it('hides only remote project ids from a resolver', async () => {
    const resolve = vi.fn((project: string) => `ws://upstream.invalid/${project}`);
    const hidden = hideRemoteProjects(resolve);
    expect(await hidden(REMOTE)).toBeUndefined();
    expect(await hidden(decodeURIComponent(REMOTE))).toBeUndefined();
    expect(await hidden('local-checkout')).toBe('ws://upstream.invalid/local-checkout');
    expect(resolve).toHaveBeenCalledTimes(1);
  });

  it('refuses a remote project socket to a plain session without resolving it', async () => {
    grants.local = false;
    const resolveChannel = vi.fn<(project: string) => string | undefined>(() => undefined);
    const { open } = await bridge(resolveChannel);
    const client = open(`/__hotsheet/project-api/${REMOTE}/rt/tickets/ws`);
    const [, response] = (await once(client, 'unexpected-response')) as [unknown, { statusCode?: number }];
    expect(response.statusCode).toBe(404);
    expect(resolveChannel).not.toHaveBeenCalled();
    client.terminate();
    // The same session still resolves this host's own projects.
    const local = open('/__hotsheet/project-api/local-checkout/rt/tickets/ws');
    await once(local, 'unexpected-response');
    expect(resolveChannel).toHaveBeenCalledWith('local-checkout');
    local.terminate();
  });

  it('resolves a remote project socket for a local-grant session', async () => {
    grants.local = true;
    const resolveChannel = vi.fn<(project: string) => string | undefined>(() => undefined);
    const { open } = await bridge(resolveChannel);
    const client = open(`/__hotsheet/project-api/${REMOTE}/rt/tickets/ws`);
    await once(client, 'unexpected-response');
    expect(resolveChannel).toHaveBeenCalledWith(decodeURIComponent(REMOTE));
    client.terminate();
  });

  it('closes a channel mux socket to a remote project for a plain session', async () => {
    grants.local = false;
    const resolveChannel = vi.fn<(project: string) => string | undefined>(() => undefined);
    const { open } = await bridge(resolveChannel);
    const client = open(CHANNEL_MUX_PATH);
    await once(client, 'open');
    const answer = new Promise<unknown>((done) => {
      client.on('message', (data) => {
        done(JSON.parse((data as Buffer).toString()));
      });
    });
    client.send(
      JSON.stringify({ version: 1, type: 'open', id: 1, path: `/__hotsheet/project-api/${REMOTE}/rt/tickets/ws` }),
    );
    expect(await answer).toMatchObject({ type: 'closed', id: 1 });
    expect(resolveChannel).not.toHaveBeenCalled();
    client.close();
  });
});
