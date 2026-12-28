import { expect, test } from '@playwright/test';

import type { JobsPage, JobView } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-GS868H: a live Job with an ETA but no measured progress shows a marked estimate in Started
// instead of holding at 0%. A reported Job cannot carry a producer ETA and a history ETA needs real
// run durations, so the route gives the real server's Job a producer ETA ten minutes after its start.
test('HS2-GS868H Started shows an estimated percentage from the ETA @ci-webkit', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 2 }]).then(() => undefined),
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  try {
    const job = await server.request<JobView & { producer_token: { owner: string; generation: number } }>(
      `/checkouts/${server.checkoutId}/jobs/report`,
      'POST',
      { action: 'start', title: 'CI on main for 8c88cd7', job_key: 'synthetic-ci' },
    );
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'step',
      id: job.id,
      producer_token: job.producer_token,
      step: { id: 'build', label: 'Build', status: 'active', weight: 1 },
    });
    const span = 10 * 60_000;
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const endpoint = incoming.pathname.slice(apiPath.length);
      const response = await proxyFetch(route, {
        url: `${server.url}${endpoint}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      if (endpoint !== `/checkouts/${server.checkoutId}/jobs`) return route.fulfill({ response });
      const page = (await response.json()) as JobsPage;
      // Started four minutes before this read, ten-minute ETA: an estimate of 40%, six minutes remaining.
      // HS2-T20XYK: anchored to the read, not to the Job's real start. The estimate grows 1% every six
      // seconds of real time, so a host that takes 12 s from the Job's start to the re-read after the
      // progress reports (Windows ARM64 CI) would show ~42% or more; each read, event-driven, re-anchors.
      const readAt = Date.now();
      for (const item of page.jobs) {
        item.started_ms = readAt - 4 * 60_000;
        item.eta = { finish_at_ms: item.started_ms + span, source: 'producer' };
      }
      return route.fulfill({ response, json: page });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic estimate', stores: [server.store], apiPath },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const started = page.locator('[data-column-id="started"]');
    const summary = started.locator(`[data-job-id="${job.id}"]`);
    await expect(summary).toContainText(/Running · ~(39|40|41)% · ~6m/u);
    await expect(summary.getByRole('progressbar')).toHaveAttribute('aria-valuetext', /estimated (39|40|41)%/u);

    // Measured progress ahead of the estimate replaces it, unmarked.
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: job.id,
      producer_token: job.producer_token,
      step: 'build',
      done: 7,
      total: 10,
    });
    await expect(summary).toContainText(/Running · 70% · ~6m/u);
    await server.request(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', {
      action: 'progress',
      id: job.id,
      producer_token: job.producer_token,
      step: 'build',
      done: 1,
      total: 10,
    });
    await expect(summary).toContainText(/Running · ~(39|40|41)% · ~6m/u);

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
      await page.screenshot({ path: testInfo.outputPath(`estimate-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await started.screenshot({ path: testInfo.outputPath('estimate-started-dark.png'), animations: 'disabled' });
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
