import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);

async function capture(page: Page, name: string, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await waitForSettledMotion(page);
  await page.evaluate(() => {
    window.scrollTo(0, 0);
  });
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) });
}

test('HS2-CPBSG9 the Workers status strip reveals and hides past workers through include_past', async ({ page }) => {
  test.setTimeout(180_000);
  const pastId = 'synthetic-past-worker';
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env);
      const git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv });
      const pool = (...args: string[]) =>
        execute(cli, ['-C', store, 'coordination', '--project', root, ...args], { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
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
      // The shortest (ten-second) lease that holds nothing becomes a past worker (HS2-V9BXWF).
      await pool(
        'register',
        '--role',
        'worker',
        '--id',
        pastId,
        '--session',
        'w1',
        '--route',
        'human',
        '--lease-seconds',
        '10',
      );
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
      workersPath = `/checkouts/${server.checkoutId}/workers`;
    await expect
      .poll(async () => (await server.request<{ past_workers: number }>(`${workersPath}?wait_ms=0`)).past_workers, {
        timeout: 45_000,
      })
      .toBe(1);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Workers', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    const reads: URL[] = [];
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname === apiPath + workersPath) reads.push(url);
    });
    const firstRead = (includePast: boolean) =>
      page.waitForRequest((request) => {
        const url = new URL(request.url());
        return (
          url.pathname === apiPath + workersPath &&
          !url.searchParams.has('after') &&
          (url.searchParams.get('include_past') === 'true') === includePast
        );
      });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();

    const toggle = page.locator('[data-action="toggle-past-workers"]'),
      pastColumn = page.locator(`[data-worker-column="${pastId}"]`);
    await expect(page.locator('[data-worker-column="synthetic-integrator"]')).toBeVisible({ timeout: 30_000 });
    // Off: the strip ends with the count, and the past worker stays hidden.
    await expect(toggle).toHaveText('1 Past');
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(toggle).toHaveAccessibleName('Show 1 Past Worker');
    await expect(pastColumn).toHaveCount(0);
    expect(reads.every((url) => !url.searchParams.has('include_past'))).toBe(true);
    await capture(page, 'workers-past-wide-off-light', 1440, 900);

    // On: a cursorless include_past read, then a normal column with the muted Past badge.
    await Promise.all([firstRead(true), toggle.click()]);
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await expect(pastColumn).toBeVisible({ timeout: 30_000 });
    await expect(pastColumn.locator('[data-worker-past]')).toHaveText('Past');
    await expect(pastColumn.locator('[data-worker-last-seen]')).toContainText('Last seen');
    await expect(pastColumn).not.toContainText('Disconnected');
    await expect(pastColumn).toHaveAttribute('data-worker-past', 'true');
    await expect(toggle).toHaveText('1 Past');
    // The cursor long poll that follows keeps asking for past workers; the old stream sends nothing more.
    const turnedOn = reads.findIndex((url) => url.searchParams.get('include_past') === 'true');
    await expect
      .poll(() =>
        reads
          .slice(turnedOn)
          .some((url) => url.searchParams.has('after') && url.searchParams.get('include_past') === 'true'),
      )
      .toBe(true);
    expect(reads.slice(turnedOn).every((url) => url.searchParams.get('include_past') === 'true')).toBe(true);
    await capture(page, 'workers-past-wide-on-light', 1440, 900);
    await capture(page, 'workers-past-medium-on-light', 900, 750);
    await capture(page, 'workers-past-phone-on-light', 390, 760);
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
    await expect(toggle).toBeVisible();
    await capture(page, 'workers-past-returned-wide-on-light', 1440, 900);
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'false');
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'workers-past-wide-on-dark', 1440, 900);
    await capture(page, 'workers-past-phone-on-dark', 390, 760);
    await page.setViewportSize({ width: 1440, height: 900 });

    // Off again: the column leaves at once and the reads drop include_past; then on once more.
    await Promise.all([firstRead(false), toggle.click()]);
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(pastColumn).toHaveCount(0);
    await capture(page, 'workers-past-wide-off-dark', 1440, 900);
    await Promise.all([firstRead(true), toggle.click()]);
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await expect(pastColumn).toBeVisible({ timeout: 30_000 });
  } finally {
    await server.stop(page);
  }
});
