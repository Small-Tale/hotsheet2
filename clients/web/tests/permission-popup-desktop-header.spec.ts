import { expect, test } from '@playwright/test';

import { desktopApp, dialog, openNewTicket } from './desktop-draft-files-fixture';
import { waitForSettledMotion } from './settled-motion';

// HS2-P2TP1P: above phone widths the pending permission popup opens 8px below the work area, so it
// never covers the project strip or the page header's title and New ticket… action. Real server and
// real asks, across 673-1600px, wide to narrow to wide, in both color schemes.
test('keeps the desktop project strip and page header uncovered while a permission request is pending (HS2-P2TP1P)', async ({
  context,
  baseURL,
}, testInfo) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const controller = new AbortController();
  try {
    const page = await app.launch();
    await page.setViewportSize({ width: 1280, height: 900 });
    await openNewTicket(page, true);
    await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
    // A hook's ask stays open until it is answered; aborting it withdraws the prompt like a closed hook.
    void fetch(`${app.server.url}/permissions/ask`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({
        project: `checkout:${app.server.checkoutId}`,
        connection: `synthetic-${app.server.checkoutId}`,
        tool: 'Bash',
        action: 'echo synthetic desktop header',
      }),
      signal: controller.signal,
    }).catch(() => undefined);
    const popup = page.locator('[data-component="permission-request-popup"][data-layer="top"]');
    const newTicket = page.getByRole('button', { name: 'New ticket…' });
    await expect(popup).toContainText('synthetic desktop header');
    // Captures wait for finite transitions (color-scheme change) to settle.
    const capture = async (name: string) => {
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`${name}.png`) });
    };
    // One layout read: the open popup and the shell regions it must leave uncovered. A region the
    // layout hides (the page header row in wide tab layouts) reads as undefined.
    const layout = () =>
      page.evaluate(() => {
        const box = (element: Element | null | undefined) => {
          const rect = element?.getBoundingClientRect();
          return rect && rect.height > 0
            ? { top: rect.top, bottom: rect.bottom, right: rect.right, width: rect.width }
            : undefined;
        };
        const main = document.querySelector('.app-shell__main');
        return {
          main: box(main),
          strip: box(main?.querySelector('[data-component="project-tab-bar"]')),
          header: box(main?.querySelector('.app-shell__page-header')),
          work: box(main?.querySelector('.app-shell__work-area')),
          action: box(
            [...document.querySelectorAll('button')].find((button) => button.textContent.trim() === 'New ticket…'),
          ),
          card: box(
            document.querySelector('[data-component="permission-request-popup"][data-layer="top"]:popover-open'),
          ),
          viewport: innerHeight,
        };
      });
    // The popup opens 8px below the work area's top, under the strip and the page header with its
    // action, keeps 16px from the main column's right edge and stays inside the viewport.
    const expectClear = async (width: number, height = 900) => {
      const step = `${width}x${height}`;
      await page.setViewportSize({ width, height });
      await expect(newTicket, step).toBeVisible();
      await expect
        .poll(
          async () => {
            const { work, card } = await layout();
            return work && card ? Math.round(card.top - work.top) : undefined;
          },
          { message: step },
        )
        .toBe(8);
      const { main, strip: bar, header: head, action, card, viewport } = await layout();
      expect(card!.top, step).toBeGreaterThanOrEqual(bar!.bottom + 8);
      // Wide tab layouts carry New ticket… in the strip and hide the page header row.
      if (head) expect(card!.top, step).toBeGreaterThanOrEqual(head.bottom + 8);
      expect(card!.top, step).toBeGreaterThanOrEqual(action!.bottom + 8);
      expect(Math.round(main!.right - card!.right), step).toBe(16);
      expect(card!.width, step).toBeLessThanOrEqual(704);
      expect(card!.bottom, step).toBeLessThanOrEqual(viewport - 8);
    };

    for (const width of [1600, 1280, 1024, 900, 768, 700, 673]) await expectClear(width);
    await capture('narrow-673-light');
    await expectClear(768);
    await capture('medium-768-light');
    await expectClear(1280);
    await capture('wide-1280-light');
    // A short desktop window scrolls the popup rather than letting it reach past the viewport, even
    // though the shell keeps its minimum height below the window's edge.
    await expectClear(1024, 420);
    await expect(popup).toHaveCSS('overflow-y', 'auto');
    expect(await popup.evaluate((node) => node.scrollHeight > node.clientHeight)).toBe(true);
    await capture('short-1024-light');

    // Wide to narrow to wide in the dark scheme keeps each width's placement.
    await page.emulateMedia({ colorScheme: 'dark' });
    for (const width of [1600, 768, 673, 1024, 1600]) await expectClear(width);
    await capture('wide-1600-dark');
    await expectClear(768);
    await capture('medium-768-dark');
    // The header's action stays usable under the pending request.
    await newTicket.click();
    await expect(dialog(page)).toBeVisible();
    await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
    await popup.getByRole('button', { name: 'Deny', exact: true }).click();
    await expect(popup).toHaveCount(0);
  } finally {
    controller.abort();
    await app.stop();
  }
});
