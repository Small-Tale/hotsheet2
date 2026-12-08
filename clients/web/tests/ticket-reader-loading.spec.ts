import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { phoneBack, phoneReaderViews, phoneTicketView } from './phone-stack';
import { proxyFetch, realTicketServer } from './real-ticket-server';

type Server = Awaited<ReturnType<typeof realTicketServer>>;
interface CreatedTicket {
  slug: string;
  connection_id: string;
  native_id: string;
}

/**
 * HS2-5P2WK0: opening a ticket whose record is slow to load shows the reader at once, in its loading
 * state, instead of nothing. The real server answers; the proxy holds the one ticket's full read
 * until the test releases it, so the loading state is observed deterministically.
 */
async function openProject(page: Page, server: Server, held: (path: string) => boolean) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  let release: () => void = () => undefined;
  let gate = Promise.resolve();
  const hold = () => {
    gate = new Promise<void>((resolve) => {
      release = resolve;
    });
  };
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Readers', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url()),
      path = incoming.pathname.slice(apiPath.length);
    try {
      if (route.request().method() === 'GET' && held(path)) await gate;
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.goto('/');
  await openMockedProject(page);
  return {
    hold,
    release: () => {
      release();
    },
  };
}

test('HS2-5P2WK0 shows the loading reader for a slow open, replaces it, and drops a cancelled open', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    const target = await server.request<CreatedTicket>('/tickets', 'POST', { title: 'Synthetic slow ticket' }),
      source = await server.request<CreatedTicket>('/tickets', 'POST', {
        title: 'Synthetic linking ticket',
        details: `See ${target.slug} for the slow record.`,
      }),
      // Opened only on the phone, so its record is not cached by the desktop steps.
      phone = await server.request<CreatedTicket>('/tickets', 'POST', { title: 'Synthetic phone ticket' }),
      recordOf = (ticket: CreatedTicket) =>
        `/tickets/${encodeURIComponent(`${ticket.connection_id}:${ticket.native_id}`)}`,
      record = recordOf(target);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme: 'light' });
    const proxy = await openProject(page, server, (path) => path.endsWith(record) || path.endsWith(recordOf(phone)));
    const loading = page.getByRole('dialog', { name: `Opening ${target.slug}` }),
      reader = page.getByRole('dialog', { name: `Read and edit ${target.slug}`, exact: false }),
      row = page.locator(`[data-ticket-slug="${target.slug}"]`).first();

    // A list row: the loading reader appears while the record is held, then the reader replaces it.
    proxy.hold();
    await row.dblclick();
    await expect(loading).toBeVisible();
    await expect(loading.locator('[data-component="ticket-inspector-skeleton"]')).toHaveAttribute('aria-busy', 'true');
    await expect(loading.getByRole('button', { name: 'Close Ticket Reader' })).toBeVisible();
    // Desktop widths keep the modal; a phone pushes its own loading view (checked below).
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1100],
      ['narrow', 1024],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expect(loading).toBeInViewport();
      await page.screenshot({ path: testInfo.outputPath(`hs2-5p2wk0-loading-${label}.png`), animations: 'disabled' });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.screenshot({ path: testInfo.outputPath('hs2-5p2wk0-loading-dark.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'light' });
    proxy.release();
    await expect(reader).toBeVisible();
    await expect(loading).toHaveCount(0);
    expect(await reader.evaluate((dialog) => dialog.contains(document.activeElement))).toBe(true);
    await page.keyboard.press('Escape');
    await expect(reader).toHaveCount(0);

    // A link: the search and the held record both run behind the loading reader.
    await page.locator(`[data-ticket-slug="${source.slug}"]`).first().click();
    const inspector = page.locator('#app-right-rail');
    await expect(inspector.getByRole('heading', { name: 'Synthetic linking ticket' })).toBeVisible();
    proxy.hold();
    await inspector.getByRole('link', { name: target.slug }).click();
    await expect(loading).toBeVisible();
    proxy.release();
    await expect(reader).toBeVisible();
    await expect(loading).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(reader).toHaveCount(0);

    // Escape on the loading reader cancels the open: the late record opens nothing.
    proxy.hold();
    await inspector.getByRole('link', { name: target.slug }).click();
    await expect(loading).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(loading).toHaveCount(0);
    const late = page.waitForResponse((response) => new URL(response.url()).pathname.endsWith(record));
    proxy.release();
    await late;
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    await expect(reader).toHaveCount(0);
    await expect(loading).toHaveCount(0);

    // Opened again after the cancel, it works as before.
    proxy.hold();
    await inspector.getByRole('link', { name: target.slug }).click();
    await expect(loading).toBeVisible();
    proxy.release();
    await expect(reader).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(reader).toHaveCount(0);

    // A phone pushes the ticket's view at once and draws it from its list row while the record is held.
    await page.setViewportSize({ width: 390, height: 844 });
    proxy.hold();
    const phoneRecord = page.waitForRequest((request) => new URL(request.url()).pathname.endsWith(recordOf(phone)));
    await page.locator(`[data-ticket-slug="${phone.slug}"]`).first().click();
    await phoneRecord;
    await expect(page.getByRole('heading', { name: 'Synthetic phone ticket' }).filter({ visible: true })).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('hs2-5p2wk0-loading-phone.png'), animations: 'disabled' });
    proxy.release();
    await expect(page.getByRole('heading', { name: 'Synthetic phone ticket' }).filter({ visible: true })).toBeVisible();

    // HS2-SJ3CAD: a phone link open pushes its loading view at once, and Back cancels the open.
    await phoneBack(page).click();
    await expect(phoneReaderViews(page)).toHaveCount(0);
    await page.locator(`[data-ticket-slug="${source.slug}"]`).first().click();
    const sourceView = phoneTicketView(page),
      phoneLink = sourceView.getByRole('link', { name: target.slug }),
      phoneLoading = page.locator('#app-compact-navigation [data-nav-key="reader-loading"]:not([data-nav-exiting])'),
      phoneDepth = () =>
        page.evaluate(() => (history.state as { hotsheetPhoneNavigation?: number } | null)?.hotsheetPhoneNavigation);
    await expect(phoneLink).toBeVisible();
    proxy.hold();
    await phoneLink.click();
    await expect(phoneLoading).toBeVisible();
    await expect(phoneLoading.locator('[data-component="ticket-inspector-skeleton-body"]')).toHaveAttribute(
      'aria-busy',
      'true',
    );
    await expect(phoneBack(page)).toHaveAccessibleName(`Back to ${source.slug}`);
    await expect.poll(phoneDepth).toBe(2);
    await page.screenshot({ path: testInfo.outputPath('hs2-sj3cad-loading-phone.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.screenshot({ path: testInfo.outputPath('hs2-sj3cad-loading-phone-dark.png'), animations: 'disabled' });
    await page.emulateMedia({ colorScheme: 'light' });
    await phoneBack(page).click();
    await expect(phoneLoading).toHaveCount(0);
    await expect(phoneTicketView(page)).toBeVisible();
    await expect.poll(phoneDepth).toBe(1);
    const lateOnPhone = page.waitForResponse((response) => new URL(response.url()).pathname.endsWith(record));
    proxy.release();
    await lateOnPhone;
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    await expect(phoneReaderViews(page)).toHaveCount(1);

    // Opened again, the reader replaces the loading view at the same depth, without a history step.
    proxy.hold();
    await phoneLink.click();
    await expect(phoneLoading).toBeVisible();
    await expect.poll(phoneDepth).toBe(2);
    proxy.release();
    await expect(phoneReaderViews(page)).toHaveCount(2);
    await expect(phoneLoading).toHaveCount(0);
    expect(await phoneDepth()).toBe(2);
    await expect(phoneBack(page)).toHaveAccessibleName(`Back to ${source.slug}`);
    await page.screenshot({ path: testInfo.outputPath('hs2-sj3cad-reader-phone.png'), animations: 'disabled' });
  } finally {
    await server.stop(page);
  }
});
