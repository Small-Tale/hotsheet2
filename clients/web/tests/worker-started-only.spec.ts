import { execFile, spawnSync } from 'node:child_process';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

type Server = Awaited<ReturnType<typeof realTicketServer>>;
const execute = promisify(execFile);

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'synthetic', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    const response = await proxyFetch(route, {
      url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
      headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
      timeout: 60_000,
    });
    await route.fulfill({ response });
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workers' }).click();
}

test('HS2-D5KXBA removes completed worker cards and counts, fades them out (HS2-PM42ZM), then refills on Started', async ({
  page,
}) => {
  test.setTimeout(180_000);
  let fixtureCli = '';
  let fixtureEnv: NodeJS.ProcessEnv = {};
  const server = await realTicketServer({
    seed: async ({ root, env, cli }) => {
      fixtureCli = cli;
      fixtureEnv = env;
      const initialized = spawnSync('git', ['-C', root, 'init'], {
        env: withoutGitRepositoryEnv(env),
        encoding: 'utf8',
      });
      expect(initialized.status, initialized.stderr).toBe(0);
      const committed = spawnSync(
        'git',
        [
          '-C',
          root,
          '-c',
          'user.name=Fixture',
          '-c',
          'user.email=fixture@example.invalid',
          'commit',
          '--allow-empty',
          '-m',
          'Synthetic checkout',
        ],
        { env: withoutGitRepositoryEnv(env), encoding: 'utf8' },
      );
      expect(committed.status, committed.stderr).toBe(0);
    },
  });
  try {
    const run = (...args: string[]) => {
      const result = spawnSync(fixtureCli, ['-C', server.store, 'coordination', '--project', server.root, ...args], {
        cwd: server.root,
        env: fixtureEnv,
        encoding: 'utf8',
      });
      expect(result.status, `${args.join(' ')}: ${result.stderr}`).toBe(0);
    };
    run('setup');
    run(
      'register',
      '--role',
      'worker',
      '--id',
      'synthetic-worker',
      '--session',
      'one',
      '--route',
      'human',
      '--lease-seconds',
      '3600',
    );
    const ticket = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
      title: 'Synthetic active work',
      category: 'task',
    });
    await server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker: 'synthetic-worker', lease_minutes: 30 });
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1440, height: 844 });
    await openProject(page, server);
    const column = page.locator('[data-worker-column="synthetic-worker"]');
    await expect(column).toBeVisible({ timeout: 30_000 });
    await expect(column.locator('[data-worker-ticket]')).toHaveCount(1, { timeout: 30_000 });
    await expect(column).toContainText('Working on · 1');

    // HS2-PM42ZM: a card completed while the Workers view is visible fades out through the shared
    // ticket motion instead of vanishing; reduced motion removes it directly.
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.evaluate(() => {
      // eslint-disable-next-line @typescript-eslint/unbound-method -- Records the real animate call to wrap it (HS2-PM42ZM).
      const original = Element.prototype.animate;
      const records: Array<{ ghost: string; slug: string; fades: boolean }> = [];
      (window as typeof window & { __workerMotion?: typeof records }).__workerMotion = records;
      Element.prototype.animate = function (keyframes, options) {
        const animation = original.call(this, keyframes, options),
          element = this as HTMLElement;
        if (element.dataset.ticketMotionGhost)
          records.push({
            ghost: element.dataset.ticketMotionGhost,
            slug: element.dataset.ticketMotionSlug ?? '',
            fades: (animation.effect as KeyframeEffect).getKeyframes().some((frame) => Number(frame.opacity) === 0),
          });
        return animation;
      };
    });
    const motion = () =>
      page.evaluate(
        () =>
          (window as typeof window & { __workerMotion?: Array<{ ghost: string; slug: string; fades: boolean }> })
            .__workerMotion ?? [],
      );
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { status: 'completed' });
    await expect(column.locator('[data-worker-ticket]')).toHaveCount(0, { timeout: 30_000 });
    await expect.poll(motion).toContainEqual({ ghost: 'outgoing', slug: ticket.slug, fades: true });
    await expect(page.locator('[data-ticket-motion-ghost]')).toHaveCount(0);
    await expect(column).toContainText('No assigned or planned tickets');
    await expect(column).not.toContainText('Working on · 1');

    await server.request(`/tickets/${ticket.id}`, 'PATCH', { status: 'started' });
    await server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker: 'synthetic-worker', lease_minutes: 30 });
    await expect(column.locator('[data-worker-ticket]')).toHaveCount(1, { timeout: 30_000 });
    await expect(column).toContainText('Working on · 1');

    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.evaluate(() => {
      (window as typeof window & { __workerMotion?: unknown[] }).__workerMotion?.splice(0);
    });
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { status: 'completed' });
    await expect(column.locator('[data-worker-ticket]')).toHaveCount(0, { timeout: 30_000 });
    expect(await motion()).toEqual([]);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      for (const [name, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['phone', 390],
        ['returned-wide', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await column.scrollIntoViewIfNeeded();
        await expect(column).toBeInViewport();
        await expect(column).toContainText('No assigned or planned tickets');
        await page.screenshot({
          path: test.info().outputPath(`hs2-d5kxba-${scheme}-${name}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await page.goto('about:blank').catch(() => undefined);
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-59B0Z3 keeps a stopped worker’s closed handoff visible until it reaches the default branch', async ({
  page,
}) => {
  test.setTimeout(150_000);
  const parkedWorker = 'synthetic-parked-worker',
    idleWorker = 'synthetic-idle-worker',
    stoppedWorker = 'synthetic-stopped-worker';
  let base = '';
  const server = await realTicketServer({
    seed: async ({ root, env }) => {
      const git = (...args: string[]) => execute('git', args, { cwd: root, env: withoutGitRepositoryEnv(env) });
      await git('init', '-q', '-b', 'trunk');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      base = (await git('rev-parse', 'HEAD')).stdout.trim();
      await git('update-ref', 'refs/remotes/origin/trunk', base);
      await git('symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/trunk');
    },
  });
  const env = withoutGitRepositoryEnv(server.env);
  const cli = (...args: string[]) => execute(server.cli, ['-C', server.store, ...args], { cwd: server.root, env });
  const pool = (...args: string[]) => cli('coordination', '--project', server.root, ...args);
  const git = (...args: string[]) => execute('git', args, { cwd: server.root, env });
  try {
    await pool('setup');
    for (const [role, id, session] of [
      ['integrator', 'synthetic-integrator', 'integrator-session'],
      ['worker', parkedWorker, 'parked-session'],
      ['worker', idleWorker, 'idle-session'],
      ['worker', stoppedWorker, 'stopped-session'],
    ]) {
      await pool(
        'register',
        '--role',
        role,
        '--id',
        id,
        '--session',
        session,
        '--route',
        'human',
        '--lease-seconds',
        '300',
      );
    }
    const ticket = await server.request<{ id: string; slug: string; connection_id: string }>('/tickets', 'POST', {
      title: 'Synthetic parked handoff',
      category: 'task',
      up_next: true,
    });
    await pool(
      'assign',
      '--id',
      'synthetic-integrator',
      '--session',
      'integrator-session',
      '--worker',
      parkedWorker,
      '--worker-session',
      'parked-session',
      '--operation',
      'parked-operation',
      '--connection',
      ticket.connection_id,
      '--native-id',
      ticket.id,
      '--slug',
      ticket.slug,
      '--base',
      base,
    );
    await cli('claim', ticket.slug, '--worker', parkedWorker, '--eta', '5m');
    const handoff = ['--id', parkedWorker, '--session', 'parked-session', '--assignment', 'parked-operation'];
    await pool('worker', ...handoff, '--phase', 'accepted');
    await git('switch', '-c', 'synthetic-worker-branch');
    await git('commit', '-q', '--allow-empty', '-m', 'Synthetic handoff');
    const source = (await git('rev-parse', 'HEAD')).stdout.trim();
    await git('update-ref', `refs/remotes/origin/merge-pending/${ticket.slug}`, source);
    await cli('edit', ticket.slug, '--note', `## Integration handoff\n\nSynthetic code witness: ${source}`);
    await cli('release', ticket.slug, '--worker', parkedWorker);
    await pool('worker', ...handoff, '--phase', 'handoff', '--commit', source);
    await pool('leave', '--role', 'worker', '--id', parkedWorker, '--session', 'parked-session');
    await pool('leave', '--role', 'worker', '--id', stoppedWorker, '--session', 'stopped-session');
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { status: 'completed' });
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server);
    const parked = page.locator(`[data-worker-column="${parkedWorker}"]`);
    const idle = page.locator(`[data-worker-column="${idleWorker}"]`);
    const row = parked.locator(`[data-worker-ticket="${ticket.connection_id}:${ticket.id}"]`);
    await expect(parked).toContainText('Disconnected');
    await expect(parked).toContainText('Unresolved · 1');
    await expect(row).toContainText('Synthetic parked handoff');
    await expect(idle).toBeAttached();
    await expect(page.locator(`[data-worker-column="${stoppedWorker}"]`)).toHaveCount(0);
    for (const [name, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['phone', 390],
      ['returned-wide', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await parked.scrollIntoViewIfNeeded();
      await waitForSettledMotion(page);
      await expect(row).toBeInViewport();
      await page.screenshot({ path: test.info().outputPath(`hs2-59b0z3-${name}.png`), animations: 'disabled' });
    }
    await row.getByText('Synthetic parked handoff', { exact: true }).click();
    const inspector = page.locator('[data-component="ticket-inspector-header"]');
    await expect(inspector).toHaveAttribute('data-ticket-slug', ticket.slug);
    await expect(inspector.getByRole('heading', { name: 'Synthetic parked handoff' })).toBeVisible();
    const identity = await idle.elementHandle();
    const parkedIdentity = await parked.elementHandle();
    await page.setViewportSize({ width: 1024, height: 900 });
    await parked.scrollIntoViewIfNeeded();
    await waitForSettledMotion(page);
    const track = page.locator('[data-key="workers:column-track"]');
    const offset = () => track.evaluate((node) => node.scrollLeft);
    const beforeReconnect = await offset();
    expect(beforeReconnect).toBeGreaterThan(0);
    await pool(
      'register',
      '--role',
      'worker',
      '--id',
      parkedWorker,
      '--session',
      'reconnected-session',
      '--route',
      'human',
      '--lease-seconds',
      '300',
    );
    await expect(parked).toContainText('Lease until', { timeout: 30_000 });
    await expect(row).toBeInViewport();
    expect(await offset()).toBeCloseTo(beforeReconnect, 0);
    expect(await parkedIdentity.evaluate((node) => node.isConnected)).toBe(true);
    await expect(inspector).toHaveAttribute('data-ticket-slug', ticket.slug);
    await pool('leave', '--role', 'worker', '--id', parkedWorker, '--session', 'reconnected-session');
    await expect(parked).toContainText('Disconnected', { timeout: 30_000 });
    expect(await offset()).toBeCloseTo(beforeReconnect, 0);
    await parkedIdentity.dispose();
    const continuation = page.waitForRequest(
      (request) => {
        const url = new URL(request.url());
        return url.pathname.endsWith('/workers') && url.searchParams.has('after');
      },
      { timeout: 40_000 },
    );
    await continuation;
    await git('update-ref', 'refs/remotes/origin/trunk', source);
    await expect(parked).toHaveCount(0, { timeout: 20_000 });
    await expect(inspector).toHaveAttribute('data-ticket-slug', ticket.slug);
    expect(await identity.evaluate((node) => node.isConnected)).toBe(true);
    await identity.dispose();
  } finally {
    await page.goto('about:blank').catch(() => undefined);
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
