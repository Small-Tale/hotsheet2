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
    const oldStart = Date.now() - 3 * 60 * 60 * 1_000 - 15 * 60 * 1_000;
    const leadStart = oldStart + 60 * 60 * 1_000;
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
    // HS2-G7YHVY: titles the route presents in place of the reported ones, for short and long titles.
    const titleOverrides = new Map<string, string>();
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
        item.title = titleOverrides.get(item.id) ?? item.title;
        item.started_ms = item.id === newer.id ? leadStart : oldStart;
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
    // HS2-WXRQCX: the merge presents its lead's start, independently of the latest report.
    await expect(rows.first().locator('[data-job-start-age]')).toHaveText('2h ago');
    await expect(rows.first().getByRole('option')).toHaveAttribute(
      'aria-label',
      /^CI on main for 8c88cd7, CI on main for 857dc0c: Running · 68% · Started 2h ago$/u,
    );

    // HS2-G7YHVY: the +N badge sits inline after the title text, keeping the card's right edge free,
    // and stays whole beside a truncated title (HS2-0NYXW7).
    const badgePlacement = () =>
      rows.first().evaluate((element) => {
        const text = element.querySelector<HTMLElement>('[data-job-title]')!;
        const title = text.getBoundingClientRect();
        const badge = element.querySelector('[data-job-more]')!.getBoundingClientRect();
        const card = element.querySelector('[role="option"]')!.getBoundingClientRect();
        return {
          gap: badge.left - title.right,
          inside: badge.left >= card.left && badge.right <= card.right,
          freeRight: card.right - badge.right,
          truncated: text.scrollWidth > text.clientWidth,
        };
      });

    // A breakpoint change can re-render the board and reset its scroll after the first scroll lands.
    const revealStarted = () =>
      expect(async () => {
        await started.evaluate((element) => {
          element.scrollIntoView({ behavior: 'instant', block: 'nearest', inline: 'start' });
        });
        await expect(rows.first()).toBeInViewport({ ratio: 1, timeout: 1_000 });
      }).toPass();

    await page.mouse.move(2, 2);
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await revealStarted();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`ci-run-${label}-${width}.png`), animations: 'disabled' });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      const placement = await badgePlacement();
      expect(placement.gap, label).toBeGreaterThanOrEqual(0);
      expect(placement.gap, label).toBeLessThanOrEqual(12);
      expect(placement.inside, label).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await started.screenshot({ path: testInfo.outputPath('ci-run-merged-dark.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'light' });

    // HS2-G7YHVY: a short merged title leaves the card's right edge free; a long one truncates and
    // the badge still follows it, whole, at every width.
    for (const [kind, titleFor] of [
      ['short', () => 'CI run'],
      ['long', (id: string) => `Release candidate verification on a synthetic long branch name for ${id}`],
    ] as const) {
      for (const job of [older, newer]) titleOverrides.set(job.id, titleFor(job.id));
      for (const job of [older, newer])
        await report({
          action: 'progress',
          id: job.id,
          producer_token: job.producer_token,
          step: 'build',
          done: kind === 'short' ? 12 : 13,
        });
      await expect(rows.first().locator('[data-job-title]')).toHaveText(titleFor(newer.id));
      await expect(rows).toHaveCount(1);
      for (const [label, width] of [
        ['wide', 1440],
        ['narrow', 390],
        ['wide-again', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await revealStarted();
        await waitForSettledMotion(page);
        await page.screenshot({
          path: testInfo.outputPath(`ci-run-${kind}-${label}-${width}.png`),
          animations: 'disabled',
        });
        const placement = await badgePlacement();
        expect(placement.truncated, `${kind} ${label}`).toBe(kind === 'long');
        expect(placement.gap, `${kind} ${label}`).toBeGreaterThanOrEqual(0);
        expect(placement.gap, `${kind} ${label}`).toBeLessThanOrEqual(12);
        expect(placement.inside, `${kind} ${label}`).toBe(true);
        if (kind === 'short') expect(placement.freeRight, `${kind} ${label}`).toBeGreaterThan(48);
        await expect(rows.first().locator('[data-job-more]')).toHaveText('+1');
      }
    }
    titleOverrides.clear();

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

// HS2-DNG7BQ (docs/33 §33.5): a selected merged CI row stays selected while its members change, and
// the inspector shows the row's current lead. Selecting the merged row and splitting its lead out
// keeps the remaining row selected instead of following the lead to its new single row.
test('HS2-DNG7BQ keeps a selected merged CI row selected when its lead splits out', async ({ page }) => {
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
    const option = (id: string) => started.locator(`[data-job-id="${id}"]`).getByRole('option');

    // Select the merged row: its lead is the newer commit.
    await option(newer.id).click();
    await expect(option(newer.id)).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator(`[data-job-inspector="${newer.id}"]`)).toBeVisible();

    // A newer run covers only the later commit: the lead splits out on the next snapshot.
    runs.set(newer.id, '47766299999');
    await report({
      action: 'step',
      id: newer.id,
      producer_token: newer.producer_token,
      step: { id: 'build', label: 'Build', status: 'active', weight: 1, done: 1, total: 16, unit: 'steps' },
    });
    await expect(rows).toHaveCount(2);
    // The merged row the person selected stays selected, and the inspector follows its lead.
    await expect(option(older.id)).toHaveAttribute('aria-selected', 'true');
    await expect(option(newer.id)).not.toHaveAttribute('aria-selected', 'true');
    await expect(page.locator(`[data-job-inspector="${older.id}"]`)).toBeVisible();
    await expect(page.locator(`[data-job-inspector="${newer.id}"]`)).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
