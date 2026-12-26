import { expect, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

test('HS2-QZQQAD searches stored priorities through a real checkout index', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const create = (title: string, priority?: string) =>
      server.request<FullTicket>('/tickets', 'POST', { title, ...(priority ? { priority } : {}) });
    const unprioritized = await create('Synthetic unprioritized task');
    const urgent = await create('Synthetic urgent outage', 'highest');
    const low = await create('Synthetic low polish', 'low');
    const lowest = await create('Synthetic lowest idea', 'lowest');
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const ticketRequests: string[] = [];
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'synthetic', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      if (incoming.pathname.endsWith('/tickets')) ticketRequests.push(incoming.search);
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
    const sent = (key: string, value: string) =>
      ticketRequests.some((query) => new URLSearchParams(query).get(key) === value);

    // A typed `priority:` becomes a chip and filters in the server index.
    ticketRequests.length = 0;
    await search.fill('priority:default ');
    await expect(
      page.locator('[data-component="search-field-token"][data-token-value="priority:default"]'),
    ).toBeVisible();
    await expect(result(unprioritized.slug)).toBeVisible();
    for (const other of [urgent, low, lowest]) await expect(result(other.slug)).toHaveCount(0);
    expect(sent('priority', 'default')).toBe(true);
    await page.screenshot({ path: testInfo.outputPath('hs2-qzqqad-priority-wide.png'), animations: 'disabled' });

    // `urgent`, the client's label for `highest`, commits the stored value's chip.
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('PRIORITY:Urgent ');
    await expect(page.getByRole('button', { name: 'Remove priority:highest' })).toBeVisible();
    await expect(result(urgent.slug)).toBeVisible();
    await expect(result(unprioritized.slug)).toHaveCount(0);
    expect(sent('priority', 'highest')).toBe(true);

    // A Boolean expression with priority terms is evaluated whole in the index.
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('priority:low OR priority:lowest');
    await search.press('Enter');
    await expect(result(low.slug)).toBeVisible();
    await expect(result(lowest.slug)).toBeVisible();
    await expect(result(urgent.slug)).toHaveCount(0);
    await expect(result(unprioritized.slug)).toHaveCount(0);
    expect(sent('expr', 'priority:low OR priority:lowest')).toBe(true);

    // NOT includes every ticket with another priority.
    await page.getByRole('button', { name: 'Clear search' }).click();
    await search.fill('NOT priority:default');
    await search.press('Enter');
    for (const other of [urgent, low, lowest]) await expect(result(other.slug)).toBeVisible();
    await expect(result(unprioritized.slug)).toHaveCount(0);

    // An unknown value is plain text, not a chip.
    await page.getByRole('button', { name: 'Clear search' }).click();
    await search.fill('priority:soon ');
    await expect(page.locator('[data-component="search-field-token"]')).toHaveCount(0);

    // The search help lists the Priorities examples, and one inserts its chip.
    await page.getByRole('button', { name: 'Clear search' }).click();
    await page.getByRole('button', { name: 'Search Syntax Help' }).click();
    const help = page.getByRole('dialog', { name: 'Search syntax' });
    await expect(help.locator('[data-syntax-group]')).toContainText(['Priorities']);
    await page.screenshot({ path: testInfo.outputPath('hs2-qzqqad-help-wide.png'), animations: 'disabled' });
    for (const [label, width, height] of [
      ['medium', 800, 900],
      ['phone', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(help.getByRole('button', { name: 'Add priority:default to the search' })).toBeVisible();
      // The new group wraps inside the help without horizontal overflow.
      expect(await help.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
      await page.screenshot({ path: testInfo.outputPath(`hs2-qzqqad-help-${label}.png`), animations: 'disabled' });
    }
    await help.getByRole('button', { name: 'Add priority:default to the search' }).click();
    await expect(
      page.locator('[data-component="search-field-token"][data-token-value="priority:default"]'),
    ).toBeVisible();
    await expect(result(unprioritized.slug)).toBeVisible();
    await expect(result(urgent.slug)).toHaveCount(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
