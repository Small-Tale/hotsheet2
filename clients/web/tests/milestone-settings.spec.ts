import { expect, type Locator, type Page, test } from '@playwright/test';

import type { MilestoneSettingsListing, MilestoneWrite } from '../src/api';
import { openMockedProject, projectTab } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

type Server = Awaited<ReturnType<typeof realTicketServer>>;
const bridgePath = (server: Server) => `/__hotsheet/project-api/${server.checkoutId}`;
const milestonePath = (server: Server) => `/checkouts/${server.checkoutId}/milestones`;
const settingsPath = (server: Server) => `/checkouts/${server.checkoutId}/milestone-settings`;
const snapshot = (server: Server) => server.request<MilestoneSettingsListing>(settingsPath(server));
const titles = (listing: MilestoneSettingsListing) => listing.milestones.map(({ title }) => title);

async function routeProject(page: Page, server: Server) {
  const apiPath = bridgePath(server);
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    const response = await proxyFetch(route, {
      url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
      headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
    });
    await route.fulfill({ response });
  });
}

async function settings(page: Page) {
  const navigation = page.getByRole('navigation', { name: 'Project Settings' });
  if (!(await navigation.isVisible())) await page.getByLabel('Settings View').click();
  await navigation.getByRole('button', { name: 'Milestones', exact: true }).click();
  return page.getByRole('region', { name: 'Milestones Settings' });
}

/** The Settings cards' titles in their displayed (shared) order, by card identity (HS2-0QGM8S). */
async function displayedOrder(scope: Locator | Page, server: Server) {
  const ids = await scope
    .locator('[data-settings-card-id]')
    .evaluateAll((cards) => cards.map((item) => (item as HTMLElement).dataset.settingsCardId ?? ''));
  const { milestones } = await snapshot(server);
  return ids.map((id) => milestones.find((item) => item.id === id)?.title ?? id);
}

const card = (scope: Locator | Page, title: string) =>
  scope.locator('[data-settings-card-id]').filter({ hasText: title }).first();

/** A card's context menu, opened by a secondary click (HS2-G39B4Y). */
async function cardMenu(page: Page, scope: Locator | Page, title: string) {
  await card(scope, title).click({ button: 'right' });
  const menu = page.getByRole('menu', { name: `Actions for ${title}` });
  await expect(menu).toBeVisible();
  return menu;
}

test('HS2-VNQ4AS keeps personal pins and shared order through real milestone Settings', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(150_000);
  const release = await realTicketServer();
  let second: Server | undefined;
  try {
    const other = (second = await realTicketServer());
    const seed = (server: Server, title: string, day: number) =>
      server
        .request<MilestoneWrite>(milestonePath(server), 'POST', { title, due_on: `2030-01-0${day}` })
        .then(({ milestone }) => milestone);
    const beta = await seed(release, 'Public Beta', 1);
    const tools = await seed(release, 'Toolchain 2.0', 2);
    const login = await seed(release, 'Single Sign-On', 3);
    const docs = await seed(release, 'Documentation Refresh', 4);
    await seed(release, 'Private beta', 5);
    await seed(other, 'Independent milestone', 1);
    for (const server of [release, other]) {
      await routeProject(page, server);
      if (browserName !== 'webkit') await routeProjectChangeSocket(page, server, server.checkoutId);
    }
    if (browserName === 'webkit') {
      await page.routeWebSocket(/.*/, (route) => {
        void route.close();
      });
    }
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: other.root } }));
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) => {
      const server = route.request().postDataJSON().root === other.root ? other : release;
      return route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: server === release ? 'Release planning' : 'Other launch',
          stores: [server.store],
          apiPath: bridgePath(server),
        },
      });
    });
    const capture = (name: string) =>
      page.screenshot({ path: testInfo.outputPath(`milestones-settings-${name}.png`), animations: 'disabled' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const region = await settings(page);
    const pin = (title: string) => region.getByRole('button', { name: `Pin ${title}`, exact: true });
    const order = (server: Server = release) => displayedOrder(region, server);
    const startingOrder = [beta.title, tools.title, login.title, docs.title, 'Private beta'];
    await expect.poll(() => order()).toEqual(startingOrder);
    await expect(region).toContainText('Order is shared across the project. Pins are personal.');
    // The pin toggle sits in each card's top-right corner (HS2-YJSB09).
    await pin(beta.title).click();
    await pin(tools.title).click();
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(async () => [...(await snapshot(release)).pinned_ids].sort()).toEqual([beta.id, tools.id].sort());
    await expect.poll(() => order()).toEqual(startingOrder);
    await capture('1440-light');

    // Each card's menu moves it, beside dragging and Alt+Shift+Arrow (HS2-V89JFR).
    await (await cardMenu(page, region, tools.title)).getByRole('menuitem', { name: 'Move Down' }).click();
    const moved = [beta.title, login.title, tools.title, docs.title, 'Private beta'];
    await expect.poll(() => order()).toEqual(moved);
    await expect.poll(async () => titles(await snapshot(release))).toEqual(moved);
    await (await cardMenu(page, region, beta.title)).getByRole('menuitem', { name: 'Move Down' }).click();
    const keyboardOrder = [login.title, beta.title, tools.title, docs.title, 'Private beta'];
    await expect.poll(async () => titles(await snapshot(release))).toEqual(keyboardOrder);
    await expect(region.getByRole('status')).toContainText('Public Beta moved to position 2 of 5.');

    // HS2-V89JFR: Alt+Shift+Arrow on the focused card moves it, the first key arming the reorder wiring.
    const card = (title: string) => region.locator('[data-settings-card-id]').filter({ hasText: title });
    await expect(card(docs.title)).toHaveAttribute('draggable', 'true');
    await card(docs.title).focus();
    await page.keyboard.press('Alt+Shift+ArrowUp');
    const keyMoved = [login.title, beta.title, docs.title, tools.title, 'Private beta'];
    await expect.poll(() => order()).toEqual(keyMoved);
    await expect.poll(async () => titles(await snapshot(release))).toEqual(keyMoved);
    await expect(card(docs.title)).toBeFocused();
    await expect(region.getByRole('status')).toContainText('Documentation Refresh moved to position 3 of 5.');
    // A pointer drag drops the card before the one it lands on.
    await card('Private beta').dragTo(card(login.title), { targetPosition: { x: 40, y: 4 } });
    const dragged = ['Private beta', login.title, beta.title, docs.title, tools.title];
    await expect.poll(() => order()).toEqual(dragged);
    await expect.poll(async () => titles(await snapshot(release))).toEqual(dragged);
    // The drop clears every drag and insertion marker.
    await expect(region.locator('[data-dragging], [data-drop-position]')).toHaveCount(0);
    await page.mouse.move(1300, 800);
    await capture('1440-dragged');

    await page.route(
      `**${bridgePath(release)}/checkouts/*/milestone-settings/${docs.id}/pin`,
      (route) => route.fulfill({ status: 409, json: { error: 'Pin could not be saved' } }),
      { times: 1 },
    );
    await pin(docs.title).click();
    await expect(region).toContainText('Milestone settings could not be updated');
    await expect(pin(docs.title)).toHaveAttribute('aria-pressed', 'false');
    await region.getByRole('button', { name: 'Retry' }).click();
    await expect.poll(async () => (await snapshot(release)).pinned_ids).toContain(docs.id);
    await pin(docs.title).click();
    await expect.poll(async () => (await snapshot(release)).pinned_ids).not.toContain(docs.id);

    await release.request(`${settingsPath(release)}/order`, 'PATCH', {
      milestone_id: docs.id,
      target_id: login.id,
      placement: 'before',
    });
    const externalOrder = ['Private beta', docs.title, login.title, beta.title, tools.title];
    await expect.poll(() => order()).toEqual(externalOrder);
    await page.reload();
    await settings(page);
    await expect.poll(() => order()).toEqual(externalOrder);
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');

    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(projectTab(page, 'Other launch')).toHaveAttribute('aria-selected', 'true');
    await settings(page);
    await expect.poll(() => order(other)).toEqual(['Independent milestone']);
    await expect(pin('Independent milestone')).toHaveAttribute('aria-pressed', 'false');
    await projectTab(page, 'Release planning').click();
    await settings(page);
    await expect.poll(() => order()).toEqual(externalOrder);
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');

    await page.emulateMedia({ colorScheme: 'dark' });
    for (const [step, width] of [1100, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await expect(region).toBeVisible();
      // HS2-6HP49D: the AI Work Focus section now sits above the milestone list.
      await pin(beta.title).scrollIntoViewIfNeeded();
      await expect(pin(beta.title)).toBeInViewport();
      await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
      await capture(`${step}-${width}-dark`);
      if (width === 390) {
        await (await cardMenu(page, region, beta.title)).getByRole('menuitem', { name: 'Move Down' }).click();
        await expect
          .poll(async () => titles(await snapshot(release)))
          .toEqual(['Private beta', docs.title, login.title, tools.title, beta.title]);
      }
    }
  } finally {
    await Promise.all([release.stop(page), second?.stop()]);
  }
});

test('HS2-81Z203 creates a milestone from Settings with the shipped New Milestone dialog', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await server.request<MilestoneWrite>(milestonePath(server), 'POST', { title: 'Public Beta', due_on: '2030-01-01' });
    await routeProject(page, server);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Release planning',
          stores: [server.store],
          apiPath: bridgePath(server),
        },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const region = await settings(page);
    const order = () => displayedOrder(region, server);
    await expect.poll(order).toEqual(['Public Beta']);
    const create = page.getByRole('button', { name: /^(New )?Milestone…$/u });
    for (const [step, width] of [1440, 760, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect(create).toBeVisible();
      await expect(create).toHaveAttribute('data-action', 'new-milestone');
      await page.screenshot({ path: testInfo.outputPath(`hs2-81z203-${step}-${width}.png`), animations: 'disabled' });
    }
    await expect(create).toHaveText('New Milestone…');
    await create.click();
    const dialog = page.getByRole('dialog', { name: 'New Milestone' });
    await dialog.getByLabel('Title').fill('Future Work');
    await page.screenshot({ path: testInfo.outputPath('hs2-81z203-dialog.png'), animations: 'disabled' });
    await dialog.getByRole('button', { name: 'Create Milestone' }).click();
    await expect(dialog).toHaveCount(0);
    // The new milestone joins the shared order at once, without a change-stream event (sockets are closed).
    await expect.poll(order).toEqual(['Public Beta', 'Future Work']);
    await expect.poll(async () => titles(await snapshot(server))).toEqual(['Public Beta', 'Future Work']);
    await expect(page.getByRole('navigation', { name: 'Project Settings' })).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('hs2-81z203-created.png'), animations: 'disabled' });
  } finally {
    await server.stop(page);
  }
});

test('HS2-ZVFBV6 HS2-G39B4Y HS2-FVA59D edits a milestone card from its menu or by double-click', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const seed = (title: string, day: number) =>
      server.request<MilestoneWrite>(milestonePath(server), 'POST', { title, due_on: `2030-01-0${day}` });
    const { milestone: beta } = await seed('Public Beta', 1);
    await seed('Documentation Refresh', 2);
    await routeProject(page, server);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Release planning',
          stores: [server.store],
          apiPath: bridgePath(server),
        },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const region = await settings(page);
    const order = () => displayedOrder(region, server);
    await expect.poll(order).toEqual(['Public Beta', 'Documentation Refresh']);
    const pin = region.getByRole('button', { name: 'Pin Public Beta', exact: true });
    await pin.click();
    await expect(pin).toHaveAttribute('aria-pressed', 'true');

    // The card menu: Pin/Unpin, Edit…, the order moves, then Delete… (HS2-G39B4Y).
    let menu = await cardMenu(page, region, 'Public Beta');
    await expect(menu.getByRole('menuitem')).toHaveText(['Unpin', 'Edit…', 'Move Up', 'Move Down', 'Delete…']);
    await expect(menu.getByRole('menuitem', { name: 'Move Up' })).toBeDisabled();
    await page.screenshot({ path: testInfo.outputPath('hs2-g39b4y-menu.png'), animations: 'disabled' });
    await menu.getByRole('menuitem', { name: 'Edit…' }).click();
    const dialog = page.getByRole('dialog', { name: 'Edit Milestone' });
    await expect(dialog.getByLabel('Title')).toHaveValue('Public Beta');
    await dialog.getByLabel('Title').fill('Public Beta 2');
    await dialog.getByLabel('Description').fill('Second public beta.');
    await page.screenshot({ path: testInfo.outputPath('hs2-zvfbv6-dialog.png'), animations: 'disabled' });
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    // Settings shows the saved title at once (sockets are closed); pin and order are kept.
    await expect.poll(order).toEqual(['Public Beta 2', 'Documentation Refresh']);
    await expect(region.getByRole('button', { name: 'Pin Public Beta 2', exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    const saved = await server.request<{ milestones: { id: string; title: string; description: string | null }[] }>(
      milestonePath(server),
    );
    expect(saved.milestones.find(({ id }) => id === beta.id)).toMatchObject({
      title: 'Public Beta 2',
      description: 'Second public beta.',
    });

    // Unpin from the menu: the toggle and the menu label follow the saved pin.
    menu = await cardMenu(page, region, 'Public Beta 2');
    await menu.getByRole('menuitem', { name: 'Unpin' }).click();
    await expect(region.getByRole('button', { name: 'Pin Public Beta 2', exact: true })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    await expect.poll(async () => (await snapshot(server)).pinned_ids).toEqual([]);
    menu = await cardMenu(page, region, 'Public Beta 2');
    await expect(menu.getByRole('menuitem').first()).toHaveText('Pin');
    await page.keyboard.press('Escape');

    // Double-click opens the same editor, again after a save (HS2-FVA59D).
    await card(region, 'Documentation Refresh').dblclick();
    await expect(dialog.getByLabel('Title')).toHaveValue('Documentation Refresh');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    // Double-clicking the pin toggle pins and unpins without opening the editor.
    await region.getByRole('button', { name: 'Pin Documentation Refresh', exact: true }).dblclick();
    await expect(dialog).toHaveCount(0);

    // The context-menu key opens the focused card's menu at the card.
    await card(region, 'Documentation Refresh').focus();
    await page.keyboard.press('Shift+F10');
    menu = page.getByRole('menu', { name: 'Actions for Documentation Refresh' });
    await expect(menu).toBeVisible();
    await menu.getByRole('menuitem', { name: 'Delete…' }).click();
    const remove = page.getByRole('alertdialog', { name: 'Delete Milestone' });
    await expect(remove).toBeVisible();
    await remove.getByRole('button', { name: 'Delete Milestone' }).click();
    await expect(remove).toHaveCount(0);
    await expect.poll(order).toEqual(['Public Beta 2']);
    for (const [step, width] of [1440, 760, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect(card(region, 'Public Beta 2')).toBeVisible();
      await page.screenshot({ path: testInfo.outputPath(`hs2-zvfbv6-${step}-${width}.png`), animations: 'disabled' });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-0QGM8S shows milestone cards and inspects the selected one in the right sidebar', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const { milestone: beta } = await server.request<MilestoneWrite>(milestonePath(server), 'POST', {
      title: 'Public Beta',
      due_on: '2030-01-01',
    });
    await server.request<MilestoneWrite>(milestonePath(server), 'POST', { title: 'Future Work' });
    await routeProject(page, server);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Release planning',
          stores: [server.store],
          apiPath: bridgePath(server),
        },
      }),
    );
    const capture = (name: string) =>
      page.screenshot({ path: testInfo.outputPath(`hs2-0qgm8s-${name}.png`), animations: 'disabled' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const region = await settings(page);
    await expect.poll(() => displayedOrder(region, server)).toEqual(['Public Beta', 'Future Work']);
    await expect(region.getByText('Open Milestones', { exact: true })).toBeVisible();
    await expect(card(region, 'Public Beta')).toContainText('Due');
    await expect(card(region, 'Public Beta')).toContainText('No tickets');
    await expect(card(region, 'Future Work')).toContainText('No due date');
    await expect(page.getByText('Select a Milestone to See Its Details', { exact: true })).toBeVisible();
    await capture('1440-empty');

    // The pin toggle does not select its card.
    await region.getByRole('button', { name: 'Pin Public Beta', exact: true }).click();
    await expect(card(region, 'Public Beta')).toHaveAttribute('aria-selected', 'false');
    await card(region, 'Public Beta').click();
    await expect(card(region, 'Public Beta')).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByRole('heading', { name: 'Public Beta', exact: true })).toBeVisible();
    await capture('1440-selected');
    // Enter selects the focused card, as the card grid does everywhere.
    await card(region, 'Future Work').focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('heading', { name: 'Future Work', exact: true })).toBeVisible();
    await expect(card(region, 'Public Beta')).toHaveAttribute('aria-selected', 'false');
    await card(region, 'Public Beta').click();
    await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 1100, 760, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await expect(card(region, 'Public Beta')).toBeVisible();
        await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
        await capture(`${scheme}-${step}-${width}`);
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-VNQ4AS catalog uses the same pin and order controls', async ({ page }) => {
  await page.goto('/ux-demo?component=milestone-settings');
  const pin = page.getByRole('button', { name: 'Pin Documentation Refresh', exact: true });
  await pin.click();
  await expect(pin).toHaveAttribute('aria-pressed', 'true');
  await (await cardMenu(page, page, 'Public Beta')).getByRole('menuitem', { name: 'Move Down' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Public Beta moved to position 2 of 4.' })).toBeVisible();
  await (await cardMenu(page, page, 'Public Beta')).getByRole('menuitem', { name: 'Move Up' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Public Beta moved to position 1 of 4.' })).toBeVisible();
  await card(page, 'Toolchain 2.0').click();
  await expect(card(page, 'Toolchain 2.0')).toHaveAttribute('aria-selected', 'true');
});
