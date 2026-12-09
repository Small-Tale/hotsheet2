import { expect, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

/**
 * HS2-F3WJ5Z: `created-by:` names who created a ticket, by actor id or role, so the Intake UX
 * review rule can match `tag:ux-review AND created-by:ux-review` and skip the tickets an AI split
 * off an intake (they copy its tag, never its creator). All data is synthetic.
 */
test('HS2-F3WJ5Z searches tickets by creator through a real checkout', async ({ page }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const checkout = `/checkouts/${server.checkoutId}`;
    const create = (title: string, extra: Record<string, unknown> = {}) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, tags: ['ux-review'], ...extra });
    const intake = await create('Synthetic review intake', { actor: { role: 'human', id: 'ux-review' } });
    const split = await create('Synthetic split finding', { actor: { role: 'ai', id: 'claude-split' } });
    const unknown = await create('Synthetic imported finding');

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const expressions: string[] = [];
    let refuseExpressions = false;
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
      const incoming = new URL(route.request().url()),
        expr = incoming.searchParams.get('expr');
      if (incoming.pathname.endsWith('/tickets') && expr) {
        expressions.push(expr);
        // An older host refuses a term it cannot evaluate; the client then matches the rows itself.
        if (refuseExpressions)
          return route.fulfill({
            status: 400,
            json: { error: 'unsupported', code: 'search_expression_unsupported' },
          });
      }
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
    await expectRows([intake, split, unknown], []);
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    const clear = () => page.getByRole('button', { name: 'Clear search' }).click();

    await test.step('The intake rule search matches the intake only, evaluated by the host', async () => {
      const applied = page.waitForResponse((response) => {
        const url = new URL(response.url());
        return url.pathname.endsWith('/tickets') && url.searchParams.get('expr') === 'created-by:ux-review';
      });
      await search.fill('tag:ux-review created-by:ux-review ');
      await expect(page.getByRole('button', { name: 'Remove created-by:ux-review' })).toBeVisible();
      expect(await (await applied).json()).toMatchObject({ expression_applied: true });
      await expectRows([intake], [split, unknown]);
      await page.screenshot({ path: testInfo.outputPath('hs2-f3wj5z-intake-wide.png'), animations: 'disabled' });
    });

    await test.step('A role and NOT work in a Boolean expression', async () => {
      await clear();
      await search.fill('created-by:AI OR created-by:human');
      await search.press('Enter');
      await expectRows([intake, split], [unknown]);
      await clear();
      await search.fill('NOT created-by:ai');
      await search.press('Enter');
      await expectRows([intake, unknown], [split]);
    });

    await test.step('An older host that refuses the term still gets the right rows locally', async () => {
      await clear();
      refuseExpressions = true;
      expressions.length = 0;
      await search.fill('created-by:claude-split ');
      await expect(page.getByRole('button', { name: 'Remove created-by:claude-split' })).toBeVisible();
      await expectRows([split], [intake, unknown]);
      expect(expressions).toContain('created-by:claude-split');
      refuseExpressions = false;
    });

    await test.step('The search help offers the Creators examples', async () => {
      await clear();
      await page.getByRole('button', { name: 'Search Syntax Help' }).click();
      const example = page.getByRole('button', { name: 'Add created-by:ux-review to the search' });
      await expect(example).toBeVisible();
      await example.click();
      await expectRows([intake], [split, unknown]);
    });

    for (const [label, width, height] of [
      ['medium', 800, 900],
      ['phone', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(row(intake.slug)).toBeVisible();
      await expect(row(split.slug)).toHaveCount(0);
      await page.screenshot({ path: testInfo.outputPath(`hs2-f3wj5z-intake-${label}.png`), animations: 'disabled' });
    }
  } finally {
    await server.stop(page);
  }
});
