import { expect, test } from '@playwright/test';

import type { JobView, TicketRow } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

test('HS2-4VK4BN linked Jobs in ticket summaries, header and reader @ci-webkit', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 2 }]).then(() => undefined),
  });
  try {
    const [ticket, unrelated] = await server.request<TicketRow[]>(`/checkouts/${server.checkoutId}/tickets`);
    const path = `/checkouts/${server.checkoutId}/jobs`;
    const report = (body: unknown) =>
      server.request<JobView & { producer_token: { owner: string; generation: number } }>(
        `${path}/report`,
        'POST',
        body,
      );
    const job = await report({
      action: 'start',
      title: 'Synthetic linked checks',
      job_key: 'linked-checks',
      ticket: { connection_id: ticket.connection_id, native_id: ticket.native_id },
    });
    const producer = { id: job.id, producer_token: job.producer_token };
    await report({
      action: 'step',
      ...producer,
      step: { id: 'unit', label: 'Checks', status: 'active', weight: 1, done: 2, total: 10 },
    });
    await report({ action: 'feed', ...producer, stream: 'out', text: 'Synthetic linked output' });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Synthetic linked Jobs',
          stores: [server.store],
          apiPath,
        },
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
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto('/');
    await openMockedProject(page);
    const row = page.locator(`[data-component="summary-row"][data-ticket-slug="${ticket.slug}"]`);
    await expect(row.locator('[data-ticket-jobs="1"]')).toBeVisible();
    await expect(
      page.locator(`[data-component="summary-row"][data-ticket-slug="${unrelated.slug}"] [data-ticket-jobs]`),
    ).toHaveCount(0);
    await row.click();
    const header = page.locator('[data-component="ticket-inspector-header"][data-presentation="sidebar"]');
    const body = page.locator('[data-component="ticket-inspector-body"][data-presentation="sidebar"]');
    const link = header.getByRole('button', { name: `Show Job for ${ticket.slug}`, exact: true });
    await expect(link).toContainText('20%');
    await link.click();
    const summary = body.locator(`[data-job-id="${job.id}"]`);
    await expect(summary.getByRole('button', { name: 'Expand Synthetic linked checks' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(summary).toContainText('Synthetic linked output');
    await report({ action: 'progress', ...producer, step: 'unit', done: 7 });
    await expect(link).toContainText('70%');
    await expect(summary).toContainText('7/10');
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            document
              .getAnimations()
              .filter(
                (animation) =>
                  animation.playState === 'running' && animation.effect?.getComputedTiming().iterations !== Infinity,
              ).length,
        ),
      )
      .toBe(0);
    await page.screenshot({ path: testInfo.outputPath('linked-jobs-sidebar-wide.png') });
    // A large feed stays in the existing content scroll owner, never in fixed header chrome.
    for (let index = 0; index < 12; index++)
      await report({ action: 'feed', ...producer, stream: 'out', text: `Synthetic output line ${index}` });
    await expect(summary).toContainText('Synthetic output line 11');
    expect(await header.evaluate((element) => element.getBoundingClientRect().height)).toBeLessThan(360);
    await page.getByRole('button', { name: 'Open Ticket Reader', exact: true }).click();
    const reader = page.locator('[data-component="ticket-reader"][data-reader-active="true"]');
    await expect(reader).toBeVisible();
    for (const width of [1440, 900, 390, 1440]) {
      await page.setViewportSize({ width, height: 1000 });
      await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
        'data-mobile',
        String(isMobileViewport(width)),
      );
      const readerHeader = page.locator(
        '[data-component="ticket-inspector-header"][data-presentation="reader"]:visible',
      );
      const readerLink = readerHeader.getByRole('button', { name: `Show Job for ${ticket.slug}`, exact: true });
      await expect(readerLink).toBeVisible();
      await readerLink.click();
      await expect(reader.getByRole('button', { name: 'Collapse Synthetic linked checks', exact: true })).toBeFocused();
      expect(await readerHeader.evaluate((element) => element.getBoundingClientRect().height)).toBeLessThan(360);
      await expect
        .poll(() =>
          page.evaluate(
            () =>
              document
                .getAnimations()
                .filter(
                  (animation) =>
                    animation.playState === 'running' && animation.effect?.getComputedTiming().iterations !== Infinity,
                ).length,
          ),
        )
        .toBe(0);
      await page.screenshot({ path: testInfo.outputPath(`linked-jobs-reader-${width}.png`) });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            document
              .getAnimations()
              .filter(
                (animation) =>
                  animation.playState === 'running' && animation.effect?.getComputedTiming().iterations !== Infinity,
              ).length,
        ),
      )
      .toBe(0);
    await page.screenshot({ path: testInfo.outputPath('linked-jobs-reader-dark.png') });
    await report({ action: 'finish', ...producer, status: 'succeeded', summary: 'Synthetic checks passed' });
    await expect(reader.getByRole('button', { name: `Show Job for ${ticket.slug}`, exact: true })).toContainText(
      'Succeeded',
    );
    await reader.getByRole('button', { name: 'Dismiss Synthetic linked checks', exact: true }).click();
    await expect(reader.locator('[data-ticket-linked-jobs]')).toHaveCount(0);
    await expect(reader.getByRole('button', { name: `Show Job for ${ticket.slug}`, exact: true })).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
