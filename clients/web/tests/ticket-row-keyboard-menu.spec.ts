import { mkdir } from 'node:fs/promises';

import { expect, test } from '@playwright/test';

import { openDemoProject } from './mobile-project-fixture';

/**
 * HS2-QF2D1F: Shift+F10 and the context-menu key open a focused ticket row's menu at the row in every
 * engine. WebKit on macOS (and so the Mac app) sends no keyboard `contextmenu`; Chromium may, and must
 * still open the menu only once, at the row rather than at the key event's point.
 */
test('HS2-QF2D1F opens a focused ticket row’s menu from the keyboard at the row @ci-webkit', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page, false, 12);
  const row = (n: number) =>
      page.locator(`[data-action="select-ticket-row"][data-ticket-slug="HS2-M${String(n)}"]`).first(),
    menu = page.locator('[data-context-menu="ticket"]'),
    firstItem = menu.locator('[data-context-action]').first(),
    captureDir = process.env.HS2_QF2D1F_CAPTURE_DIR;
  // Each step opens the menu on the next row, so the previous step's row is the selection it replaces.
  // (A compact layout opens the reader on a plain row click, so no step selects by clicking.)
  let next = 1;
  for (const [name, width] of [
    ['wide', 1280],
    ['medium', 940],
    ['narrow', 390],
    ['returned-wide', 1280],
  ] as const) {
    await page.setViewportSize({ width, height: 800 });
    for (const key of ['Shift+F10', 'ContextMenu']) {
      const previous = next - 1,
        target = row(next++);
      await target.scrollIntoViewIfNeeded();
      // The list can redraw its rows as the project finishes loading; focus the row that stays drawn.
      await expect(async () => {
        await target.focus();
        await expect(target).toBeFocused({ timeout: 500 });
      }).toPass();
      await expect(target).not.toHaveAttribute('aria-selected', 'true');
      await test.step(`${name} ${key}`, async () => {
        await page.keyboard.press(key);
      });
      // The key selects the row first, as a secondary click does, and opens one menu for it.
      await expect(firstItem).toBeVisible();
      await expect(menu).toHaveCount(1);
      await expect(target).toHaveAttribute('aria-selected', 'true');
      if (previous > 0) await expect(row(previous)).not.toHaveAttribute('aria-selected', 'true');
      // Anchored to the row: below it (or above it when it does not fit), at its leading edge, inside the viewport.
      const rowBox = (await target.boundingBox())!,
        itemBox = (await firstItem.boundingBox())!;
      expect(Math.abs(itemBox.x - rowBox.x)).toBeLessThanOrEqual(24);
      expect(itemBox.y >= rowBox.y + rowBox.height - 4 || itemBox.y + itemBox.height <= rowBox.y + 4).toBe(true);
      expect(itemBox.x + itemBox.width).toBeLessThanOrEqual(width);
      // The menu has keyboard focus; Escape closes it and returns focus to the row.
      await expect
        .poll(() => page.evaluate(() => Boolean(document.activeElement?.closest('[data-context-menu="ticket"]'))))
        .toBe(true);
      if (captureDir && key === 'Shift+F10') {
        await mkdir(captureDir, { recursive: true });
        // Capture the settled menu, not its fade-in.
        await expect
          .poll(() =>
            page.evaluate(() => {
              const list = document.querySelector('[data-context-menu="ticket"] [role="menu"]');
              return list ? getComputedStyle(list).opacity : '';
            }),
          )
          .toBe('1');
        await page.screenshot({
          path: `${captureDir}/hs2-qf2d1f-${page.context().browser()?.browserType().name() ?? 'browser'}-${name}.png`,
        });
      }
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await expect(target).toBeFocused();
    }
  }
  // The keyboard path leaves pointer menus armed: a right-click opens at the pointer.
  const target = row(next);
  await target.scrollIntoViewIfNeeded();
  const box = (await target.boundingBox())!,
    point = { x: box.x + Math.min(box.width - 8, 120), y: box.y + box.height / 2 };
  await page.mouse.click(point.x, point.y, { button: 'right' });
  await expect(firstItem).toBeVisible();
  await expect(target).toHaveAttribute('aria-selected', 'true');
  expect(Math.abs((await firstItem.boundingBox())!.x - point.x)).toBeLessThanOrEqual(24);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
});
