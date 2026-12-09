import { expect, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

/** A `YYYY-MM-DD` date `days` from today in UTC, the zone an unconfigured project uses. */
const day = (days: number) => new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);

test('searches milestones and due dates through a real checkout (HS2-SV5CM3)', async ({ page }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const checkout = `/checkouts/${server.checkoutId}`;
    const milestone = (title: string, due: string) =>
      server
        .request<{ milestone: { id: string } }>(`${checkout}/milestones`, 'POST', { title, due_on: due })
        .then((created) => created.milestone.id);
    const create = (title: string, extra: Record<string, unknown> = {}) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, ...extra });
    const stable = await milestone('1.0 Stable', day(10));
    const beta = await milestone('Beta', day(-2));
    // Effective due dates: `linked` +10 days (lent), `late` yesterday (own), `lent` -2 days (lent).
    const linked = await create('Synthetic stable work', { milestone: stable });
    const late = await create('Synthetic late work', { due_on: day(-1) });
    const lent = await create('Synthetic beta work', { milestone: beta });
    const free = await create('Synthetic unplanned work');
    // A saved view the sidebar offers, evaluated through the same search path.
    await server.request('/views', 'PUT', [{ id: 'overdue', name: 'Overdue Work', query: 'is:overdue' }]);

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const ticketRequests: URLSearchParams[] = [];
    let milestoneReads = 0;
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
      if (incoming.pathname.endsWith('/tickets')) ticketRequests.push(incoming.searchParams);
      if (incoming.pathname.endsWith('/milestones')) milestoneReads += 1;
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
    const row = (slug: string) =>
      page.locator(`:is([data-component="ticket-list"], [data-component="ticket-board"]) [data-ticket-slug="${slug}"]`);
    const expectRows = async (shown: FullTicket[], hidden: FullTicket[]) => {
      for (const ticket of shown) await expect(row(ticket.slug)).toBeVisible();
      for (const ticket of hidden) await expect(row(ticket.slug)).toHaveCount(0);
    };
    await expect(row(free.slug)).toBeVisible();
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    const clear = () => page.getByRole('button', { name: 'Clear search' }).click();

    // `milestone:` completes titles from the checkout's milestone listing and filters by title.
    // The first `milestone:` keystroke reads the listing; the titles complete from the next one.
    await search.pressSequentially('milestone:', { delay: 30 });
    await expect.poll(() => milestoneReads).toBeGreaterThan(0);
    await search.pressSequentially('1.', { delay: 30 });
    const suggestion = page.getByRole('button', { name: 'milestone:"1.0 Stable"', exact: true });
    await expect(suggestion).toBeVisible();
    await suggestion.click();
    await expect(page.getByRole('button', { name: 'Remove milestone:1.0 Stable' })).toBeVisible();
    await expectRows([linked], [late, lent, free]);
    expect(ticketRequests.some((query) => query.get('milestone') === '1.0 Stable')).toBe(true);

    // `has:milestone` filters in the index.
    await clear();
    ticketRequests.length = 0;
    await search.fill('has:milestone ');
    await expectRows([linked, lent], [late, free]);
    expect(ticketRequests.some((query) => query.get('has_milestone') === 'true')).toBe(true);

    // An inclusive bound reaches the index as `due_before`, including milestone-lent dates.
    await clear();
    ticketRequests.length = 0;
    await search.fill(`due:<=${day(5)} `);
    await expectRows([late, lent], [linked, free]);
    expect(ticketRequests.some((query) => query.get('due_before') === day(5))).toBe(true);
    await page.screenshot({ path: testInfo.outputPath('hs2-sv5cm3-due-wide.png'), animations: 'disabled' });

    // `is:overdue` is evaluated locally against the deadline in the project zone.
    await clear();
    ticketRequests.length = 0;
    await search.fill('is:overdue ');
    await expect(page.locator('[data-component="search-field-token"][data-token-value="is:overdue"]')).toBeVisible();
    await expectRows([late, lent], [linked, free]);
    expect(ticketRequests.every((query) => !query.has('due_before'))).toBe(true);

    // HS2-95HEEQ: a Boolean mix of milestone and relative due terms is evaluated before paging.
    await clear();
    const expression = 'milestone:"1.0 Stable" OR due:<=0d';
    const applied = page.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname.endsWith('/tickets') && url.searchParams.get('expr') === expression;
    });
    await search.fill(expression);
    await search.press('Enter');
    const response = await applied;
    expect(response.ok()).toBe(true);
    const result: unknown = await response.json();
    expect(result).toMatchObject({ expression_applied: true });
    await expectRows([linked, late, lent], [free]);
    await page.screenshot({ path: testInfo.outputPath('hs2-sv5cm3-boolean-wide.png'), animations: 'disabled' });
    for (const [label, width, height] of [
      ['medium', 800, 900],
      ['phone', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(row(linked.slug)).toBeVisible();
      await page.screenshot({ path: testInfo.outputPath(`hs2-sv5cm3-boolean-${label}.png`), animations: 'disabled' });
    }

    // HS2-54PCWK: negated title membership keeps unassigned tickets in server results.
    await clear();
    const negated = 'NOT milestone:"1.0 Stable"';
    const negatedResponse = page.waitForResponse((response) => {
      const url = new URL(response.url());
      return url.pathname.endsWith('/tickets') && url.searchParams.get('expr') === negated;
    });
    await search.fill(negated);
    await search.press('Enter');
    const negatedResult = await negatedResponse;
    expect(negatedResult.ok()).toBe(true);
    expect(await negatedResult.json()).toMatchObject({ expression_applied: true });
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 800, 900],
      ['phone', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expectRows([late, lent, free], [linked]);
      await page.screenshot({ path: testInfo.outputPath(`hs2-54pcwk-negated-${label}.png`), animations: 'disabled' });
    }

    // The saved view uses the same evaluator.
    await clear();
    await page
      .getByRole('button', { name: /Overdue Work/ })
      .first()
      .click();
    await expectRows([late, lent], [linked, free]);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
