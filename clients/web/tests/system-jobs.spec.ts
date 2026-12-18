import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { expect, test, type WebSocketRoute } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { JobView } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { remoteProjectId } from '../src/remote-projects/identity';
import { defined } from '../src/test-defined';
import { openMockedProject, ticketListLoaded } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import {
  proxyFetch,
  type RealTicketFixtureContext,
  realTicketServer,
  routeProjectChangeSocket,
} from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);
async function seedSystem(fixture: RealTicketFixtureContext) {
  await seedLocalGitTickets(fixture, [{ status: 'started', count: 1 }]);
  const env = withoutGitRepositoryEnv(fixture.env);
  await execute('git', ['init', '-q', '-b', 'main'], { cwd: fixture.root, env });
  await execute(
    'git',
    [
      '-c',
      'user.name=Synthetic fixture',
      '-c',
      'user.email=fixture@example.invalid',
      'commit',
      '-q',
      '--allow-empty',
      '-m',
      'Synthetic base',
    ],
    { cwd: fixture.root, env },
  );
  await execute(fixture.cli, ['-C', fixture.store, 'coordination', '--project', fixture.root, 'setup'], {
    cwd: fixture.root,
    env,
  });
}

test('HS2-3Y8HQF System columns route Jobs to their hosting server @ci-webkit', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const first = await realTicketServer({
    seed: seedSystem,
  });
  const second = await realTicketServer({
    seed: seedSystem,
  });
  const servers = [first, second];
  try {
    const binding = '01M6FXNGCHPJB35XDTCDS5VSN5';
    const ids = [first.checkoutId, remoteProjectId(binding, second.checkoutId)];
    const keys = ['synthetic-system-local', 'synthetic-system-remote'];
    const jobs = [];
    const remoteSockets: WebSocketRoute[] = [];
    for (const [index, server] of servers.entries()) {
      const job = await server.request<JobView & { producer_token: { owner: string; generation: number } }>(
        `/checkouts/${server.checkoutId}/jobs/report`,
        'POST',
        {
          action: 'start',
          title: 'Synthetic system checks',
          job_key: 'system-checks',
          cancel_hook: [process.execPath, '-e', 'process.exit(0)'],
        },
      );
      jobs.push(job);
      await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
        action: 'step',
        id: job.id,
        producer_token: job.producer_token,
        step: { id: 'checks', label: 'Checks', status: 'active', weight: 1, done: 2, total: 10 },
      });
      const apiPath = `/__hotsheet/project-api/${keys[index]}`;
      await page.route(`**${apiPath}/**`, async (route) => {
        const incoming = new URL(route.request().url());
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length).replace(/\/checkouts\/[^/]+/, `/checkouts/${server.checkoutId}`)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      });
      await routeProjectChangeSocket(
        page,
        server,
        keys[index],
        index ? (socket) => remoteSockets.push(socket) : undefined,
      );
    }
    let opened = 0;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
      const index = opened++;
      const server = defined(servers[index]);
      return route.fulfill({
        status: 201,
        json: {
          id: ids[index],
          root: server.root,
          name: `Synthetic project ${index + 1}`,
          remoteHost: index ? 'Synthetic workstation' : undefined,
          stores: [server.store],
          apiPath: `/__hotsheet/project-api/${keys[index]}`,
        },
      });
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto('/');
    await openMockedProject(page);
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: second.root } }));
    await page.getByRole('button', { name: 'Add Project', exact: true }).click();
    const secondListed = ticketListLoaded(page);
    await page.getByRole('button', { name: 'Local Project', exact: true }).click();
    await secondListed;
    const workersLoaded = page.waitForResponse((response) => response.url().includes('/workers?'), { timeout: 30_000 });
    await page.locator('[data-segment-value="workers"]').first().click();
    expect((await workersLoaded).ok()).toBe(true);
    const local = page.locator('[data-system-column="local"]');
    const remote = page.locator(`[data-system-column="${binding}"]`);
    await expect(local).toContainText('Synthetic system checks');
    await expect(remote).toContainText('Synthetic system checks');
    await expect(page.locator('[data-worker-column]')).toHaveCount(0);
    const workerColumns = page.getByRole('group', { name: 'Project Workers', exact: true });
    const workerStatus = workerColumns.locator('.worker-columns__zero');
    await expect(workerStatus).toHaveText('No workers are registered for this project.');
    await expect(page.locator('[data-worker-coverage-problems]')).toHaveCount(0);
    await expect(page.locator('[data-app-toast]')).toHaveCount(0);
    // HS2-XNTFMT: each host's Jobs are options in their own Jobs listbox; selecting the remote one
    // opens it in the Job Inspector and routes its actions to that host.
    expect(
      await local
        .locator('[data-job-id]')
        .evaluate((element) => element.closest('[role="listbox"]')?.getAttribute('aria-label')),
    ).toBe('Jobs');
    await remote.getByRole('option').click();
    await expect(remote.getByRole('option')).toHaveAttribute('aria-selected', 'true');
    await expect(local.getByRole('option')).toHaveAttribute('aria-selected', 'false');
    const inspector = page.locator(`[data-job-inspector="${defined(jobs[1]).id}"]`);
    await expect(inspector).toBeVisible();
    await second.request(`/checkouts/${second.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: defined(jobs[1]).id,
      producer_token: defined(jobs[1]).producer_token,
      step: 'checks',
      done: 8,
    });
    await second.request(`/checkouts/${second.checkoutId}/jobs/report`, 'POST', {
      action: 'feed',
      id: defined(jobs[1]).id,
      producer_token: defined(jobs[1]).producer_token,
      stream: 'out',
      text: 'Synthetic remote output',
    });
    await expect(remote).toContainText('80%');
    // HS2-JYXWZ1: Output appears once the Job has written a line; it opens on request.
    await inspector.locator('[data-job-output] > summary').click();
    await expect(inspector).toContainText('Synthetic remote output');
    await expect(local).toContainText('20%');
    await expect(local).not.toContainText('Synthetic remote output');
    const priorConnections = remoteSockets.length;
    await remoteSockets.at(-1)!.close();
    await expect.poll(() => remoteSockets.length).toBeGreaterThan(priorConnections);
    await second.request(`/checkouts/${second.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: defined(jobs[1]).id,
      producer_token: defined(jobs[1]).producer_token,
      step: 'checks',
      done: 9,
    });
    await expect(remote).toContainText('90%');
    await expect(inspector).toContainText('Synthetic remote output');

    await page.mouse.move(2, 2);
    let previousWidth = 1440;
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 1000 });
      // Entering the phone layout closes the rail; tapping the Job pushes its inspector (HS2-XNTFMT).
      // Only on entering the phone layout: a narrower phone width keeps the pushed page.
      if (isMobileViewport(width) && !isMobileViewport(previousWidth)) await remote.getByRole('option').click();
      previousWidth = width;
      await expect(page.getByRole('button', { name: 'Cancel Synthetic system checks', exact: true })).toBeVisible();
      await expect(inspector).toBeInViewport();
      // A phone pushes the inspector as a page over the columns; wider layouts keep both.
      if (!isMobileViewport(width)) {
        await remote.scrollIntoViewIfNeeded();
        await expect(workerStatus).toBeInViewport({ ratio: 1 });
      }
      await waitForSettledMotion(page);
      await page.screenshot({
        path: testInfo.outputPath(`system-jobs-${label}-${width}.png`),
        animations: 'disabled',
      });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await workerColumns.screenshot({ path: testInfo.outputPath('system-jobs-dark.png'), animations: 'disabled' });
    await page.getByRole('button', { name: 'Cancel Synthetic system checks', exact: true }).click();
    await expect(remote).toContainText('Cancelled');
    await expect(local).toContainText('Running');
    await page.getByRole('button', { name: 'Dismiss Synthetic system checks', exact: true }).click();
    await expect(inspector).toHaveCount(0);
    await expect(remote).toContainText('No Jobs');
    await expect(local.locator('[data-job-id]')).toHaveCount(1);
    expect(errors).toEqual([]);
  } finally {
    await second.stop(page);
    await first.stop(page);
  }
});
