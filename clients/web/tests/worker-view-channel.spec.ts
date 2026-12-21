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

/** Pipe the real checkout API and record only the worker transport requests. */
async function openWorkerTransport(page: Page, server: Server) {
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
  return { workerReads, channelPolls, tickets };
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
    const { workerReads, channelPolls, tickets } = await openWorkerTransport(page, server);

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

test('HS2-JXQJKR the Workers view shows starvation at the fairness deadline and clears it after a matching registration', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({
    features: 'all',
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = {
        ...withoutGitRepositoryEnv(env),
        HOTSHEET_WORKER_ID: undefined,
        HOTSHEET_ACTOR_ID: undefined,
        HOTSHEET_ACTOR_ROLE: undefined,
      };
      const git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv });
      const hs = (...args: string[]) => execute(cli, ['-C', store, ...args], { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      await hs('coordination', '--project', root, 'setup');
      await hs('settings', 'set', 'coordination.starvation_delay_seconds', '4', '--scope', 'shared');
    },
  });
  const hs = async (...args: string[]) =>
    (
      await execute(server.cli, ['-C', server.store, ...args], {
        cwd: server.root,
        env: {
          ...withoutGitRepositoryEnv(server.env),
          HOTSHEET_WORKER_ID: undefined,
          HOTSHEET_ACTOR_ID: undefined,
          HOTSHEET_ACTOR_ROLE: undefined,
        },
        timeout: 45_000,
      })
    ).stdout;
  const pool = (...args: string[]) => hs('coordination', '--project', server.root, ...args);
  const identity = (role: 'integrator' | 'worker') => [
    '--role',
    role,
    '--id',
    `starvation-${role}`,
    '--session',
    `${role}-generation`,
    '--route',
    'human',
    '--lease-seconds',
    '3600',
    '--all-participants-upgraded',
  ];
  type StarvingSnapshot = {
    cursor: string;
    starving_tickets?: Array<{ slug: string; unmatched_since: number; age_seconds: number }>;
  };
  const authority = async (after?: string): Promise<StarvingSnapshot> =>
    JSON.parse(await pool('next', ...identity('integrator'), ...(after ? ['--after', after] : [])));
  const strict = () => pool('register', ...identity('worker'), '--only', 'tag:glance');
  // Events may wake `next` before the fairness deadline. Feed each returned cursor back in.
  const waitForStarvation = async (initial: StarvingSnapshot) => {
    let state = initial;
    const deadline = Date.now() + 30_000;
    while (!state.starving_tickets?.length && Date.now() < deadline) state = await authority(state.cursor);
    expect(state.starving_tickets?.length).toBeGreaterThan(0);
    return state.starving_tickets!;
  };
  try {
    await pool('register', ...identity('integrator'));
    await strict();
    const { workerReads, channelPolls, tickets } = await openWorkerTransport(page, server);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();
    await expect(page.locator('[data-worker-column="starvation-worker"]')).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => tickets.opened()).toBeGreaterThan(0);
    const banner = page.locator('[data-worker-starvation]');
    await expect(banner).toHaveCount(0);
    const slugs: string[] = [];
    for (const title of ['Synthetic high priority defect', 'Another synthetic ready defect']) {
      const created = await hs('new', '--title', title, '--category', 'bug', '--priority', 'high');
      const slug = /Created (\S+)/.exec(created)?.[1];
      if (!slug) throw new Error('No synthetic ticket slug');
      await hs('edit', slug, '--up-next');
      slugs.push(slug);
    }
    const before = await authority();
    expect(before.starving_tickets ?? []).toEqual([]);
    await expect(banner).toHaveCount(0);
    const starving = await waitForStarvation(before);
    expect(starving.map((ticket) => ticket.slug).sort()).toEqual([...slugs].sort());
    expect(starving.every((ticket) => ticket.age_seconds >= 4)).toBe(true);
    await expect(banner).toBeVisible({ timeout: 30_000 });
    await expect(banner).toContainText('Starving Tickets');
    for (const slug of slugs) await expect(banner).toContainText(`${slug} unmatched for`);
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['phone', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await expect(banner).toBeVisible();
        const box = await banner.boundingBox();
        expect(box).not.toBeNull();
        expect(box!.x).toBeGreaterThanOrEqual(0);
        expect(box!.x + box!.width).toBeLessThanOrEqual(width + 1);
        await page.screenshot({ path: test.info().outputPath(`starvation-${colorScheme}-${label}.png`) });
      }
    }
    // Admission changes the current truth. The same worker can take these tickets with no timeout override.
    await pool('register', ...identity('worker'), '--clear-preferences');
    expect((await authority()).starving_tickets ?? []).toEqual([]);
    await expect(banner).toHaveCount(0, { timeout: 30_000 });
    // A second exclusion episode starts at zero and is replayed after a real channel reconnect.
    const opened = tickets.opened();
    tickets.drop();
    await expect.poll(() => tickets.opened(), { timeout: 30_000 }).toBeGreaterThan(opened);
    await strict();
    const restarted = await authority();
    expect(restarted.starving_tickets ?? []).toEqual([]);
    const second = await waitForStarvation(restarted);
    expect(second.map((ticket) => ticket.slug).sort()).toEqual([...slugs].sort());
    expect(second.every((ticket) => ticket.unmatched_since > starving[0]!.unmatched_since)).toBe(true);
    await expect(banner).toBeVisible({ timeout: 30_000 });
    expect(workerReads).toHaveLength(1);
    expect(workerReads.every((url) => !url.searchParams.has('after') && url.searchParams.get('wait_ms') === '0')).toBe(
      true,
    );
    expect(channelPolls).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
