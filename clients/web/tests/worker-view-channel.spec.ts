import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';
import type { WebSocket } from 'ws';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

const execute = promisify(execFile);
type Server = Awaited<ReturnType<typeof realTicketServer>>;

/**
 * HS2-RK9DY5: the Workers view follows each linked Git source's worker view on the project's `tickets`
 * channel, not the `checkoutWorkers` cursor long poll. One real server; every change is a real worker
 * registration through the CLI. The tickets socket is piped to the server the way the web host bridge
 * pipes it: with the machine credential and the project's own checkout. Synthetic ids only.
 */

/** Pipe the project's tickets channel to the real server, as the bridge does; `drop` ends every open socket. */
async function routeTicketsChannel(page: Page, apiPath: string, server: Server) {
  const open = new Set<WebSocket>();
  let opened = 0;
  const target = new URL('/rt/tickets/ws', server.url);
  target.protocol = 'ws:';
  target.searchParams.set('secret', server.secret);
  target.searchParams.set('checkout', server.checkoutId);
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/tickets/ws`,
    (route) => {
      const upstream = openUpstreamSocket(route, target);
      if (!upstream) return;
      opened += 1;
      open.add(upstream);
      const pending: Array<string | Buffer> = [];
      route.onMessage((message) => {
        if (upstream.readyState === upstream.OPEN) upstream.send(message);
        else pending.push(message);
      });
      upstream.on('open', () => {
        for (const message of pending.splice(0)) upstream.send(message);
      });
      upstream.on('message', (data: Buffer, binary) => {
        if (upstream.readyState === upstream.OPEN) route.send(binary ? data : data.toString('utf8'));
      });
      upstream.on('close', () => open.delete(upstream));
    },
  );
  return {
    opened: () => opened,
    drop() {
      for (const socket of open) socket.close();
    },
  };
}

test('HS2-RK9DY5 the Workers view follows worker views on the tickets channel without a long poll, across a reconnect', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({
    // The Workers view is a default-off experimental area (HS2-06BG7M); this spec turns it on.
    features: 'all',
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env);
      const git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      const pool = (...args: string[]) =>
        execute(cli, ['-C', store, 'coordination', '--project', root, ...args], { cwd: root, env: cleanEnv });
      await pool('setup');
      await pool(
        'register',
        '--role',
        'integrator',
        '--id',
        'synthetic-integrator',
        '--session',
        'i1',
        '--route',
        'human',
        '--lease-seconds',
        '3600',
      );
    },
  });
  const register = (id: string) =>
    execute(
      server.cli,
      [
        '-C',
        server.store,
        'coordination',
        '--project',
        server.root,
        'register',
        '--role',
        'worker',
        '--id',
        id,
        '--session',
        `${id}-s`,
        '--route',
        'human',
        '--lease-seconds',
        '3600',
      ],
      { cwd: server.root, env: withoutGitRepositoryEnv(server.env) },
    );
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
      workersPath = `/checkouts/${server.checkoutId}/workers`;
    const workerReads: URL[] = [];
    const channelPolls: string[] = [];
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Workers', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const path = incoming.pathname.slice(apiPath.length);
      if (path === workersPath) workerReads.push(incoming);
      if (path === '/rt/tickets/poll') channelPolls.push(incoming.search);
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    const tickets = await routeTicketsChannel(page, apiPath, server);

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();
    await expect(page.locator('[data-worker-column="synthetic-integrator"]')).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => tickets.opened()).toBeGreaterThan(0);

    // A registration on the server reaches the view through the channel.
    await register('synthetic-pushed-worker');
    await expect(page.locator('[data-worker-column="synthetic-pushed-worker"]')).toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: test.info().outputPath('workers-channel-pushed-wide.png') });

    // The socket drops; the channel reconnects and the next registration still arrives without a long poll.
    const before = tickets.opened();
    tickets.drop();
    await expect.poll(() => tickets.opened(), { timeout: 30_000 }).toBeGreaterThan(before);
    await register('synthetic-reconnected-worker');
    await expect(page.locator('[data-worker-column="synthetic-reconnected-worker"]')).toBeVisible({
      timeout: 30_000,
    });

    // Across the whole run, idle gaps and the reconnect included: only cursorless opening reads went over
    // HTTP, never a `checkoutWorkers` cursor long poll, and the channel never fell back to its own long poll.
    // One linked source: exactly its one opening read, so every later view arrived on the channel.
    expect(workerReads).toHaveLength(1);
    expect(workerReads.filter((url) => url.searchParams.has('after')).map((url) => url.search)).toEqual([]);
    expect(workerReads.every((url) => url.searchParams.get('wait_ms') === '0')).toBe(true);
    expect(channelPolls).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
