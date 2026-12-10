import { expect, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

test('HS2-H5RN1C searches literal substrings through the real checkout index', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const matching = await server.request<FullTicket>('/tickets', 'POST', {
      title: 'Synthetic hotsheet record with a longer title for responsive search results',
      details: 'Exact reference HS-12 in synthetic content',
      category: 'bug',
    });
    const decoy = await server.request<FullTicket>('/tickets', 'POST', {
      title: 'Synthetic unrelated record',
      details: 'HS-5 followed by 1234 is not the same reference',
      category: 'bug',
    });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic search', stores: [server.store], apiPath },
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
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    const result = (slug: string) => page.locator(`[data-component="ticket-list"] [data-ticket-slug="${slug}"]`);
    for (const needle of ['sheet', 'HS-12', 'type:bug AND sheet']) {
      const response = page.waitForResponse((response) => {
        const url = new URL(response.url());
        if (!url.pathname.endsWith('/tickets')) return false;
        const params = url.searchParams;
        if (['backlog', 'archive'].includes(params.get('collection') ?? '')) return false;
        return (
          params.get('text') === needle ||
          params.get('expr') === needle ||
          (needle === 'type:bug AND sheet' && params.get('category') === 'bug' && params.get('text') === 'sheet')
        );
      });
      await search.fill(needle);
      expect((await response).ok()).toBe(true);
      await expect(result(matching.slug)).toBeVisible();
      await expect(result(decoy.slug)).toHaveCount(0);
    }
    await page.getByRole('button', { name: 'Clear search' }).click();
    await expect(result(matching.slug)).toBeVisible();
    await expect(result(decoy.slug)).toBeVisible();
    await search.fill('sheet');
    await expect(result(decoy.slug)).toHaveCount(0);
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [label, width, height] of [
        ['wide', 1440, 900],
        ['medium', 800, 900],
        ['phone', 390, 844],
        ['returned-wide', 1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await expect(result(matching.slug)).toBeVisible();
        await expect(result(decoy.slug)).toHaveCount(0);
        await page.screenshot({
          path: testInfo.outputPath(`hs2-h5rn1c-${colorScheme}-${label}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await server.stop(page);
  }
});
