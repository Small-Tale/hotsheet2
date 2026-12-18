import { once } from 'node:events';
import { mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import type { Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { type BrowserType, chromium, type Page, webkit, type WebSocketRoute } from '@playwright/test';
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import WebSocket from 'ws';

import { cargoDebugBinary } from '../scripts/cargo-debug-binary.mjs';
import { proxyFetch } from '../tests/proxy-fetch';
import { execFileAsync } from './child-process';
import { createDevApp } from './dev-server';
import { createLocalHostApp, startLocalHost } from './local-host';
import { createLocalGitTicketStore, openLocalProject } from './project-bridge';
import { beginRemotePairing } from './remote-projects/host';
import { defined } from './test-defined';

// Built CLI/server binaries run against a private, synthetic machine home and store.
// Run with HOTSHEET_LIVE_SERVER=1 after building both binaries from this checkout.
const live = process.env.HOTSHEET_LIVE_SERVER === '1';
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

/** Rails slide when the width changes; capture once every animation has finished. */
const settled = (target: Page) =>
  target.waitForFunction(() =>
    document
      .getAnimations()
      .every(
        (animation) =>
          animation.effect?.getComputedTiming().iterations === Infinity || animation.playState !== 'running',
      ),
  );

async function startRemoteAuthFixture() {
  const previousHome = process.env.HOTSHEET_HOME;
  const previousMode = process.env.HOTSHEET_BROWSER_AUTH_MODE;
  const home = await mkdtemp(join(tmpdir(), 'hs2-remote-auth-home-'));
  let workspace: string | undefined;
  let host: Server | undefined;

  const close = async () => {
    try {
      const ownedHost = host;
      if (ownedHost) {
        await new Promise<void>((resolve) => {
          ownedHost.close(() => {
            resolve();
          });
        });
      }
      const stopping: number[] = [];
      for (const name of await readdir(join(home, 'instances')).catch(() => [] as string[])) {
        if (!name.endsWith('.json')) continue;
        const info = JSON.parse(await readFile(join(home, 'instances', name), 'utf8').catch(() => '{}')) as {
          pid?: number;
        };
        if (typeof info.pid === 'number') {
          try {
            process.kill(info.pid, 'SIGTERM');
            stopping.push(info.pid);
          } catch {
            /* exited */
          }
        }
      }
      await Promise.all(stopping.map(waitForExit));
    } finally {
      if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
      else process.env.HOTSHEET_HOME = previousHome;
      if (previousMode === undefined) delete process.env.HOTSHEET_BROWSER_AUTH_MODE;
      else process.env.HOTSHEET_BROWSER_AUTH_MODE = previousMode;
      await rm(home, { recursive: true, force: true, maxRetries: 5 });
      if (workspace) await rm(workspace, { recursive: true, force: true, maxRetries: 5 });
    }
  };

  try {
    workspace = await mkdtemp(join(tmpdir(), 'hs2-remote-auth-work-'));
    process.env.HOTSHEET_HOME = home;
    const project = await mkdtemp(join(workspace, 'synthetic-project-'));
    const store = await createLocalGitTicketStore(project);
    const opened = await openLocalProject(project, store);
    process.env.HOTSHEET_BROWSER_AUTH_MODE = 'remote';
    host = await startLocalHost({ port: 0, distRoot: fileURLToPath(new URL('../dist', import.meta.url)) });
    const origin = `http://127.0.0.1:${(host.address() as AddressInfo).port}`;
    return { home, workspace, store, project, checkoutId: opened.id, checkoutRoot: opened.root, origin, close };
  } catch (error) {
    await close();
    throw error;
  }
}

type RemoteAuthFixture = Awaited<ReturnType<typeof startRemoteAuthFixture>>;

// Separate machine homes own separate native rate buckets (HS2-FVRZKM).
// Keep these hosts sequential because the bridge resolves its machine home from process.env.
describe.skipIf(!live)('HS2-7DBJMS isolated remote-auth HTTP cases', () => {
  let fixture: RemoteAuthFixture | undefined;
  beforeEach(async () => {
    fixture = await startRemoteAuthFixture();
  }, 120_000);
  afterEach(async () => {
    await fixture?.close();
    fixture = undefined;
  }, 120_000);

  const activeFixture = () => {
    if (!fixture) throw new Error('Remote auth fixture did not start');
    return fixture;
  };

  it('requires host approval, forwards only the session, and revokes both host paths', async () => {
    const { home, workspace, store, project, checkoutId, checkoutRoot, origin } = activeFixture();
    const bridge = createDevApp();
    const url = (path: string) => `${origin}/__hotsheet${path}`;
    const post = (path: string, value: unknown, headers: Record<string, string> = {}) =>
      bridge.request(url(path), {
        method: 'POST',
        headers: { origin, 'content-type': 'application/json', ...headers },
        body: JSON.stringify(value),
      });
    expect((await bridge.request(url('/checkouts'))).status).toBe(401);
    expect(
      (
        await bridge.request(url('/project-api/spoof/tickets'), {
          headers: { 'x-hotsheet-secret': 'synthetic-spoof' },
        })
      ).status,
    ).toBe(401);

    const pairing = await post('/remote-auth/pair', { label: 'Synthetic browser' });
    expect(pairing.status).toBe(201);
    const { id, challenge } = (await pairing.json()) as { id: string; challenge: string };
    expect((await post('/remote-auth/redeem', { id, challenge })).status).toBe(409);

    await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'approve', id, '--role', 'read_only'], {
      env: { ...process.env, HOTSHEET_HOME: home },
    });
    const redeemed = await post('/remote-auth/redeem', { id, challenge });
    expect(redeemed.status).toBe(200);
    const cookies = redeemed.headers.getSetCookie();
    expect(cookies).toHaveLength(2);
    const cookie = cookies.map((line) => line.split(';')[0]).join('; ');
    const csrf = defined(defined(defined(cookies[1]).split('=')[1]).split(';')[0]);
    const device = (await redeemed.json()) as { id: string; role: string };
    expect(device.role).toBe('read_only');
    expect((await post('/remote-auth/redeem', { id, challenge })).status).toBe(401);

    const headers = { cookie, origin };
    expect((await bridge.request(url('/checkouts'), { headers })).status).toBe(200);
    expect((await bridge.request(url(`/project-api/${checkoutId}/tickets`), { headers })).status).toBe(200);
    const localHost = createLocalHostApp('/nonexistent-synthetic-dist', createDevApp());
    expect((await localHost.request(url('/checkouts'), { headers })).status).toBe(200);
    expect((await localHost.request(url('/checkouts'))).status).toBe(401);
    expect((await bridge.request(url('/desktop-storage'), { headers })).status).toBe(404);
    expect(
      (
        await bridge.request(url('/project-api/spoof/tickets'), {
          headers: { ...headers, 'x-hotsheet-secret': 'synthetic-spoof' },
        })
      ).status,
    ).toBe(404); // session authenticated, project absent
    expect(
      (
        await bridge.request(url('/checkouts'), {
          headers: { cookie, origin: 'http://foreign.invalid' },
        })
      ).status,
    ).toBe(401);
    // HS2-3HC9HT: the remote session opens only registered checkouts, through its own route.
    const sessionPost = (path: string, value: unknown, from = origin) =>
      bridge.request(url(path), {
        method: 'POST',
        headers: { cookie, origin: from, 'content-type': 'application/json' },
        body: JSON.stringify(value),
      });
    expect((await sessionPost('/projects/open', { root: project })).status).toBe(404);
    expect((await sessionPost('/remote/projects/open', { root: workspace })).status).toBe(403);
    expect((await sessionPost('/remote/projects/open', { root: project }, 'http://foreign.invalid')).status).toBe(401);
    const remoteOpen = await sessionPost('/remote/projects/open', { root: project });
    expect(remoteOpen.status).toBe(201);
    expect(((await remoteOpen.json()) as { id: string }).id).toBe(checkoutId);
    // HS2-CD8YNK: behind Tailscale Serve the host sees a different request URL than the paired origin.
    const proxied = await bridge.request('http://synthetic-proxy.invalid/__hotsheet/remote/projects/open', {
      method: 'POST',
      headers: { cookie, origin, 'content-type': 'application/json' },
      body: JSON.stringify({ root: project }),
    });
    expect(proxied.status).toBe(201);
    // HS2-ZVSMTZ: the multiplexed change poll rides the remote session to the real server.
    const muxed = await bridge.request(url('/change-mux/poll'), {
      method: 'POST',
      headers: { cookie, origin, 'content-type': 'application/json' },
      body: JSON.stringify({ version: 1, client: 'synthetic-tab', polls: [{ project: checkoutId, timeout_ms: 0 }] }),
    });
    expect(muxed.status).toBe(200);
    expect(((await muxed.json()) as { results: Array<{ status: number }> }).results[0]?.status).toBe(200);
    // HS2-9FWETT: migration status for a registered checkout, refused for anything else.
    const status = (root: string) =>
      bridge.request(url(`/remote/projects/migration-jobs?root=${encodeURIComponent(root)}`), { headers });
    expect((await status(checkoutRoot)).status).toBe(200);
    expect((await status(workspace)).status).toBe(403);
    const deniedWrite = await bridge.request(url(`/project-api/${checkoutId}/tickets`), {
      method: 'POST',
      headers: { ...headers, 'x-hotsheet-csrf': csrf },
      body: '{}',
    });
    expect(deniedWrite.status).toBe(403);

    const socket = new WebSocket(`${origin.replace('http:', 'ws:')}/__hotsheet/project-api/${checkoutId}/ws/sync`, {
      headers: { cookie, origin },
    });
    await once(socket, 'open');

    await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'revoke', device.id], {
      env: { ...process.env, HOTSHEET_HOME: home },
    });
    await Promise.race([
      once(socket, 'close'),
      new Promise((_, reject) => {
        setTimeout(() => {
          reject(new Error('revoked WebSocket stayed open'));
        }, 3_000);
      }),
    ]);
    expect((await bridge.request(url('/checkouts'), { headers })).status).toBe(401);
    expect((await localHost.request(url('/checkouts'), { headers })).status).toBe(401);
  }, 120_000);

  it('HS2-H4REBS pairs a peer host through the remote-mode gateway with its own session only', async () => {
    const { home, store, checkoutId, origin } = activeFixture();
    // The peer's browser origin differs from this host's; the gateway serves the machine protocol natively.
    const peerOrigin = 'http://127.0.0.1:4999';
    // The identity stays authenticated (docs/08 §8.2.1); the gateway does not open it.
    expect((await fetch(`${origin}/remote-identity`)).status).toBe(401);
    // A smuggled machine secret is stripped, so it never authenticates through the gateway.
    const smuggled = await fetch(`${origin}/remote-checkouts?secret=synthetic-spoof`, {
      headers: { 'x-hotsheet-secret': 'synthetic-spoof' },
    });
    expect(smuggled.status).toBe(401);

    // The desktop pairing start reads only the pair answer through the gateway.
    const pairing = await beginRemotePairing(origin, 'Synthetic peer', peerOrigin);
    // Redeem natively, as the peer's host does. The CLI registration that follows in production
    // stores the credential in the OS keychain, so this test stops before it.
    const challenge = await fetch(`${origin}/remote-auth/pair`, {
      method: 'POST',
      headers: { origin: peerOrigin, 'content-type': 'application/json' },
      body: JSON.stringify({ label: 'Synthetic peer two' }),
    });
    const { id, challenge: proof } = (await challenge.json()) as { id: string; challenge: string };
    await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'approve', id, '--role', 'read_write'], {
      env: { ...process.env, HOTSHEET_HOME: home },
    });
    const redeemed = await fetch(`${origin}/remote-auth/redeem`, {
      method: 'POST',
      headers: { origin: peerOrigin, 'content-type': 'application/json' },
      body: JSON.stringify({ id, challenge: proof }),
    });
    expect(redeemed.status).toBe(200);
    const session = redeemed.headers
      .getSetCookie()
      .find((line) => line.startsWith('hs2_remote_session='))
      ?.split(';')[0];
    expect(session).toBeDefined();
    const headers = { cookie: session ?? '', origin: peerOrigin };
    // The authenticated identity and checkouts the CLI probe reads, through the gateway.
    const identity = await fetch(`${origin}/remote-identity`, { headers });
    expect(identity.status).toBe(200);
    expect(((await identity.json()) as { server_id: string }).server_id).toBe(pairing.serverId);
    const checkouts = await fetch(`${origin}/remote-checkouts`, { headers });
    expect(checkouts.status).toBe(200);
    expect(((await checkouts.json()) as Array<{ id: string }>).map((checkout) => checkout.id)).toContain(checkoutId);
  }, 120_000);

  it('HS2-FVRZKM keeps the native pairing quota local to one fixture', async () => {
    const pair = (origin: string, label: string) =>
      fetch(`${origin}/remote-auth/pair`, {
        method: 'POST',
        headers: { origin, 'content-type': 'application/json' },
        body: JSON.stringify({ label }),
      });

    const first = activeFixture();
    for (let request = 1; request <= 10; request += 1) {
      const accepted = await pair(first.origin, `Synthetic browser ${request}`);
      expect(accepted.status).toBe(201);
      await accepted.text();
    }
    const limited = await pair(first.origin, 'Synthetic browser over quota');
    expect(limited.status).toBe(429);
    expect(await limited.json()).toMatchObject({ code: 'rate_limited' });

    fixture = undefined;
    await first.close();
    fixture = await startRemoteAuthFixture();
    expect(fixture.home).not.toBe(first.home);
    const accepted = await pair(fixture.origin, 'Synthetic browser on a fresh fixture');
    expect(accepted.status).toBe(201);
    await accepted.text();
  }, 120_000);
});

describe.skipIf(!live)('HS2-7DBJMS real browser bridge and server', () => {
  let home = '';
  let workspace = '';
  let store = '';
  let project = '';
  let checkoutId = '';
  let checkoutRoot = '';
  let origin = '';
  let fixture: RemoteAuthFixture | undefined;
  // HS2-FTHRV5: captures land in this file's own workspace (removed in afterAll) unless
  // HOTSHEET_CAPTURE_DIR asks to keep them, never loose in the shared temp root.
  const captureDir = () => process.env.HOTSHEET_CAPTURE_DIR ?? join(workspace, 'captures');

  beforeAll(async () => {
    // This ordered group uses seven pair requests: one UI pairing, five grant
    // setup and action checks, and one live notification using the seeded grants.
    fixture = await startRemoteAuthFixture();
    ({ home, workspace, store, project, checkoutId, checkoutRoot, origin } = fixture);
  }, 120_000);

  afterAll(async () => {
    await fixture?.close();
  }, 120_000);

  it('renders and completes pairing in the shipped browser app at three widths', async () => {
    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      const errors: string[] = [];
      page.on('pageerror', (error) => errors.push(error.message));
      page.on('requestfailed', (request) => errors.push(`${request.url()}: ${request.failure()?.errorText}`));
      await page.goto(origin);
      await page.getByRole('heading', { name: 'Pair this browser with Hot Sheet' }).waitFor();
      await page.screenshot({ path: join(captureDir(), 'hs2-7dbjms-pairing-wide.png'), fullPage: true });
      await page.setViewportSize({ width: 768, height: 900 });
      await page.screenshot({ path: join(captureDir(), 'hs2-7dbjms-pairing-medium.png'), fullPage: true });
      await page.setViewportSize({ width: 375, height: 812 });
      await page.screenshot({ path: join(captureDir(), 'hs2-7dbjms-pairing-narrow.png'), fullPage: true });
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.getByRole('textbox', { name: 'Device name' }).fill('Synthetic browser UI');
      await page.getByRole('button', { name: 'Request Access' }).click();
      const id = await page.locator('.remote-auth-screen__request code').first().textContent();
      expect(id).toBeTruthy();
      await execFileAsync(cli, ['-C', store, 'remote', 'sessions', 'approve', id!, '--role', 'read_write'], {
        env: { ...process.env, HOTSHEET_HOME: home },
      });
      await page.getByRole('button', { name: 'Continue After Approval' }).click();
      await page.waitForTimeout(1_000);
      await page.screenshot({ path: join(captureDir(), 'hs2-7dbjms-after-approval.png'), fullPage: true });
      await page
        .getByText('Open a Hot Sheet Project')
        .waitFor({ timeout: 10_000 })
        .catch(async () => {
          throw new Error(
            `Post-pairing app failed: ${errors.join(' | ')}; body=${(await page.locator('body').innerText()).slice(0, 300)}`,
          );
        });
      // HS2-3HC9HT: the approved session opens a registered checkout from the remote picker.
      const opens: number[] = [];
      page.on('response', (response) => {
        if (new URL(response.url()).pathname.endsWith('/projects/open')) opens.push(response.status());
      });
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      expect(opens).toEqual([201]);
      await page.screenshot({ path: join(captureDir(), 'hs2-3hc9ht-remote-project-open.png'), fullPage: true });
    } finally {
      await browser.close();
    }
  }, 120_000);

  /** Sessions the grant tests share, so the suite stays under the ten-requests-a-minute pairing limit. */
  const granted: Record<'plain' | 'admin' | 'host', { cookie: string; session: string; csrf: string; id: string }> =
    {} as never;

  it('HS2-85W6BE / HS2-DXM0YN trusts host actions and device management by session grant, not URL', async () => {
    const bridge = createDevApp();
    const url = (path: string) => `${origin}/__hotsheet${path}`;
    const cliRun = (args: string[]) =>
      execFileAsync(cli, ['-C', store, 'remote', 'sessions', ...args], {
        env: { ...process.env, HOTSHEET_HOME: home },
      });
    const request = (path: string, method = 'GET', body?: unknown, headers: Record<string, string> = {}) =>
      bridge.request(url(path), {
        method,
        headers: { origin, ...(body === undefined ? {} : { 'content-type': 'application/json' }), ...headers },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    const pending = async (label: string) =>
      (await (await request('/remote-auth/pair', 'POST', { label })).json()) as { id: string; challenge: string };
    const pair = async (label: string, approve: string[]) => {
      const { id, challenge } = await pending(label);
      await cliRun(['approve', id, ...approve]);
      const redeemed = await request('/remote-auth/redeem', 'POST', { id, challenge });
      expect(redeemed.status).toBe(200);
      const cookies = redeemed.headers.getSetCookie().map((line) => line.split(';')[0]);
      const device = (await redeemed.json()) as { id: string; admin: boolean; local: boolean };
      return {
        cookie: cookies.join('; '),
        session: defined(defined(cookies[0]).split('=')[1]),
        csrf: defined(defined(cookies[1]).split('=')[1]),
        id: device.id,
        device,
      };
    };
    const plain = await pair('Synthetic phone', ['--role', 'read_write']);
    const admin = await pair('Synthetic tablet', ['--role', 'read_only', '--admin']);
    const host = await pair('Synthetic Mac', ['--role', 'read_write', '--admin', '--local']);
    expect([plain.device, admin.device, host.device].map(({ admin: a, local: l }) => [a, l])).toEqual([
      [false, false],
      [true, false],
      [true, true],
    ]);
    granted.plain = plain;
    granted.admin = admin;
    granted.host = host;
    const as = (who: { cookie: string }) => ({ cookie: who.cookie });

    // HS2-85W6BE: the same loopback origin is remote until the session carries the local grant.
    const latency = (who: { cookie: string }) => request('/dev/latency', 'GET', undefined, as(who));
    expect((await latency(plain)).status).toBe(404);
    expect((await latency(admin)).status).toBe(404);
    expect((await latency(host)).status).toBe(200);
    const openByPath = (who: { cookie: string }) => request('/projects/open', 'POST', { root: project }, as(who));
    expect((await openByPath(plain)).status).toBe(404);
    const opened = await openByPath(host);
    expect(opened.status).toBe(201);
    expect(((await opened.json()) as { id: string }).id).toBe(checkoutId);

    // HS2-DXM0YN: device management needs the admin grant; host access needs the local grant.
    expect((await request('/remote-auth/owner', 'GET', undefined, as(plain))).status).toBe(403);
    const listed = await request('/remote-auth/owner', 'GET', undefined, as(admin));
    expect(listed.status).toBe(200);
    const list = (await listed.json()) as {
      revision: number;
      manager: { device_id: string; local: boolean };
      pair_ttl_seconds: number;
    };
    expect(list.manager).toEqual({ device_id: admin.id, local: false });
    expect(list.pair_ttl_seconds).toBe(900);
    const waiting = request(`/remote-auth/owner/changes?after=${String(list.revision)}`, 'GET', undefined, as(admin));
    const target = await pending('Synthetic laptop');
    const woke = (await (await waiting).json()) as { pending: { id: string }[] };
    expect(woke.pending.map((entry) => entry.id)).toContain(target.id);
    // HS2-KTHQE5: an admin may grant host access (local) when approving or updating a device.
    expect(
      (
        await request(
          '/remote-auth/owner/approve',
          'POST',
          { id: target.id, role: 'read_only', local: true },
          as(admin),
        )
      ).status,
    ).toBe(204);
    const localized = await request(`/remote-auth/owner/devices/${plain.id}`, 'PATCH', { local: true }, as(admin));
    expect(localized.status).toBe(200);
    expect(((await localized.json()) as { local: boolean }).local).toBe(true);
    // Later cases use this device as a session without host access, so take the grant back.
    expect((await request(`/remote-auth/owner/devices/${plain.id}`, 'PATCH', { local: false }, as(admin))).status).toBe(
      200,
    );
    const promoted = await request(`/remote-auth/owner/devices/${plain.id}`, 'PATCH', { admin: true }, as(host));
    expect(promoted.status).toBe(200);
    expect(((await promoted.json()) as { admin: boolean }).admin).toBe(true);
    // Headless parity: the CLI rejects a request and changes grants through the same workflow.
    const stranger = await pending('Synthetic stranger');
    await cliRun(['reject', stranger.id]);
    expect((await request('/remote-auth/redeem', 'POST', stranger)).status).toBe(401);
    await cliRun(['update', plain.id, '--admin', 'false']);
    expect((await request('/remote-auth/owner', 'GET', undefined, as(plain))).status).toBe(403);
    const status = JSON.parse((await cliRun(['status'])).stdout) as { devices: { id: string; local: boolean }[] };
    expect(status.devices.find((device) => device.id === host.id)?.local).toBe(true);
  }, 120_000);

  it('HS2-W2BV3V WebKit shows attachment media in the shipped app through a paired remote session', async () => {
    expect(granted.plain).toBeDefined();
    const who = granted.plain;
    const env = { env: { ...process.env, HOTSHEET_HOME: home } };
    const created = await execFileAsync(cli, ['-C', store, 'new', 'Synthetic gallery', '--category', 'task'], env);
    const slug = /[A-Z0-9]+-[A-Z0-9]{6}/.exec(created.stdout)![0];
    const png = Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
      'base64',
    );
    for (const name of ['one.png', 'two.png', 'three.png']) {
      const file = join(workspace, name);
      await writeFile(file, png);
      await execFileAsync(cli, ['-C', store, 'attach', slug, file], env);
    }
    const browser = await webkit.launch({ headless: true });
    try {
      // HS2-NTCH1J: reuse the approved session's cookies. The three-widths case covers pairing in the shipped app.
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await context.addCookies([
        { name: 'hs2_remote_session', value: who.session, url: origin, httpOnly: true, sameSite: 'Strict' },
        { name: 'hs2_remote_csrf', value: who.csrf, url: origin, sameSite: 'Strict' },
      ]);
      const page = await context.newPage();
      const statuses: number[] = [];
      const failures: string[] = [];
      page.on('response', (response) => {
        if (response.url().includes('/attachments/')) statuses.push(response.status());
      });
      page.on('requestfailed', (request) => {
        if (request.url().includes('/attachments/')) failures.push(request.failure()?.errorText ?? 'failed');
      });
      await page.goto(origin);
      await page.getByText('Open a Hot Sheet Project').waitFor({ timeout: 20_000 });
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      await page.getByText('Synthetic gallery').first().dblclick();
      // The reader's own tab: the dialog opens before its tabs render, and the inspector's tab sits behind
      // the modal (HS2-2ZE24K, seen in Linux WebKit).
      await page
        .locator('dialog[data-reader-dialog]')
        .getByRole('tab', { name: /Attachments/ })
        .click();
      // Every gallery image decodes: a broken image reports a zero natural width.
      const decoded = () =>
        page.evaluate(() =>
          [...document.querySelectorAll('img')]
            .filter((img) => img.src.includes('/attachments/'))
            .map((img) => img.complete && img.naturalWidth > 0),
        );
      await expect
        .poll(async () => (await decoded()).filter(Boolean).length, { timeout: 20_000 })
        .toBeGreaterThanOrEqual(3);
      expect((await decoded()).every(Boolean)).toBe(true);
      expect(failures).toEqual([]);
      expect(statuses.length).toBeGreaterThanOrEqual(3);
      expect(statuses.every((status) => status === 200)).toBe(true);
    } finally {
      await browser.close();
    }
  }, 180_000);

  async function checkDevicesSettings({ engine, captureSuffix }: { engine: BrowserType; captureSuffix: string }) {
    expect(granted.host).toBeDefined();
    const browser = await engine.launch({ headless: true });
    const captures = captureDir();
    const capture = (name: string) => join(captures, `hs2-dxm0yn-${name}${captureSuffix}.png`);
    const signedIn = async (who: { session: string; csrf: string }) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await context.addCookies([
        { name: 'hs2_remote_session', value: who.session, url: origin, httpOnly: true, sameSite: 'Strict' },
        { name: 'hs2_remote_csrf', value: who.csrf, url: origin, sameSite: 'Strict' },
      ]);
      return context.newPage();
    };
    const expectDevicesHeading = async (page: Page) => {
      const heading = page.getByRole('heading', { name: 'Devices', exact: true });
      await expect(heading.count()).resolves.toBe(1);
      await expect(page.getByRole('heading', { name: 'Devices', exact: true, level: 1 }).isVisible()).resolves.toBe(
        true,
      );
    };
    try {
      // HS2-85W6BE: the local admin at 127.0.0.1 gets the local open flow and an enabled folder chooser.
      const page = await signedIn(granted.host);
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.getByRole('button', { name: 'Local Project' }).click();
      const browse = page.getByRole('button', { name: 'Browse for Project Folder' });
      await expect(browse.isEnabled()).resolves.toBe(true);
      await page.getByRole('textbox', { name: 'Project Folder' }).fill(project);
      await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      await page.getByLabel('Settings View').click();
      await page.locator('nav[aria-label="Settings categories"] [data-item-id="devices"]').first().click();
      const devices = page.locator('[data-component="remote-devices-settings"]');
      await devices.getByText('Synthetic tablet', { exact: true }).waitFor();
      await expect(devices.getByText('This Device', { exact: true }).count()).resolves.toBe(1);
      await expect(devices.getByText(/A pairing request expires after 15 minutes/).isVisible()).resolves.toBe(true);
      await settled(page);
      await expectDevicesHeading(page);
      await page.screenshot({ path: capture('devices-wide'), fullPage: true });
      // The row's menu holds its commands; Host Access is enabled for a host-trusted caller.
      const tablet = devices.locator('[data-remote-device]').filter({ hasText: 'Synthetic tablet' });
      await tablet.getByRole('button').first().click();
      const hostAccess = tablet.locator('[data-action="toggle-remote-device-host-access"]');
      await hostAccess.waitFor({ state: 'visible' });
      await expect(hostAccess.isDisabled()).resolves.toBe(false);
      await settled(page);
      await page.screenshot({ path: capture('devices-menu-wide'), fullPage: true });
      await page.keyboard.press('Escape');
      await page.setViewportSize({ width: 768, height: 900 });
      await settled(page);
      await expectDevicesHeading(page);
      await page.screenshot({ path: capture('devices-medium'), fullPage: true });
      await page.setViewportSize({ width: 375, height: 812 });
      await settled(page);
      await expectDevicesHeading(page);
      await page.screenshot({ path: capture('devices-narrow'), fullPage: true });
      await page.emulateMedia({ colorScheme: 'dark' });
      await settled(page);
      await page.screenshot({ path: capture('devices-narrow-dark'), fullPage: true });
      await page.emulateMedia({ colorScheme: 'light' });
      await page.setViewportSize({ width: 1280, height: 800 });
      await devices.getByText('Synthetic tablet', { exact: true }).waitFor();
      await settled(page);
      await expectDevicesHeading(page);
      await page.screenshot({ path: capture('devices-wide-again'), fullPage: true });

      // A session without the admin grant sees the category with the reason, not the list.
      const other = await signedIn(granted.plain);
      await other.goto(origin);
      await other.getByRole('button', { name: 'Open Project' }).click();
      // Without the local grant the loopback page keeps the registered-project picker.
      await other.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await other.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      await other.getByLabel('Settings View').click();
      await other.locator('nav[aria-label="Settings categories"] [data-item-id="devices"]').first().click();
      await other.getByText('Administrator access required.').waitFor();
      await settled(other);
      await expectDevicesHeading(other);
      await other.screenshot({ path: capture('admin-required-wide'), fullPage: true });
      await other.setViewportSize({ width: 375, height: 812 });
      await settled(other);
      await expectDevicesHeading(other);
      await other.screenshot({ path: capture('admin-required-narrow'), fullPage: true });
    } finally {
      await browser.close();
    }
  }

  it.each([
    { name: 'Chromium', engine: chromium, captureSuffix: '' },
    { name: 'WebKit', engine: webkit, captureSuffix: '-webkit' },
  ])(
    'HS2-DXM0YN / HS2-W214FK shows Devices under one heading and explains access in $name',
    checkDevicesSettings,
    180_000,
  );

  it('HS2-BZHMEV tells an admin page about a new pairing request live, and a plain session nothing', async () => {
    expect(granted.admin).toBeDefined();
    expect(granted.plain).toBeDefined();
    const bridge = createDevApp();
    const cliRun = (args: string[]) =>
      execFileAsync(cli, ['-C', store, 'remote', 'sessions', ...args], {
        env: { ...process.env, HOTSHEET_HOME: home },
      });
    const request = (path: string, body: unknown) =>
      bridge.request(`${origin}/__hotsheet${path}`, {
        method: 'POST',
        headers: { origin, 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });
    const pair = async (label: string) => {
      const answer = await request('/remote-auth/pair', { label });
      // HS2-NTCH1J: past the host's limit this is a 429; say so instead of waiting out a count that never rises.
      expect(answer.status, 'pairing request within the ten-a-minute limit').toBe(201);
      return (await answer.json()) as { id: string; challenge: string };
    };
    // granted.plain has no admin grant here (the case after this one changes it).
    const reader = granted.plain;

    const browser = await chromium.launch({ headless: true });
    const captures = captureDir();
    const capture = (name: string) => join(captures, `hs2-bzhmev-${name}.png`);
    /** One signed-in page with the project open, recording every change event and device-list read. */
    const openAs = async (who: { session: string; csrf: string }) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await context.addCookies([
        { name: 'hs2_remote_session', value: who.session, url: origin, httpOnly: true, sameSite: 'Strict' },
        { name: 'hs2_remote_csrf', value: who.csrf, url: origin, sameSite: 'Strict' },
      ]);
      const kinds: string[] = [],
        listReads: string[] = [];
      // HS2-2ZE24K: the change stream reaches the host by WebSocket or, after a fallback, by long poll;
      // on the Linux CI runner the plain page had opened no socket when this case looked, so count both.
      let channels = 0;
      // Every page socket (the change stream runs in a worker) reaches the real host through a relay that
      // records the kind of each change event the host sent this session.
      const record = (text: string) => {
        // An event may arrive nested (and escaped) inside a multiplexed envelope.
        for (const match of text.matchAll(/\\?"kind\\?":\\?"([a-z_]+)/g)) kinds.push(defined(match[1]));
      };
      await context.routeWebSocket(/.*/, (socket) => {
        channels += 1;
        const server = socket.connectToServer();
        server.onMessage((message) => {
          if (typeof message === 'string') record(message);
          socket.send(message);
        });
      });
      // A long-poll stream (direct or multiplexed) carries the same events in its answers.
      await context.route(/\/(?:ws|change-mux)\/poll/, async (route) => {
        channels += 1;
        // HS2-QY232J: a long poll on a reused keep-alive socket can meet the host's idle close.
        const response = await proxyFetch(route),
          body = await response.text();
        record(body);
        await route.fulfill({ response, body });
      });
      const page = await context.newPage();
      page.on('response', (response) => {
        if (new URL(response.url()).pathname === '/__hotsheet/remote-auth/owner')
          listReads.push(String(response.status()));
      });
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      return { page, kinds, listReads, channels: () => channels };
    };
    const settingsChoice = (page: Page) => page.locator('[data-segment-value="settings"]');
    /** The Settings choice naming `count` waiting requests, as the admin page shows it. */
    const settingsShowing = (page: Page, count: number) =>
      page
        .locator(
          `[data-segment-value="settings"][aria-label="Settings View${count ? `, ${String(count)} pairing request${count === 1 ? '' : 's'} waiting` : ''}"]`,
        )
        .waitFor({ timeout: 15_000 });
    // Earlier cases may leave requests waiting; the admin page counts those as well.
    const waitingNow = async () =>
      (JSON.parse((await cliRun(['status'])).stdout) as { pending: { approved: boolean }[] }).pending.filter(
        (entry) => !entry.approved,
      ).length;
    try {
      const baseline = await waitingNow();
      const admin = await openAs(granted.admin);
      const plain = await openAs(reader);
      await settingsShowing(admin.page, baseline);

      // A remote browser asks to pair: only the admin page hears of it, re-reads the list, and shows it.
      const visitor = await pair('Synthetic visitor');
      await settingsShowing(admin.page, baseline + 1);
      await admin.page.locator('[data-app-toast]', { hasText: '“Synthetic visitor” asks to pair' }).waitFor();
      expect(admin.kinds).toContain('pairing_requests');
      expect(admin.listReads.every((status) => status === '200')).toBe(true);
      await settled(admin.page);
      await admin.page.screenshot({ path: capture('live-admin-wide'), fullPage: true });

      // Rejected headlessly: the admin page's count drops back live.
      await cliRun(['reject', visitor.id]);
      await settingsShowing(admin.page, baseline);

      // A later grant change reaches every session, so the plain page's channel is past both pairing
      // events by now; it carried neither, and the page never asked for the admin-only list.
      // Rewriting the plain session's role to the value it already has leaves its grants as the next case expects.
      await cliRun(['update', reader.id, '--role', 'read_write']);
      await expect.poll(() => plain.channels(), { timeout: 15_000 }).toBeGreaterThan(0);
      await expect.poll(() => plain.kinds.includes('browser_grants'), { timeout: 15_000 }).toBe(true);
      expect(plain.kinds).not.toContain('pairing_requests');
      expect(plain.listReads).toEqual([]);
      await expect(settingsChoice(plain.page).getAttribute('aria-label')).resolves.toBe('Settings View');
      await expect(plain.page.locator('[data-app-toast]', { hasText: 'asks to pair' }).count()).resolves.toBe(0);
    } finally {
      await browser.close();
    }
  }, 180_000);

  it('HS2-A3TDNH applies grants changed elsewhere to the open page, repeatedly and across a reconnect, without a reload', async () => {
    expect(granted.plain).toBeDefined();
    const who = granted.plain;
    const cliRun = (args: string[]) =>
      execFileAsync(cli, ['-C', store, 'remote', 'sessions', ...args], {
        env: { ...process.env, HOTSHEET_HOME: home },
      });
    const browser = await chromium.launch({ headless: true });
    const captures = captureDir();
    const capture = (name: string) => join(captures, `hs2-a3tdnh-${name}.png`);
    try {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      await context.addCookies([
        { name: 'hs2_remote_session', value: who.session, url: origin, httpOnly: true, sameSite: 'Strict' },
        { name: 'hs2_remote_csrf', value: who.csrf, url: origin, sameSite: 'Strict' },
      ]);
      // Every page socket reaches the real host through a handle the test can drop, to force a reconnect.
      const sockets: WebSocketRoute[] = [];
      let refuseSockets = false;
      await context.routeWebSocket(/.*/, (socket) => {
        if (refuseSockets) {
          void socket.close();
          return;
        }
        socket.connectToServer();
        sockets.push(socket);
      });
      const page = await context.newPage();
      const loads: string[] = [];
      page.on('load', () => loads.push(page.url()));
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });
      await page.getByLabel('Settings View').click();
      await page.locator('nav[aria-label="Settings categories"] [data-item-id="devices"]').first().click();
      const devices = page.locator('[data-component="remote-devices-settings"]');
      const refused = devices.getByText('Administrator access required.');
      const listed = devices.getByText('Synthetic tablet', { exact: true });
      await refused.waitFor();
      expect(sockets.length).toBeGreaterThan(0);

      // The host-only folder flow follows the local grant at the moment the user asks for it.
      const sourceChoice = async (expected: 'local' | 'remote') => {
        await page.getByRole('button', { name: 'Add Project' }).first().click();
        // Remote opens the registered-project dialog instead of the Local or Remote Project choice.
        if (expected === 'local') await page.getByRole('button', { name: 'Local Project' }).waitFor();
        else await page.locator('[data-remote-project-dialog][data-controlled-open="true"]').waitFor();
        await expect(page.getByRole('button', { name: 'Local Project' }).count()).resolves.toBe(
          expected === 'local' ? 1 : 0,
        );
        await page.keyboard.press('Escape');
      };
      await sourceChoice('remote');

      // Granted elsewhere (the headless CLI here), then removed, then granted again: each lands live.
      for (const round of [1, 2]) {
        await cliRun(['update', who.id, '--admin', 'true', '--local', 'true']);
        await listed.waitFor({ timeout: 15_000 });
        await expect(refused.count()).resolves.toBe(0);
        if (round === 1) {
          await settled(page);
          await page.screenshot({ path: capture('granted-wide'), fullPage: true });
        }
        await sourceChoice('local');
        await cliRun(['update', who.id, '--admin', 'false', '--local', 'false']);
        await refused.waitFor({ timeout: 15_000 });
        await expect(listed.count()).resolves.toBe(0);
        if (round === 1) {
          await settled(page);
          await page.screenshot({ path: capture('removed-wide'), fullPage: true });
        }
        await sourceChoice('remote');
      }

      // A grant that changes while the page's change connection is down applies once it reconnects.
      refuseSockets = true;
      for (const socket of sockets.splice(0)) await socket.close();
      await cliRun(['update', who.id, '--admin', 'true']);
      refuseSockets = false;
      await listed.waitFor({ timeout: 30_000 });
      await expect(refused.count()).resolves.toBe(0);
      // None of the grant changes reloaded the page.
      expect(loads).toHaveLength(1);

      // Revoking ends the session itself: since HS2-4B0KSD the page reloads once into the revoked screen,
      // which offers a new pairing, instead of staying on a page whose every request now fails (HS2-NTCH1J).
      await cliRun(['revoke', who.id]);
      const revoked = page.getByText('This browser’s access was revoked');
      await revoked.waitFor({ timeout: 15_000 });
      await expect(page.getByRole('button', { name: 'Request Access' }).count()).resolves.toBe(1);
      await expect(page.getByRole('button', { name: 'Add Project' }).count()).resolves.toBe(0);

      // Wide, medium, narrow, and back: the revoked screen the page reached live lays out like a loaded one.
      for (const [name, width, height] of [
        ['wide', 1280, 800],
        ['medium', 768, 900],
        ['narrow', 375, 812],
        ['wide-again', 1280, 800],
      ] as const) {
        await page.setViewportSize({ width, height });
        await revoked.waitFor();
        await settled(page);
        await page.screenshot({ path: capture(`revoked-${name}`), fullPage: true });
      }
      expect(loads).toHaveLength(2);
    } finally {
      await browser.close();
    }
  }, 180_000);
});
