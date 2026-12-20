import { once } from 'node:events';
import { mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { type IncomingHttpHeaders, request as httpRequest, type RequestOptions } from 'node:http';
import { createServer as createHttpsServer, request as httpsRequest, type Server as HttpsServer } from 'node:https';
import type { AddressInfo } from 'node:net';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import WebSocket from 'ws';

import { cargoDebugBinary } from '../scripts/cargo-debug-binary.mjs';
import { execFileAsync, spawnSync } from './child-process';
import { type LocalHostServer, localHostTlsFrom, startLocalHost } from './local-host';
import { createLocalGitTicketStore, openLocalProject } from './project-bridge';
import { REALTIME_PROTOCOL } from './realtime-protocol';
import { defined } from './test-defined';

/**
 * HS2-WSGZZY cross-transport acceptance: one remote-mode browser host, reached three ways a real
 * device reaches it (HS2-747RTD):
 * - direct HTTP: the host's own plain listener;
 * - Tailscale Serve: a TLS-terminating reverse proxy on loopback that keeps the browser's Host
 *   header and adds X-Forwarded-*, as `tailscale serve` does;
 * - direct TLS: the host's own `--tls-cert`/`--tls-key` listener.
 * Each transport must refuse an unauthenticated REST call and WebSocket, pair only through host
 * approval, issue cookies that match its scheme, require the paired Origin for reads and writes, ignore
 * identity headers a client sends, and end a revoked session's open stream. Synthetic data only.
 * Run with HOTSHEET_LIVE_SERVER=1 after building the CLI and server from this checkout.
 */
const live = process.env.HOTSHEET_LIVE_SERVER === '1';
const openssl = spawnSync('openssl', ['version'], { encoding: 'utf8' }).status === 0;
const cli = cargoDebugBinary(fileURLToPath(new URL('../../../', import.meta.url)), 'hotsheet-cli');

async function waitForExit(pid: number): Promise<void> {
  for (let n = 0; n < 300; n += 1) {
    try {
      process.kill(pid, 0);
    } catch {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

interface Reply {
  status: number;
  headers: IncomingHttpHeaders;
  body: string;
}

/** One request over a real socket, trusting the fixture's certificate for https. */
function call(
  url: string,
  ca: Buffer,
  { method = 'GET', headers = {}, body }: { method?: string; headers?: Record<string, string>; body?: string } = {},
): Promise<Reply> {
  return new Promise((resolve, reject) => {
    const options: RequestOptions & { ca?: Buffer } = { method, headers, ca, agent: false };
    const request = (url.startsWith('https:') ? httpsRequest : httpRequest)(url, options, (response) => {
      let text = '';
      response.setEncoding('utf8');
      response.on('data', (chunk: string) => (text += chunk));
      response.on('end', () => {
        resolve({ status: response.statusCode ?? 0, headers: response.headers, body: text });
      });
    });
    request.on('error', reject);
    if (body !== undefined) request.write(body);
    request.end();
  });
}

/** A WebSocket's outcome: opened, or refused with the upgrade's HTTP status. */
function socketOutcome(socket: WebSocket): Promise<'open' | number> {
  return new Promise((resolve, reject) => {
    socket.once('open', () => {
      resolve('open');
    });
    socket.once('unexpected-response', (_request, response) => {
      resolve(response.statusCode ?? 0);
      response.resume();
    });
    socket.once('error', reject);
  });
}

/**
 * A Tailscale Serve stand-in: HTTPS on loopback, proxying to the host's plain loopback listener
 * with the browser's Host kept and X-Forwarded-For/Proto added, upgrades included.
 */
function startServeProxy(target: number, cert: Buffer, key: Buffer): Promise<HttpsServer> {
  const forwarded = (headers: IncomingHttpHeaders) => ({
    ...headers,
    'x-forwarded-for': '100.64.0.7',
    'x-forwarded-proto': 'https',
  });
  const proxy = createHttpsServer({ cert, key }, (incoming, outgoing) => {
    const upstream = httpRequest(
      {
        host: '127.0.0.1',
        port: target,
        method: incoming.method,
        path: incoming.url,
        headers: forwarded(incoming.headers),
      },
      (response) => {
        outgoing.writeHead(response.statusCode ?? 502, response.headers);
        response.pipe(outgoing);
      },
    );
    upstream.on('error', () => outgoing.destroy());
    incoming.pipe(upstream);
  });
  proxy.on('upgrade', (incoming, client, head) => {
    const upstream = connect(target, '127.0.0.1', () => {
      // The browser's own header lines, Host included, then the proxy's forwarding headers.
      const lines = [`${incoming.method ?? 'GET'} ${incoming.url ?? '/'} HTTP/1.1`];
      for (let index = 0; index + 1 < incoming.rawHeaders.length; index += 2)
        lines.push(`${incoming.rawHeaders[index]}: ${incoming.rawHeaders[index + 1]}`);
      lines.push('X-Forwarded-For: 100.64.0.7', 'X-Forwarded-Proto: https');
      upstream.write(`${lines.join('\r\n')}\r\n\r\n`);
      if (head.length) upstream.write(head);
      upstream.pipe(client);
      client.pipe(upstream);
    });
    const end = () => {
      upstream.destroy();
      client.destroy();
    };
    upstream.on('error', end);
    client.on('error', end);
  });
  return new Promise((resolve, reject) => {
    proxy.once('error', reject);
    proxy.listen(0, '127.0.0.1', () => {
      resolve(proxy);
    });
  });
}

describe.skipIf(!live || !openssl)(
  'HS2-WSGZZY remote sign-in across direct HTTP, Tailscale Serve and direct TLS',
  () => {
    let home: string, workspace: string, store: string, checkoutId: string, cert: Buffer, key: Buffer;
    const servers: Array<LocalHostServer | HttpsServer> = [];
    const origins = new Map<string, string>();
    const previous = { home: process.env.HOTSHEET_HOME, mode: process.env.HOTSHEET_BROWSER_AUTH_MODE };

    beforeAll(async () => {
      home = await mkdtemp(join(tmpdir(), 'hs2-transport-home-'));
      workspace = await mkdtemp(join(tmpdir(), 'hs2-transport-work-'));
      process.env.HOTSHEET_HOME = home;
      const made = spawnSync(
        'openssl',
        [
          'req',
          '-x509',
          '-newkey',
          'ec',
          '-pkeyopt',
          'ec_paramgen_curve:prime256v1',
          '-nodes',
          '-days',
          '1',
          '-subj',
          '/CN=127.0.0.1',
          '-addext',
          'subjectAltName=IP:127.0.0.1',
          '-keyout',
          join(home, 'key.pem'),
          '-out',
          join(home, 'cert.pem'),
        ],
        { encoding: 'utf8' },
      );
      if (made.status !== 0) throw new Error(`openssl failed: ${String(made.stderr)}`);
      const tls = localHostTlsFrom(join(home, 'cert.pem'), join(home, 'key.pem'));
      if (!tls) throw new Error('missing fixture certificate');
      ({ cert, key } = tls);
      const project = await mkdtemp(join(workspace, 'synthetic-project-'));
      store = await createLocalGitTicketStore(project);
      checkoutId = (await openLocalProject(project, store)).id;
      process.env.HOTSHEET_BROWSER_AUTH_MODE = 'remote';
      const distRoot = await mkdtemp(join(workspace, 'dist-'));
      await writeFile(join(distRoot, 'index.html'), '<!doctype html><head><title>Hot Sheet</title></head>');
      const port = (server: { address(): AddressInfo | string | null }) => (server.address() as AddressInfo).port;
      const plain = await startLocalHost({ port: 0, distRoot });
      servers.push(plain);
      origins.set('direct HTTP', `http://127.0.0.1:${port(plain)}`);
      const proxy = await startServeProxy(port(plain), cert, key);
      servers.push(proxy);
      origins.set('Tailscale Serve', `https://127.0.0.1:${port(proxy)}`);
      const direct = await startLocalHost({ port: 0, distRoot, tls: { cert, key } });
      servers.push(direct);
      origins.set('direct TLS', `https://127.0.0.1:${port(direct)}`);
    }, 120_000);

    afterAll(async () => {
      try {
        for (const server of servers.reverse()) {
          server.closeAllConnections();
          await new Promise((resolve) => server.close(resolve));
        }
        const stopping: number[] = [];
        for (const name of await readdir(join(home, 'instances')).catch(() => [] as string[])) {
          if (!name.endsWith('.json')) continue;
          const info = JSON.parse(await readFile(join(home, 'instances', name), 'utf8').catch(() => '{}')) as {
            pid?: number;
          };
          if (typeof info.pid !== 'number') continue;
          try {
            process.kill(info.pid, 'SIGTERM');
            stopping.push(info.pid);
          } catch {
            /* exited */
          }
        }
        await Promise.all(stopping.map(waitForExit));
      } finally {
        if (previous.home === undefined) delete process.env.HOTSHEET_HOME;
        else process.env.HOTSHEET_HOME = previous.home;
        if (previous.mode === undefined) delete process.env.HOTSHEET_BROWSER_AUTH_MODE;
        else process.env.HOTSHEET_BROWSER_AUTH_MODE = previous.mode;
        await rm(home, { recursive: true, force: true, maxRetries: 5 });
        await rm(workspace, { recursive: true, force: true, maxRetries: 5 });
      }
    }, 120_000);

    for (const transport of ['direct HTTP', 'Tailscale Serve', 'direct TLS'] as const) {
      it(`${transport}: refuses strangers, pairs through the host, enforces CSRF and Origin, and ends a revoked stream`, async () => {
        const origin = origins.get(transport)!;
        const secure = origin.startsWith('https:');
        const api = (path: string) => `${origin}/__hotsheet${path}`;
        const ws = (path: string, headers: Record<string, string>) =>
          new WebSocket(`${origin.replace(/^http/, 'ws')}/__hotsheet${path}`, { headers, ca: cert });
        // HS2-S17XGB: the project's tickets channel socket, the page's change stream.
        const sync = `/project-api/${checkoutId}/rt/tickets/ws?client=synthetic-tab`;

        // Strangers: no session, a spoofed bearer, or identity headers a proxy might add.
        expect((await call(api('/checkouts'), cert)).status).toBe(401);
        const spoofs: Array<Record<string, string>> = [
          { 'x-hotsheet-secret': 'synthetic-spoof' },
          { 'tailscale-user-login': 'owner@example.invalid', 'tailscale-user-name': 'Owner' },
          { 'x-forwarded-for': '127.0.0.1', 'x-real-ip': '127.0.0.1' },
        ];
        for (const spoof of spoofs)
          expect((await call(api('/checkouts'), cert, { headers: { origin, ...spoof } })).status).toBe(401);
        expect(await socketOutcome(ws(sync, { origin }))).toBe(401);

        // Pairing waits for the host owner, then redeems once.
        const json = { 'content-type': 'application/json', origin };
        const paired = await call(api('/remote-auth/pair'), cert, {
          method: 'POST',
          headers: json,
          body: JSON.stringify({ label: `Synthetic ${transport} browser` }),
        });
        expect(paired.status).toBe(201);
        const { id, challenge } = JSON.parse(paired.body) as { id: string; challenge: string };
        const redeem = () =>
          call(api('/remote-auth/redeem'), cert, {
            method: 'POST',
            headers: json,
            body: JSON.stringify({ id, challenge }),
          });
        expect((await redeem()).status).toBe(409);
        await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'approve', id, '--role', 'read_write'], {
          env: { ...process.env, HOTSHEET_HOME: home },
        });
        const redeemed = await redeem();
        expect(redeemed.status).toBe(200);
        expect((await redeem()).status).toBe(401);

        // Cookies follow the transport's scheme: Secure exactly when the browser used HTTPS.
        const setCookies = redeemed.headers['set-cookie'] ?? [];
        expect(setCookies).toHaveLength(2);
        for (const line of setCookies) {
          expect(line).toContain('SameSite=Strict');
          expect(/;\s*Secure/i.test(line)).toBe(secure);
        }
        expect(setCookies[0]).toContain('HttpOnly');
        const cookie = setCookies.map((line) => line.split(';')[0]).join('; ');
        const csrf = defined(defined(defined(setCookies[1]).split(';')[0]).split('=')[1]);
        const device = JSON.parse(redeemed.body) as { id: string; role: string };
        expect(device.role).toBe('read_write');

        // Reads need the paired Origin; writes also need the CSRF token.
        expect((await call(api('/checkouts'), cert, { headers: { cookie, origin } })).status).toBe(200);
        expect(
          (await call(api('/checkouts'), cert, { headers: { cookie, origin: 'https://foreign.invalid' } })).status,
        ).toBe(401);
        const create = (headers: Record<string, string>) =>
          call(api(`/project-api/${checkoutId}/tickets`), cert, {
            method: 'POST',
            headers: { cookie, 'content-type': 'application/json', ...headers },
            body: JSON.stringify({ title: `Synthetic ${transport} ticket` }),
          });
        // The host supplies the session's CSRF token from its cookie only for a same-origin write; the
        // paired Origin is the browser-facing guard (docs/04 §4.6.1).
        const foreignOrigins: Array<Record<string, string>> = [
          {},
          { origin: 'https://foreign.invalid' },
          { origin: 'null' },
        ];
        for (const foreign of foreignOrigins)
          expect([401, 403]).toContain((await create({ ...foreign, 'x-hotsheet-csrf': csrf })).status);
        const created = await create({ origin, 'x-hotsheet-csrf': csrf });
        expect(created.status, created.body).toBeLessThan(300);

        // WebSockets need the session and the paired Origin; revocation ends an open one.
        expect(await socketOutcome(ws(sync, { cookie, origin: 'https://foreign.invalid' }))).not.toBe('open');
        const socket = ws(sync, { cookie, origin });
        expect(await socketOutcome(socket)).toBe('open');
        // HS2-S17XGB: the channel follows its topics once the page says hello, as a page does.
        const welcomed = once(socket, 'message');
        socket.send(
          JSON.stringify({ type: 'hello', protocol: REALTIME_PROTOCOL, resume: null, topics: ['store:*'], seen: {} }),
        );
        await welcomed;
        const closed = once(socket, 'close');
        await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'revoke', device.id], {
          env: { ...process.env, HOTSHEET_HOME: home },
        });
        await Promise.race([
          closed,
          new Promise((_, reject) =>
            setTimeout(() => {
              reject(new Error('revoked WebSocket stayed open'));
            }, 3_000),
          ),
        ]);
        expect((await call(api('/checkouts'), cert, { headers: { cookie, origin } })).status).toBe(401);
      }, 120_000);
    }
  },
);
