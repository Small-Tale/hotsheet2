import { mkdir } from 'node:fs/promises';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMilestoneSettings } from './milestone-settings-entry';
import { openDemoProject, ticket } from './mobile-project-fixture';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

/**
 * HS2-PR3HXJ: Shift+F10 and the context-menu key open the context menu of a focused ticket group header
 * control and a focused saved view in every engine, below the focused control, once. WebKit on macOS (and
 * so the Mac app) sends no keyboard `contextmenu`; Chromium may, and must still open only one menu. Ticket
 * rows have their own spec (`ticket-row-keyboard-menu.spec.ts`, HS2-QF2D1F). HS2-HAE492 adds attachment rows
 * and media chips, milestone inspector cards, terminal visibility group tabs and Workspace Grid terminal
 * tiles, each through the shipped app. Synthetic fixture data only.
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
  // Below the control (or above it when it does not fit), at its leading edge, inside the viewport. HS2-7JYX6T,
  // HS2-QN9PAV: the saved view row starts 8 px from the viewport edge, inside Kerf's 10 px popup padding; its
  // box-anchored menu stays at the leading edge (shifted those 2 px), never flipped a whole menu width to the
  // row's trailing edge (KF-449TPE).
  const menuBox = (await menu.locator('[role="menu"]').first().boundingBox())!;
  // A control too close to the trailing viewport edge (an attachment row's More Actions button) has no room for
  // a leading-edge menu, so Kerf ends the menu at the control's trailing edge instead (HS2-HAE492).
  if (controlBox.x + menuBox.width <= width - 10) expect(Math.abs(menuBox.x - controlBox.x)).toBeLessThanOrEqual(4);
  else expect(Math.abs(menuBox.x + menuBox.width - (controlBox.x + controlBox.width))).toBeLessThanOrEqual(4);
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

test('HS2-HAE492 opens attachment row and media chip menus from the keyboard @ci-webkit', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  // Registered after the fixture's catch-all, so it answers first: the ticket carries one file and one image.
  const svg =
    '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#2d73da"/></svg>';
  await page.route('**/checkouts/demo-checkout/tickets/git-local%3AHS2-M1**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (route.request().method() !== 'GET') return route.fallback();
    if (path.endsWith('/attachments/A-IMAGE')) return route.fulfill({ contentType: 'image/svg+xml', body: svg });
    if (!path.endsWith('/git-local%3AHS2-M1')) return route.fallback();
    return route.fulfill({
      json: {
        store: 'git-local',
        ...ticket('HS2-M1', 'started', 'Synthetic attachment ticket'),
        category: 'bug',
        priority: 'default',
        details: '',
        blocked_reason: null,
        notes: [],
        attachments: [
          { id: 'A-FILE', filename: 'synthetic-notes.txt', created_at: '2026-09-11T00:01:00Z' },
          { id: 'A-IMAGE', filename: 'synthetic-shot.svg', created_at: '2026-09-11T00:02:00Z' },
        ],
        created_at: '2026-09-01T00:00:00Z',
        updated_at: '2026-09-14T00:00:00Z',
        concurrency_token: 't1',
      },
    });
  });
  await page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]').click();
  const rail = page.locator('#app-right-rail');
  await rail.getByRole('tab', { name: /Attachments/ }).click();
  const surface = rail.locator('[data-component="ticket-attachments"]'),
    menu = page.locator('[data-context-menu="attachment"]'),
    // The row itself is not a tab stop: its More Actions button is, and the key there opens the row's menu.
    rowButton = surface
      .locator('[data-component="ticket-attachment-item"][data-attachment-name="synthetic-notes.txt"]')
      .getByRole('button', { name: 'More Actions for synthetic-notes.txt' }),
    chip = surface.getByRole('button', { name: /^Open synthetic-shot\.svg in media gallery/ });
  await test.step('file row', async () => {
    await openFromKey(page, rowButton, menu, 'Shift+F10');
    await openFromKey(page, rowButton, menu, 'ContextMenu');
  });
  await test.step('media chip', async () => {
    await openFromKey(page, chip, menu, 'Shift+F10');
    await openFromKey(page, chip, menu, 'ContextMenu');
    // The key opened the menu, not the gallery.
    await expect(page.locator('[data-component="attachment-gallery"]')).toHaveCount(0);
  });
});

test('HS2-HAE492 opens a milestone inspector card menu from the keyboard @ci-webkit', async ({ page }) => {
  test.setTimeout(150_000);
  const server = await realTicketServer(),
    checkout = `/checkouts/${server.checkoutId}`,
    apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<{ milestone: { id: string } }>(`${checkout}/milestones`, 'POST', {
      title: 'Keyboard Release',
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Sign the installer' }),
      blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title: 'Publish the release notes',
        milestone: milestone.id,
        blocked_by: [blocker.id],
      });
    await page.setViewportSize({ width: 1440, height: 900 });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Keyboard menus', stores: [server.store], apiPath },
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
    await page.goto('/');
    await openMockedProject(page);
    await openMilestoneSettings(page);
    await page.locator(`[data-settings-card-id="${milestone.id}"]`).click();
    const card = page
        .getByRole('listbox', { name: 'Blocked Tickets' })
        .getByRole('option', { name: `${blocked.slug}: ${blocked.title}` }),
      menu = page.locator('[data-context-menu="ticket"]');
    await expect(card).toBeVisible();
    await openFromKey(page, card, menu, 'Shift+F10');
    await openFromKey(page, card, menu, 'ContextMenu');
    // The card's own ticket menu: Duplicate is disabled there (HS2-9WXBGF).
    await card.focus();
    await page.keyboard.press('Shift+F10');
    await expect(menu.getByRole('menuitem', { name: 'Duplicate ticket' })).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(card).toBeFocused();
  } finally {
    await server.stop(page);
  }
});

const GRID_TERMINALS = [
  { id: 'demo-shell', alive: true, busy: false, cwd: '/work/demo' },
  { id: 'demo-agent', alive: true, busy: false, cwd: '/work/demo' },
];

test('HS2-HAE492 opens terminal visibility group and Workspace Grid tile menus from the keyboard @ci-webkit', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openDemoProject(page, true, 1, GRID_TERMINALS);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const grid = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = grid.locator('[data-component="terminal-tile"][data-terminal-key="demo-checkout:demo-shell"]'),
    tileMenu = page.locator('[data-context-menu="terminal"]');
  await test.step('terminal tile', async () => {
    await expect(tile).toHaveAttribute('tabindex', '0');
    await openFromKey(page, tile, tileMenu, 'Shift+F10');
    await openFromKey(page, tile, tileMenu, 'ContextMenu');
    // The key opened the tile's menu, not the magnified terminal.
    await expect(grid.locator('[data-component="terminal-tile"][data-magnified="true"]')).toHaveCount(0);
  });
  await test.step('visibility group tab', async () => {
    await page.getByRole('button', { name: 'Manage workspace visibility' }).click();
    const dialog = page.locator('[data-terminal-visibility-dialog]');
    await expect(dialog).toHaveAttribute('open', '');
    await dialog.getByRole('button', { name: 'Add Visibility Group' }).click();
    const nameDialog = page.locator('[data-terminal-visibility-name-dialog]');
    await nameDialog.getByRole('textbox', { name: 'Group Name' }).fill('Agents');
    await nameDialog.getByRole('button', { name: 'Add' }).click();
    const group = dialog.locator('[data-visibility-group-id]').filter({ hasText: 'Agents' }),
      groupMenu = page.locator('[data-context-menu="terminal-visibility-group"]');
    await expect(group).toHaveAttribute('data-selected', 'true');
    // The selected group's tab button is the tab stop inside the Kerf TabBarItem root.
    const tab = group.getByRole('tab', { name: 'Agents' });
    await openFromKey(page, tab, groupMenu, 'Shift+F10');
    await openFromKey(page, tab, groupMenu, 'ContextMenu');
    // Escape closed only the menu: the visibility dialog stays open.
    await expect(dialog).toHaveAttribute('open', '');
  });
});

const permissionRules = ['git status --short', 'npm run lint'].map((action, index) => ({
  project: 'checkout:demo-checkout',
  tool: 'Bash',
  action: `hmac-sha256:v2:synthetic:${String(index).repeat(64)}`,
  exact_action: action,
  decision: 'allow',
  scope: 'always',
  match_type: 'exact',
}));

/**
 * HS2-8TRCA6: Shift+F10 and the context-menu key on a remembered permission answer (HS2-XT3BA1 moved its
 * registration onto `wireKeyboardContextMenu`) select that row first, open its menu once at the row, and
 * Escape returns focus to the row's select control.
 */

test('HS2-8TRCA6 selects a permission rule row and opens its one menu from the keyboard @ci-webkit', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/permissions/rules', (route) => route.fulfill({ json: permissionRules }));
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Permissions', exact: true }).click();
  const remembered = page.locator('[data-component="permission-rules-settings"]'),
    rows = remembered.locator('[data-permission-rule]'),
    first = rows.nth(0),
    second = rows.nth(1),
    control = second.locator('[data-action="select-permission-rule-row"]'),
    openMenus = page.locator('[data-permission-rule-menu] [role="menu"]:visible');
  await expect(rows).toHaveCount(2);
  for (const key of ['Shift+F10', 'ContextMenu']) {
    await test.step(key, async () => {
      // Start from the other row selected, so the key has to move the selection before the menu opens.
      await first.locator('[data-action="select-permission-rule-row"]').click();
      await expect(first).toHaveAttribute('data-rule-selected', 'true');
      await expect(second).not.toHaveAttribute('data-rule-selected', 'true');
      await expect(async () => {
        await control.focus();
        await expect(control).toBeFocused({ timeout: 500 });
      }).toPass();
      await page.keyboard.press(key);
      await expect(second).toHaveAttribute('data-rule-selected', 'true');
      await expect(first).not.toHaveAttribute('data-rule-selected', 'true');
      const menu = second.locator('[data-permission-rule-menu]'),
        item = menu.getByRole('menuitem').first();
      await expect(item).toBeVisible();
      // One menu, the focused row's, even when Chromium also echoes the key as a `contextmenu` event.
      await expect(openMenus).toHaveCount(1);
      await expect(page.getByRole('menu')).toHaveCount(1);
      // At the row: 20 px inside the control's top-left corner, or flipped to end there when it does not fit below.
      const controlBox = (await control.boundingBox())!,
        menuBox = (await menu.locator('[role="menu"]').boundingBox())!,
        anchorY = controlBox.y + 20;
      expect(Math.abs(menuBox.x - (controlBox.x + 20))).toBeLessThanOrEqual(12);
      expect(Math.abs(menuBox.y - anchorY) <= 12 || Math.abs(menuBox.y + menuBox.height - anchorY) <= 12).toBe(true);
      await expect.poll(() => menu.evaluate((node) => node.contains(document.activeElement))).toBe(true);
      await page.keyboard.press('Escape');
      await expect(item).toBeHidden();
      await expect(openMenus).toHaveCount(0);
      await expect(control).toBeFocused();
    });
  }
});
