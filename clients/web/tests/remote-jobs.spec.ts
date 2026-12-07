import { expect, test } from '@playwright/test';

import type { JobView } from '../src/api';
import { remoteCheckoutPath, remoteProjectId } from '../src/remote-projects/identity';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-DYQ20F: a remote tab's Jobs read refused every request with "This tab belongs to a different
// remote project." because it named the remote host's native checkout id. This route applies the
// real bridge's path translation, so a request naming anything but the tab's own id is refused.
test('HS2-DYQ20F loads a remote project tab Jobs in Started and recovers a failed read @ci-webkit', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 2 }]).then(() => undefined),
  });
  try {
    const projectId = remoteProjectId('01M6FXNGCHPJB35XDTCDS5VSN5', server.checkoutId);
    const key = 'synthetic-remote-jobs';
    const apiPath = `/__hotsheet/project-api/${key}`;
    const job = await server.request<JobView & { producer_token: { owner: string; generation: number } }>(
      `/checkouts/${server.checkoutId}/jobs/report`,
      'POST',
      { action: 'start', title: 'Synthetic remote checks', job_key: 'remote-checks' },
    );
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'step',
      id: job.id,
      producer_token: job.producer_token,
      step: { id: 'checks', label: 'Checks', status: 'active', weight: 1, done: 3, total: 10 },
    });
    const refused: string[] = [];
    let failJobsReads = false;
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      let path = incoming.pathname.slice(apiPath.length);
      if (path.startsWith('/checkouts/')) {
        const translated = remoteCheckoutPath(path, incoming.search.slice(1), projectId, server.checkoutId);
        if (!translated) {
          refused.push(path);
          return route.fulfill({ status: 403, json: { error: 'This tab belongs to a different remote project.' } });
        }
        if (failJobsReads && translated.endsWith('/jobs'))
          return route.fulfill({
            status: 503,
            json: { error: 'Remote server is unavailable or its approval changed.' },
          });
        path = translated;
      } else path += incoming.search;
      const response = await proxyFetch(route, {
        url: `${server.url}${path}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    });
    await routeProjectChangeSocket(page, server, key);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: projectId,
          root: server.root,
          name: 'Synthetic remote project',
          remoteHost: 'Synthetic workstation',
          stores: [server.store],
          apiPath,
        },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const started = page.locator('[data-column-id="started"]');
    const summary = started.locator(`[data-job-id="${job.id}"]`);
    await expect(summary).toContainText('Synthetic remote checks');
    await expect(summary).toContainText('Running');
    await expect(summary).toContainText('30%');
    await expect(started.locator('[data-jobs-error]')).toHaveCount(0);
    await expect(started).not.toContainText('different remote project');

    // A change on the remote host reaches the tab through its native change stream.
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: job.id,
      producer_token: job.producer_token,
      step: 'checks',
      done: 7,
    });
    await expect(summary).toContainText('70%');

    await page.mouse.move(2, 2);
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await started.evaluate((element) => {
        element.scrollIntoView({ behavior: 'instant', block: 'nearest', inline: 'start' });
      });
      await expect(summary).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`remote-jobs-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }

    // A read that genuinely fails is a short recoverable state, not the raw server message.
    failJobsReads = true;
    // The next change rereads Jobs, and that read fails.
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: job.id,
      producer_token: job.producer_token,
      step: 'checks',
      done: 8,
    });
    const banner = page.locator('[data-column-id="started"] [data-jobs-error]');
    await expect(banner).toContainText('Jobs could not be loaded.');
    await expect(page.locator('[data-column-id="started"]')).not.toContainText('approval changed');
    await page.screenshot({ path: testInfo.outputPath('remote-jobs-failed-read.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'dark' });
    await banner.screenshot({ path: testInfo.outputPath('remote-jobs-failed-read-dark.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'light' });
    failJobsReads = false;
    await banner.getByRole('button', { name: 'Retry', exact: true }).click();
    await expect(page.locator('[data-column-id="started"] [data-job-id]')).toContainText('Synthetic remote checks');
    await expect(page.locator('[data-column-id="started"] [data-jobs-error]')).toHaveCount(0);
    expect(refused).toEqual([]);
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
