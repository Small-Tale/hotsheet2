import { mkdir } from 'node:fs/promises';

import { expect, type Locator, type Page, test } from '@playwright/test';

import { openDemoProject, ticket } from './mobile-project-fixture';

/**
 * HS2-PR3HXJ: Shift+F10 and the context-menu key open the context menu of a focused ticket group header
 * control and a focused saved view in every engine, below the focused control, once. WebKit on macOS (and
 * so the Mac app) sends no keyboard `contextmenu`; Chromium may, and must still open only one menu. Ticket
 * rows have their own spec (`ticket-row-keyboard-menu.spec.ts`, HS2-QF2D1F). Synthetic fixture data only.
 */
const tickets = Array.from({ length: 4 }, (_value, index) => ({
  ...ticket(`HS2-K${String(index + 1)}`, 'started', `Synthetic keyboard menu ticket ${String(index + 1)}`),
  ...(index < 2 ? { group: 'Release planning' } : {}),
}));

/** Press `key` on the focused `control`; one menu opens below it with focus inside, and Escape returns it. */
async function openFromKey(page: Page, control: Locator, menu: Locator, key: string, capture?: string) {
  await control.scrollIntoViewIfNeeded();
  await expect(async () => {
    await control.focus();
    await expect(control).toBeFocused({ timeout: 500 });
  }).toPass();
  await page.keyboard.press(key);
  const item = menu.getByRole('menuitem').first();
  await expect(item).toBeVisible();
  await expect(menu).toHaveCount(1);
  const controlBox = (await control.boundingBox())!,
    itemBox = (await item.boundingBox())!,
    width = page.viewportSize()!.width;
  // Below the control (or above it when it does not fit), lined up with one of its edges, inside the viewport.
  // The group menu opens at the control's leading edge; the saved view menu lines up with the sidebar row's
  // trailing edge until HS2-7JYX6T settles one alignment.
  const menuBox = (await menu.locator('[role="menu"]').first().boundingBox())!;
  expect(
    Math.min(
      Math.abs(menuBox.x - controlBox.x),
      Math.abs(menuBox.x + menuBox.width - (controlBox.x + controlBox.width)),
    ),
  ).toBeLessThanOrEqual(8);
  expect(itemBox.y >= controlBox.y + controlBox.height - 4 || itemBox.y + itemBox.height <= controlBox.y + 4).toBe(
    true,
  );
  expect(itemBox.x + itemBox.width).toBeLessThanOrEqual(width);
  await expect.poll(() => menu.evaluate((node) => node.contains(document.activeElement))).toBe(true);
  const captureDir = process.env.HS2_PR3HXJ_CAPTURE_DIR;
  if (captureDir && capture) {
    await mkdir(captureDir, { recursive: true });
    await expect
      .poll(() =>
        menu.evaluate((node) => {
          const list = node.querySelector('[role="menu"]');
          return list ? getComputedStyle(list).opacity : '';
        }),
      )
      .toBe('1');
    await page.screenshot({
      path: `${captureDir}/hs2-pr3hxj-${page.context().browser()?.browserType().name() ?? 'browser'}-${capture}.png`,
    });
  }
  await page.keyboard.press('Escape');
  // A dismissed menu's commands are gone (the saved view menu's root may stay rendered, closed).
  await expect(item).toBeHidden();
  await expect(control).toBeFocused();
}

test('HS2-PR3HXJ opens group header and saved view menus from the keyboard at the focused control @ci-webkit', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page, false, tickets.length, undefined, undefined, {
    tickets,
    views: [{ id: 'view-mine', name: 'Mine', query: 'status:started' }],
  });
  const frame = page.getByRole('group', { name: 'Release planning group' }),
    toggle = frame.getByRole('button', { name: /Release planning, 2 tickets/ }),
    groupMenu = page.locator('[data-ticket-group-menu="true"]'),
    savedView = page.locator('[data-saved-view-id]').getByRole('button', { name: 'Mine', exact: true }),
    savedViewMenu = page.locator('[data-context-menu="saved-view"]');
  for (const [name, width] of [
    ['wide', 1280],
    ['medium', 940],
    ['narrow', 390],
    ['returned-wide', 1280],
  ] as const) {
    await page.setViewportSize({ width, height: 800 });
    await test.step(`${name}: group header`, async () => {
      await openFromKey(page, toggle, groupMenu, 'Shift+F10', `group-${name}`);
      await openFromKey(page, toggle, groupMenu, 'ContextMenu');
      // The key opened the menu without toggling the group.
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    });
    // Below the wide layout the sidebar folds its saved views away, so they are checked at full width.
    if (width < 1280) continue;
    await test.step(`${name}: saved view`, async () => {
      await openFromKey(page, savedView, savedViewMenu, 'Shift+F10', `saved-view-${name}`);
      await openFromKey(page, savedView, savedViewMenu, 'ContextMenu');
    });
  }
  // The keyboard path leaves pointer menus armed: a right-click on the header opens at the pointer.
  const box = (await toggle.boundingBox())!,
    point = { x: box.x + Math.min(box.width - 8, 80), y: box.y + box.height / 2 };
  await page.mouse.click(point.x, point.y, { button: 'right' });
  const item = groupMenu.getByRole('menuitem').first();
  await expect(item).toBeVisible();
  expect(Math.abs((await item.boundingBox())!.x - point.x)).toBeLessThanOrEqual(24);
  await page.keyboard.press('Escape');
  await expect(groupMenu).toHaveCount(0);
});
