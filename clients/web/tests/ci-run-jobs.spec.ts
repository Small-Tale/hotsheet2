import { expect, test } from '@playwright/test';

import type { JobsPage, JobView } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

type Reported = JobView & { producer_token: { owner: string; generation: number } };

// HS2-0NYXW7: two per-commit CI watches that follow the same run read as one Job in Started, and
// split when a newer run covers only the later commit. Only a CI monitor writes a watch Job's run
// identity, so the route presents the real server's reported Jobs as GitHub Actions watches.
test('HS2-0NYXW7 shows CI watches on one run as one Started Job and splits them @ci-webkit', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 1 }]).then(() => undefined),
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  try {
    const report = (body: object) =>
      server.request<Reported>(`/checkouts/${server.checkoutId}/jobs/report`, 'POST', body);
    const older = await report({ action: 'start', title: 'CI on main for 857dc0c', job_key: 'synthetic-ci' });
    const newer = await report({ action: 'start', title: 'CI on main for 8c88cd7', job_key: 'synthetic-ci' });
    for (const job of [older, newer])
      await report({
        action: 'step',
        id: job.id,
        producer_token: job.producer_token,
        step: { id: 'build', label: 'Build', status: 'active', weight: 1, done: 11, total: 16, unit: 'steps' },
      });
    const runs = new Map([
      [older.id, '47766293766'],
      [newer.id, '47766293766'],
    ]);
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
        item.latest = { run_id: runs.get(item.id) ?? '', run_attempt: '1' };
      }
      return route.fulfill({ response, json: jobs });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic CI runs', stores: [server.store], apiPath },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const started = page.locator('[data-column-id="started"]');
    const rows = started.locator('[data-component="job-summary"]');
    await expect(rows).toHaveCount(1);
    await expect(rows.first().locator('[data-job-title]')).toHaveText('CI on main for 8c88cd7');
    await expect(rows.first().locator('[data-job-more]')).toHaveText('+1');
    await expect(rows.first().getByRole('group').first()).toHaveAttribute(
      'aria-label',
      /^CI on main for 8c88cd7, CI on main for 857dc0c: Running · 68%/u,
    );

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
      await expect(rows.first()).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`ci-run-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await started.screenshot({ path: testInfo.outputPath('ci-run-merged-dark.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'light' });

    // A newer run covers only the later commit: the next snapshot splits them.
    runs.set(newer.id, '47766299999');
    await report({ action: 'progress', id: newer.id, producer_token: newer.producer_token, step: 'build', done: 2 });
    await expect(rows).toHaveCount(2);
    await expect(started.locator(`[data-job-id="${newer.id}"] [data-job-title]`)).toHaveText('CI on main for 8c88cd7');
    await expect(started.locator(`[data-job-id="${older.id}"] [data-job-title]`)).toHaveText('CI on main for 857dc0c');
    await expect(started.locator('[data-job-more]')).toHaveCount(0);
    await started.screenshot({ path: testInfo.outputPath('ci-run-split.png'), animations: 'disabled' });
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
