import { execFile } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';
import type { WebSocket } from 'ws';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { FullTicket, MilestoneWrite, SettingProvenance } from '../src/api';
import { WORK_FOCUS_KEY } from '../src/features/milestone-work-focus';
import { parseWorkerView } from '../src/worker-view-model';
import { openMockedProject } from './open-mocked-project';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { resizeToLayout } from './viewport-layout';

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
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/tickets/ws`,
    (route) => {
      const target = new URL('/rt/tickets/ws', server.url);
      target.protocol = 'ws:';
      target.searchParams.set('secret', server.secret);
      target.searchParams.set('checkout', server.checkoutId);
      // HS2-6HP49D: like the bridge, a tab's client id selects the checkout scope, which also
      // carries the checkout's change events (milestones_changed and the shared settings it covers).
      const clients = new URL(route.url()).searchParams.getAll('client');
      if (clients.length === 1) {
        target.searchParams.set('scope', 'checkout');
        target.searchParams.set('client', clients[0]!);
      }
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

/** HS2-6HP49D: the actual setting and existing source cursor drive one scope across settings, the
 * worker plan, HTTP admission and replay. No AI process/model is needed to exercise claim admission. */
test('HS2-6HP49D shared milestone work focus applies atomically and updates Workers through real events', async ({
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
      await execute('git', ['init', '-q', '-b', 'main'], { cwd: root, env: cleanEnv });
      await execute('git', ['commit', '-q', '--allow-empty', '-m', 'Synthetic base'], { cwd: root, env: cleanEnv });
      await execute(cli, ['-C', store, 'coordination', '--project', root, 'setup'], { cwd: root, env: cleanEnv });
    },
  });
  const checkout = `/checkouts/${server.checkoutId}`;
  const settings = `${checkout}/settings/${WORK_FOCUS_KEY}`;
  const readFocus = async () =>
    (await server.request<{ settings: SettingProvenance[] }>(`${checkout}/settings?keys=${WORK_FOCUS_KEY}`)).settings[0]
      ?.layers.shared;
  const externalFocus = (ids: string[]) => server.request(settings, 'PUT', { scope: 'shared', value: ids });
  const pool = (...args: string[]) =>
    execute(server.cli, ['-C', server.store, 'coordination', '--project', server.root, ...args], {
      cwd: server.root,
      env: {
        ...withoutGitRepositoryEnv(server.env),
        HOTSHEET_WORKER_ID: undefined,
        HOTSHEET_ACTOR_ID: undefined,
        HOTSHEET_ACTOR_ROLE: undefined,
      },
      timeout: 45_000,
    });
  const register = (role: 'integrator' | 'worker') =>
    pool(
      'register',
      '--role',
      role,
      '--id',
      `focus-${role}`,
      '--session',
      `${role}-generation`,
      '--route',
      'human',
      '--lease-seconds',
      '3600',
      '--all-participants-upgraded',
    );
  const seedMilestone = async (title: string) =>
    (await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', { title })).milestone;
  const seedTicket = (title: string, milestone?: string) =>
    server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, milestone, up_next: true });
  try {
    const beta = await seedMilestone('Public Beta');
    const future = await seedMilestone('Future Release');
    const soonClosed = await seedMilestone('Temporary Milestone');
    const inside = await seedTicket('Finish beta', beta.id);
    const outside = await seedTicket('Future release work', future.id);
    // The Workers view lists only Started tickets (HS2-D5KXBA), so the planned outside ticket is
    // Started, unclaimed, for its readable plan reason to render.
    await server.request(`${checkout}/tickets/${outside.id}`, 'PATCH', { status: 'started' });
    await seedTicket('Unassigned work');
    await server.request(`${checkout}/milestone-settings/${future.id}/pin`, 'PUT', { pinned: true });
    await register('integrator');
    await register('worker');
    const planFile = join(server.root, 'synthetic-plan.json');
    await writeFile(
      planFile,
      JSON.stringify([
        {
          operation: 'focus-plan',
          worker: 'focus-worker',
          generation: 'worker-generation',
          ticket: { connection_id: outside.connection_id, native_id: outside.id },
          slug: outside.slug,
          scope: [],
        },
      ]),
    );
    await pool(
      'plan-replace',
      '--id',
      'focus-integrator',
      '--session',
      'integrator-generation',
      '--expected-revision',
      '0',
      '--entries-file',
      planFile,
      '--all-participants-upgraded',
    );
    const { workerReads, channelPolls, tickets } = await openWorkerTransport(page, server);
    const writes: unknown[] = [];
    page.on('request', (request) => {
      if (request.method() === 'PUT' && new URL(request.url()).pathname.endsWith(settings))
        writes.push(request.postDataJSON());
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const openSettings = async () => {
      const navigation = page.getByRole('navigation', { name: 'Project Settings' });
      if (!(await navigation.isVisible())) await page.getByLabel('Settings View').click();
      await navigation.getByRole('button', { name: 'Milestones', exact: true }).click();
      await expect(page.getByRole('region', { name: 'Milestones Settings' })).toBeVisible();
    };
    const region = page.getByRole('region', { name: 'Milestones Settings' });
    const focus = region.locator('[data-milestone-work-focus]');
    const picker = focus.getByRole('combobox', { name: 'Focused Milestones', exact: true });
    const select = focus.locator('kui-select[name="milestone-work-focus"]');
    const selected = () =>
      select.evaluate((element) => (element as HTMLElement & { value: string[] }).value.slice().sort());
    const apply = focus.getByRole('button', { name: 'Apply Focus', exact: true });
    const choose = async (...titles: string[]) => {
      await picker.click();
      for (const title of titles) await page.getByRole('option', { name: title, exact: true }).click();
      await page.keyboard.press('Escape');
    };
    const capture = async (label: string, locator: import('@playwright/test').Locator) => {
      for (const scheme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme: scheme });
        for (const [step, width] of [1440, 900, 390, 1440].entries()) {
          await resizeToLayout(page, { width, height: 900 });
          await locator.scrollIntoViewIfNeeded();
          await expect(locator).toBeInViewport();
          await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
          await page.screenshot({
            path: test.info().outputPath(`work-focus-${label}-${scheme}-${step}-${width}.png`),
            animations: 'disabled',
          });
        }
      }
      await page.emulateMedia({ colorScheme: 'light' });
    };
    await openSettings();
    await expect(picker).toBeEnabled();
    await expect.poll(selected).toEqual([]);
    await choose(beta.title, future.title);
    await expect.poll(selected).toEqual([beta.id, future.id].sort());
    expect(await readFocus()).toBeNull();
    expect(writes).toEqual([]);
    await apply.click();
    await expect.poll(readFocus).toEqual([beta.id, future.id].sort());
    expect(writes).toEqual([{ scope: 'shared', value: [beta.id, future.id].sort() }]);
    await expect(apply).toBeDisabled();
    await capture('settings', focus);
    // Another viewer's real shared settings write reaches the open settings control.
    await externalFocus([beta.id]);
    await expect.poll(selected).toEqual([beta.id]);
    // Switching the sole milestone can momentarily leave no draft choice, but never changes the applied scope.
    await picker.click();
    await page.getByRole('option', { name: beta.title, exact: true }).click();
    await expect.poll(selected).toEqual([]);
    expect(await readFocus()).toEqual([beta.id]);
    await page.getByRole('option', { name: future.title, exact: true }).click();
    await page.keyboard.press('Escape');
    expect(await readFocus()).toEqual([beta.id]);
    await focus.getByRole('button', { name: 'Discard Changes', exact: true }).click();
    await expect.poll(selected).toEqual([beta.id]);
    expect(writes).toHaveLength(1);
    await expect(region.getByRole('button', { name: `Pin ${future.title}`, exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    );

    await page.locator('[data-segment-value="workers"]').first().click();
    const banner = page.locator('[data-worker-work-focus]');
    await expect(banner).toContainText('Public Beta');
    await expect(banner).toContainText('2 Up Next tickets are outside focus');
    const confirmedView = parseWorkerView(await server.request(`${checkout}/workers?wait_ms=0`));
    expect(confirmedView.focused_milestones).toEqual([beta.id]);
    expect(confirmedView.excluded_queue_count).toBe(2);
    await expect(page.getByText(/Cannot dispatch:.*ticket is outside the project’s focused milestones/u)).toBeVisible();
    await capture('workers', banner);
    const readsBeforeChange = workerReads.length;
    await externalFocus([beta.id, future.id].sort());
    await expect(banner).toContainText('Future Release');
    await expect(banner).toContainText('1 Up Next ticket is outside focus');
    expect(workerReads).toHaveLength(readsBeforeChange);
    expect(channelPolls).toEqual([]);
    // A disconnected latest-value channel catches up to the new shared scope on reconnect.
    const opened = tickets.opened();
    tickets.drop();
    await externalFocus([beta.id]);
    await expect.poll(() => tickets.opened()).toBeGreaterThan(opened);
    await expect(banner).toContainText('2 Up Next tickets are outside focus');
    await expect(page.getByText(/Cannot dispatch:.*ticket is outside the project’s focused milestones/u)).toBeVisible();
    await expect(
      server.request(`${checkout}/tickets/${outside.id}/claim`, 'POST', {
        worker: 'focus-refused',
        actor: { role: 'ai', id: 'focus-refused' },
      }),
    ).rejects.toThrow(/409.*outside focused milestones/u);
    const claimed = await server.request<FullTicket>(`${checkout}/tickets/${inside.id}/claim`, 'POST', {
      worker: 'focus-included',
      actor: { role: 'ai', id: 'focus-included' },
    });
    expect(claimed.claimed_by).toBe('focus-included');
    await server.request(`${checkout}/tickets/${inside.id}/release`, 'POST', { worker: 'focus-included' });

    await openSettings();
    await expect.poll(selected).toEqual([beta.id]);
    await externalFocus([soonClosed.id]);
    await expect.poll(selected).toEqual([soonClosed.id]);
    await server.request(`${checkout}/milestones/${soonClosed.id}/close`, 'POST', { reason: 'completed' });
    await expect(focus).toContainText('AI Work Focus Needs Attention');
    await expect(focus).toContainText(`Unavailable milestones: ${soonClosed.title}`);
    // The retained closed milestone stays the chosen value in the closed control, never Unrestricted.
    await expect(picker).toContainText(`${soonClosed.title} (unavailable)`);
    expect(await readFocus()).toEqual([soonClosed.id]);
    await resizeToLayout(page, { width: 390, height: 900 });
    await focus.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('work-focus-invalid-390.png'), animations: 'disabled' });
    await resizeToLayout(page, { width: 1440, height: 900 });
    await focus.getByRole('button', { name: 'Repair Selection', exact: true }).click();
    await expect.poll(selected).toEqual([]);
    expect(await readFocus()).toEqual([soonClosed.id]);
    await apply.click();
    await expect.poll(readFocus).toEqual([]);
    await expect(apply).toBeDisabled();
    await expect(focus).not.toContainText('AI Work Focus Needs Attention');
    await page.reload();
    await openSettings();
    await expect(picker).toBeEnabled();
    await expect.poll(selected).toEqual([]);
    await expect(region.getByRole('button', { name: `Pin ${future.title}`, exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await page.locator('[data-segment-value="workers"]').first().click();
    await expect(page.locator('[data-worker-column="focus-integrator"]')).toBeVisible();
    await expect(banner).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});
