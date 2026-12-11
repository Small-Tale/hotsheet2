import { expect, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { expectPhoneLayoutSettled } from './phone-stack';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

test('restores the rest of a Trash selection after a request fails (HS2-0WD9AQ)', async ({ page }) => {
  const server = await realTicketServer();
  const refusal = 'The synthetic source refused this restore.';
  const attempts: string[] = [];
  try {
    const tickets = await Promise.all(
      Array.from({ length: 5 }, (_, index) =>
        server.request<{ id: string; slug: string }>('/tickets', 'POST', { title: `Synthetic restore ${index + 1}` }),
      ),
    );
    await server.request('/batch', 'POST', { ids: tickets.map(({ id }) => id), status: 'deleted' });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Trash', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const request = route.request();
      const { pathname, search } = new URL(request.url());
      const path = pathname.slice(apiPath.length);
      const restore = /\/tickets\/([^/]+)\/restore$/.exec(path);
      if (request.method() === 'POST' && restore) {
        const id = decodeURIComponent(restore[1]).split(':').at(-1)!;
        attempts.push(id);
        if (attempts.length === 2) return route.fulfill({ status: 500, json: { error: refusal } });
      }
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${search}`,
        headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
      });
      await route.fulfill({ response });
    });

    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page
      .getByRole('button', { name: /^Trash/ })
      .first()
      .click();
    const rows = page.locator('[data-action="select-ticket-row"]');
    await expect(rows).toHaveCount(5);
    await rows.first().click();
    await rows.last().click({ modifiers: ['Shift'] });
    await rows.first().click({ button: 'right' });
    await page.locator('[data-context-action="Restore ticket"]').click();

    const report = page.getByRole('alert').filter({ hasText: refusal });
    await expect(report).toBeVisible();
    expect(attempts).toHaveLength(5);
    expect(new Set(attempts)).toEqual(new Set(tickets.map(({ id }) => id)));
    const retained = tickets.find(({ id }) => id === attempts[1])!;
    await expect(report).toContainText('Restored 4 of 5 tickets. 1 failed.');
    await expect(report).toContainText(retained.slug);
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toHaveAttribute('data-ticket-slug', retained.slug);
    await expect(rows.first()).toHaveAttribute('data-status', 'deleted');
    const statuses = await Promise.all(
      tickets
        .filter(({ id }) => id !== retained.id)
        .map(({ id }) => server.request<{ status: string }>(`/tickets/${id}`)),
    );
    expect(statuses.map(({ status }) => status)).toEqual(Array.from({ length: 4 }, () => 'not_started'));

    await page.getByRole('button', { name: 'Hide Ticket Inspector' }).click();
    await expect(page.getByRole('button', { name: 'Show Ticket Inspector' })).toBeVisible();
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 1080],
      ['narrow', 390],
      ['wide-again', 1280],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      if (label === 'narrow') await expectPhoneLayoutSettled(page);
      await expect(report).toBeInViewport();
      await page.screenshot({ path: test.info().outputPath(`hs2-0wd9aq-${label}.png`), animations: 'disabled' });
      if (label === 'narrow') {
        await report.screenshot({
          path: test.info().outputPath('hs2-0wd9aq-narrow-report.png'),
          animations: 'disabled',
        });
        await page.emulateMedia({ colorScheme: 'dark' });
        await report.screenshot({
          path: test.info().outputPath('hs2-0wd9aq-narrow-dark-report.png'),
          animations: 'disabled',
        });
        await page.emulateMedia({ colorScheme: 'light' });
      }
    }

    // A later single restore can recover the failed one and clear the batch result.
    await rows.first().click({ button: 'right' });
    await page.locator('[data-context-action="Restore ticket"]').click();
    await expect(rows).toHaveCount(0);
    await expect(report).toHaveCount(0);
    expect(attempts).toHaveLength(6);
    expect(attempts.at(-1)).toBe(retained.id);
  } finally {
    await server.stop(page);
  }
});
