import { expect, test } from '@playwright/test';

import type { JobsPage, JobView } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-1ZVWK0: a CI-watch Job's details no longer list its raw run metadata. Only a CI monitor
// writes a watch Job's latest values, so the route presents the real server's reported Job as a
// GitHub Actions watch with the five run-identity keys every CI producer writes.
test('HS2-1ZVWK0 an expanded CI watch Job shows no raw run metadata @ci-webkit', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 1 }]).then(() => undefined),
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  try {
    const job = await server.request<JobView & { producer_token: { owner: string; generation: number } }>(
      `/checkouts/${server.checkoutId}/jobs/report`,
      'POST',
      { action: 'start', title: 'CI on main for 8c88cd7', job_key: 'synthetic-ci' },
    );
    for (const [id, label, done, total, status] of [
      ['build', 'Build', 10, 16, 'active'],
      ['lint', 'Lint', 10, 10, 'succeeded'],
    ] as const)
      await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
        action: 'step',
        id: job.id,
        producer_token: job.producer_token,
        step: { id, label, status, weight: 1, done, total, unit: 'steps' },
      });
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const endpoint = incoming.pathname.slice(apiPath.length);
      const response = await proxyFetch(route, {
        url: `${server.url}${endpoint}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      if (endpoint !== `/checkouts/${server.checkoutId}/jobs`) return route.fulfill({ response });
      const jobs = (await response.json()) as JobsPage;
      for (const item of jobs.jobs) {
        item.kind = { family: 'watch', name: 'github-actions' };
        item.latest = {
          current_step: 'Build',
          run_attempt: '1',
          run_head_sha: 'f6c37db429e594b44292f8ba392515412d550bf0',
          run_id: '47766293766',
          run_status: 'in_progress',
        };
      }
      return route.fulfill({ response, json: jobs });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic CI', stores: [server.store], apiPath },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const started = page.locator('[data-column-id="started"]');
    const summary = started.locator(`[data-job-id="${job.id}"]`);
    // HS2-XNTFMT: selecting the Job opens its details in the Job Inspector.
    await summary.getByRole('option').click();
    const details = page.locator(`[data-job-inspector="${job.id}"]`);
    await expect(details).toContainText('10/16 steps · active');
    for (const raw of ['current_step', 'run_attempt', 'run_head_sha', 'run_id', 'run_status', 'f6c37db', '47766293766'])
      await expect(details).not.toContainText(raw);
    await expect(details.locator('[data-job-output]')).toHaveCount(0);

    await page.mouse.move(2, 2);
    let previousWidth = 1440;
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      // Entering the phone layout closes the rail; tapping the Job pushes its inspector as a page over
      // the board, as tapping a ticket pushes its reader. Wider layouts show it in the rail.
      // Only on entering the phone layout: a narrower phone width keeps the pushed page.
      if (isMobileViewport(width) && !isMobileViewport(previousWidth)) await summary.getByRole('option').click();
      previousWidth = width;
      await expect(details).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`ci-details-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await details.screenshot({ path: testInfo.outputPath('ci-details-dark.png'), animations: 'disabled' });
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});

// HS2-SG75V9: a CI watch whose polls fail shows since when and why, in place of the bare
// "Watch: retrying". Only a CI monitor writes these latest values, so the route presents the real
// server's reported Job as a GitHub Actions watch whose provider has been offline for an hour.
test('HS2-SG75V9 a retrying CI watch shows since when and why its provider is unreachable @ci-webkit', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 1 }]).then(() => undefined),
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const since = Date.now() - 3_600_000;
  try {
    const job = await server.request<JobView>(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'start',
      title: 'CI on main for 8c88cd7',
      job_key: 'synthetic-ci',
    });
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const endpoint = incoming.pathname.slice(apiPath.length);
      const response = await proxyFetch(route, {
        url: `${server.url}${endpoint}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      if (endpoint !== `/checkouts/${server.checkoutId}/jobs`) return route.fulfill({ response });
      const jobs = (await response.json()) as JobsPage;
      for (const item of jobs.jobs) {
        item.kind = { family: 'watch', name: 'github-actions' };
        item.latest = {
          run_id: '47766293766',
          run_status: 'in_progress',
          watch: 'retrying',
          unreachable_since: String(since),
          unreachable_reason: 'offline',
        };
      }
      return route.fulfill({ response, json: jobs });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic CI', stores: [server.store], apiPath },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const summary = page.locator('[data-column-id="started"]').locator(`[data-job-id="${job.id}"]`);
    await summary.getByRole('option').click();
    const details = page.locator(`[data-job-inspector="${job.id}"]`);
    const line = details.locator('[data-key="latest:watch"]');
    const when = await page.evaluate(
      (ms) =>
        new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }),
      since,
    );
    await expect(line).toHaveText(`Provider: unreachable since ${when} (offline)`);
    for (const raw of ['Watch: retrying', 'unreachable_since', 'unreachable_reason', String(since)])
      await expect(details).not.toContainText(raw);

    await page.mouse.move(2, 2);
    let previousWidth = 1440;
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      if (isMobileViewport(width) && !isMobileViewport(previousWidth)) await summary.getByRole('option').click();
      previousWidth = width;
      await expect(line).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`unreachable-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await details.screenshot({ path: testInfo.outputPath('unreachable-dark.png'), animations: 'disabled' });
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
