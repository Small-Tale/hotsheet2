import { createHash } from 'node:crypto';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, type Page, type Route, test } from '@playwright/test';

import { createDevApp } from '../src/dev-server';
import { LAUNCH_SLOW_PHASE_MS } from '../src/launch-screen';
import { proxyFetch } from './proxy-fetch';

/**
 * HS2-7Z84AX (for HS2-EVNG66): a fresh launch in remote browser mode while another process holds the
 * store's writer lock and has not bound yet. The page is the real application; its `/__hotsheet`
 * requests reach a real bridge (`createDevApp`) running here in remote mode with an isolated home, a
 * controllable lock holder, and a server binary that loses the lock, as a launch does while another
 * start is under way.
 */

// The fake server binary is a POSIX shell script.
test.skip(process.platform === 'win32', 'The fake lock-losing server binary is a shell script.');

const launchScreen = (page: Page) => page.locator('[data-launch-screen]');
const launchStatus = (page: Page) => page.locator('[data-launch-status]');
/** A paired browser's session cookie, added as the bridge receives it (WebKit hides cookies from routed requests). */
const SESSION_COOKIE = 'hs2_remote_session=synthetic';

interface SlowStartFixture {
  home: string;
  /** Lines the fake server binary appended, one per launch. */
  launches(): string[];
  /** The lock holder finishes starting: it answers on loopback and writes its instance record. */
  bind(): Promise<void>;
  dispose(): Promise<void>;
}

/** An isolated machine home whose bootstrap store is held by a live process that has not registered. */
function slowStart(): SlowStartFixture {
  const root = mkdtempSync(join(tmpdir(), 'hotsheet-slow-start-'));
  const home = join(root, 'home'),
    store = join(home, 'server-bootstrap.hs2'),
    instances = join(home, 'instances'),
    launchLog = join(root, 'launches.log'),
    binary = join(root, 'lock-losing-server.sh');
  mkdirSync(store, { recursive: true });
  mkdirSync(instances, { recursive: true });
  // An existing bootstrap store: the bridge opens it without running the CLI.
  writeFileSync(join(store, 'hotsheet-store.json'), '{}\n');
  const id = createHash('sha256').update(realpathSync(store)).digest('hex').slice(0, 16);
  // The holder is this live worker process, as the Rust server writes its own pid.
  writeFileSync(join(instances, `${id}.lock`), String(process.pid));
  writeFileSync(
    binary,
    `#!/bin/sh\necho "$$ $*" >> '${launchLog}'\necho "Error: another server (pid ${process.pid}) is already serving this store" >&2\nexit 1\n`,
  );
  chmodSync(binary, 0o755);
  writeFileSync(launchLog, '');
  let server: Server | undefined;
  return {
    home,
    launches: () => readFileSync(launchLog, 'utf8').split('\n').filter(Boolean),
    bind: async () => {
      server = createServer((request, response) => {
        response.setHeader('content-type', 'application/json');
        if (request.url === '/health') {
          response.end(JSON.stringify({ status: 'ok' }));
          return;
        }
        // No paired device: the session check answers as the real server does without a session.
        response.statusCode = 401;
        response.end(JSON.stringify({ error: 'Remote session required.', code: 'session_required' }));
      });
      await new Promise<void>((resolve) => server!.listen(0, '127.0.0.1', resolve));
      const address = server.address();
      if (!address || typeof address === 'string') throw new Error('lock holder has no address');
      writeFileSync(
        join(instances, `${id}.json`),
        JSON.stringify({
          pid: process.pid,
          url: `http://127.0.0.1:${address.port}`,
          secret: 'synthetic-secret',
          store_path: store,
          index_path: join(root, 'index'),
          started_at: new Date().toISOString(),
        }),
      );
    },
    dispose: async () => {
      const listening = server;
      if (listening)
        await new Promise<void>((resolve) => {
          listening.close(() => {
            resolve();
          });
        });
      rmSync(root, { recursive: true, force: true });
    },
  };
}

/** Forward the page's bridge requests, unchanged, to `bridge`; everything else stays with the shared host. */
async function routeBridge(page: Page, bridge: ReturnType<typeof createDevApp>) {
  await page.route('**/__hotsheet/**', async (route: Route) => {
    const request = route.request();
    const headers = Object.fromEntries(
      Object.entries(await request.allHeaders()).filter(([name]) => !name.startsWith(':')),
    );
    headers.cookie = SESSION_COOKIE;
    const body =
      request.method() === 'GET' || request.method() === 'HEAD' ? undefined : (request.postData() ?? undefined);
    let response: Response;
    try {
      response = await bridge.fetch(new Request(request.url(), { method: request.method(), headers, body }));
      await route.fulfill({
        status: response.status,
        headers: Object.fromEntries(response.headers),
        body: Buffer.from(await response.arrayBuffer()),
      });
    } catch {
      // The page went away while the bridge was still waiting.
    }
  });
  // The serving host stamps the browser mode into the document (HS2-7DBJMS); serve it as remote.
  await page.route(
    (url) => url.pathname === '/',
    async (route) => {
      const response = await proxyFetch(route);
      const html = (await response.text()).replace(
        /<meta name="hotsheet-browser-auth" content="local"\s*\/?>/,
        '<meta name="hotsheet-browser-auth" content="remote">',
      );
      await route.fulfill({ response, body: html });
    },
  );
}

const ENVIRONMENT = ['HOTSHEET_HOME', 'HOTSHEET_BROWSER_AUTH_MODE', 'HOTSHEET_SERVER_BIN'] as const;
let saved: Partial<Record<(typeof ENVIRONMENT)[number], string>> = {};
let fixture: SlowStartFixture | undefined;

test.beforeEach(() => {
  saved = Object.fromEntries(ENVIRONMENT.map((name) => [name, process.env[name]]));
});

test.afterEach(async ({ page }) => {
  await page.unrouteAll({ behavior: 'ignoreErrors' });
  await page.close();
  for (const name of ENVIRONMENT) {
    if (saved[name] === undefined) Reflect.deleteProperty(process.env, name);
    else process.env[name] = saved[name];
  }
  await fixture?.dispose();
  fixture = undefined;
});

test('HS2-7Z84AX a slow lock holder shows joining with its waited time, then the start completes', async ({ page }) => {
  fixture = slowStart();
  // The bridge reads its mode, home and server binary from the environment at each call.
  process.env.HOTSHEET_HOME = fixture.home;
  process.env.HOTSHEET_BROWSER_AUTH_MODE = 'remote';
  process.env.HOTSHEET_SERVER_BIN = join(fixture.home, '..', 'lock-losing-server.sh');
  const bridge = createDevApp(true);
  await routeBridge(page, bridge);
  // The session check of a paired browser waits for the machine server, as on the maintainer's host;
  // `routeBridge` sends the session cookie with every request.
  // Page timers run on a controllable clock, so the 10 s slow-phase mark costs no real wait.
  await page.clock.install();
  await page.goto('/');

  // HS2-EVNG66: the screen names the real phase while the session check still waits. Before that fix
  // the start route itself waited on the session check, and the screen stayed on `document`.
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'joining', { timeout: 20_000 });
  await expect(launchStatus(page)).toHaveText('Waiting for another window to start the server…');
  await expect(page.getByRole('progressbar', { name: 'Starting Hot Sheet' })).toHaveAttribute('aria-valuenow', '3');
  await page.clock.fastForward(LAUNCH_SLOW_PHASE_MS);
  await expect(launchStatus(page)).toHaveText(/^Waiting for another window to start the server… (\d+) s$/u);
  const waited = Number(/(\d+) s$/u.exec((await launchStatus(page).textContent()) ?? '')?.[1]);
  expect(waited).toBeGreaterThanOrEqual(LAUNCH_SLOW_PHASE_MS / 1000);
  // Reload belongs to the failure phase only.
  await expect(page.locator('[data-launch-reload]')).toBeHidden();
  await expect(launchScreen(page)).toBeInViewport();
  for (const [step, width] of [1440, 820, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: 900 });
    await expect(launchStatus(page)).toBeInViewport();
    await page.screenshot({ path: `target/visual-captures/hs2-7z84ax-joining-${step}-${width}.png` });
  }

  // The holder finishes starting: the supervision connects, the session check answers, and the pairing
  // screen replaces the launch screen.
  await fixture.bind();
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible({ timeout: 20_000 });
  await expect(launchScreen(page)).toHaveCount(0);
  // Every request during the start joined one supervision: one launch, which lost the lock.
  expect(fixture.launches()).toHaveLength(1);
  // That launch exited because the holder kept the store lock.
  expect(readFileSync(join(fixture.home, 'logs', 'server.log'), 'utf8')).toContain('already serving this store');
});
