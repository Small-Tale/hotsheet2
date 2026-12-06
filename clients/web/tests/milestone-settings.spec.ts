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

async function dragAfter(page: Page, source: Locator, target: Locator, capture: () => Promise<Buffer>) {
  const from = (await source.boundingBox())!;
  const to = (await target.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  try {
    const x = to.x + to.width / 2;
    const y = to.y + (to.height * 3) / 4;
    await page.mouse.move(x, y, { steps: 8 });
    await page.mouse.move(x + 1, y);
    await expect(target).toHaveAttribute('data-drop-position', 'after');
    await capture();
  } finally {
    await page.mouse.up();
  }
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
    const row = (title: string) => region.getByRole('button', { name: `Reorder ${title}`, exact: true });
    const displayedOrder = () => region.locator('[data-action="show-milestone-order-menu"]').allTextContents();
    const startingOrder = [beta.title, tools.title, login.title, docs.title, 'Private beta'];
    await expect.poll(displayedOrder).toEqual(startingOrder);
    await expect(region).toContainText('Order is shared across the project. Pins are personal.');
    await pin(beta.title).click();
    await pin(tools.title).click();
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(async () => [...(await snapshot(release)).pinned_ids].sort()).toEqual([beta.id, tools.id].sort());
    await expect.poll(displayedOrder).toEqual(startingOrder);
    await capture('1440-light');

    await dragAfter(page, row(tools.title), row(login.title), () => capture('reordering-1440-light'));
    const dragged = [beta.title, login.title, tools.title, docs.title, 'Private beta'];
    await expect.poll(displayedOrder).toEqual(dragged);
    await expect.poll(async () => titles(await snapshot(release))).toEqual(dragged);
    await row(beta.title).focus();
    await row(beta.title).press('Alt+Shift+ArrowDown');
    const keyboardOrder = [login.title, beta.title, tools.title, docs.title, 'Private beta'];
    await expect.poll(async () => titles(await snapshot(release))).toEqual(keyboardOrder);
    await expect(row(beta.title)).toBeFocused();
    await expect(region.getByRole('status')).toContainText('Public Beta moved to position 2 of 5.');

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
    const externalOrder = [docs.title, login.title, beta.title, tools.title, 'Private beta'];
    await expect.poll(displayedOrder).toEqual(externalOrder);
    await page.reload();
    await settings(page);
    await expect.poll(displayedOrder).toEqual(externalOrder);
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');

    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(projectTab(page, 'Other launch')).toHaveAttribute('aria-selected', 'true');
    await settings(page);
    await expect.poll(displayedOrder).toEqual(['Independent milestone']);
    await expect(pin('Independent milestone')).toHaveAttribute('aria-pressed', 'false');
    await projectTab(page, 'Release planning').click();
    await settings(page);
    await expect.poll(displayedOrder).toEqual(externalOrder);
    await expect(pin(beta.title)).toHaveAttribute('aria-pressed', 'true');

    await page.emulateMedia({ colorScheme: 'dark' });
    for (const [step, width] of [1100, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await expect(region).toBeVisible();
      await expect(pin(beta.title)).toBeInViewport();
      await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
      await capture(`${step}-${width}-dark`);
      if (width === 390) {
        await row(beta.title).click();
        await page.getByRole('menuitem', { name: 'Move Down' }).click();
        await expect
          .poll(async () => titles(await snapshot(release)))
          .toEqual([docs.title, login.title, tools.title, beta.title, 'Private beta']);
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
    const displayedOrder = () => region.locator('[data-action="show-milestone-order-menu"]').allTextContents();
    await expect.poll(displayedOrder).toEqual(['Public Beta']);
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
    await expect.poll(displayedOrder).toEqual(['Public Beta', 'Future Work']);
    await expect.poll(async () => titles(await snapshot(server))).toEqual(['Public Beta', 'Future Work']);
    await expect(page.getByRole('navigation', { name: 'Project Settings' })).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('hs2-81z203-created.png'), animations: 'disabled' });
  } finally {
    await server.stop(page);
  }
});

test('HS2-ZVFBV6 edits a milestone from its Settings row with the shipped Edit Milestone dialog', async ({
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
    const displayedOrder = () => region.locator('[data-action="show-milestone-order-menu"]').allTextContents();
    await expect.poll(displayedOrder).toEqual(['Public Beta', 'Documentation Refresh']);
    const pin = region.getByRole('button', { name: 'Pin Public Beta', exact: true });
    await pin.click();
    await expect(pin).toHaveAttribute('aria-pressed', 'true');

    // Click opens the row menu: Edit… first, then the order moves.
    await region.getByRole('button', { name: 'Reorder Public Beta', exact: true }).click();
    const menu = page.getByRole('menu', { name: 'Milestone Actions' }).filter({ visible: true });
    await expect(menu.getByRole('menuitem')).toHaveText(['Edit…', 'Move Up', 'Move Down']);
    await page.screenshot({ path: testInfo.outputPath('hs2-zvfbv6-menu.png'), animations: 'disabled' });
    await menu.getByRole('menuitem', { name: 'Edit…' }).click();
    const dialog = page.getByRole('dialog', { name: 'Edit Milestone' });
    await expect(dialog.getByLabel('Title')).toHaveValue('Public Beta');
    await dialog.getByLabel('Title').fill('Public Beta 2');
    await dialog.getByLabel('Description').fill('Second public beta.');
    await page.screenshot({ path: testInfo.outputPath('hs2-zvfbv6-dialog.png'), animations: 'disabled' });
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    // Settings shows the saved title at once (sockets are closed); pin and order are kept.
    await expect.poll(displayedOrder).toEqual(['Public Beta 2', 'Documentation Refresh']);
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

    // The context menu offers the same Edit… and it works again after a save.
    await region.getByRole('button', { name: 'Reorder Documentation Refresh', exact: true }).click({ button: 'right' });
    await expect(menu.getByRole('menuitem').first()).toHaveText('Edit…');
    await menu.getByRole('menuitem', { name: 'Edit…' }).click();
    await expect(dialog.getByLabel('Title')).toHaveValue('Documentation Refresh');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    for (const [step, width] of [1440, 760, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect(region.getByRole('button', { name: 'Reorder Public Beta 2', exact: true })).toBeVisible();
      await page.screenshot({ path: testInfo.outputPath(`hs2-zvfbv6-${step}-${width}.png`), animations: 'disabled' });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-VNQ4AS catalog uses the same pin and order controls', async ({ page }, testInfo) => {
  await page.goto('/ux-demo?component=milestone-settings');
  const pin = page.getByRole('button', { name: 'Pin Documentation Refresh', exact: true });
  const beta = page.getByRole('button', { name: 'Reorder Public Beta', exact: true });
  const auth = page.getByRole('button', { name: 'Reorder Single Sign-On', exact: true });
  await pin.click();
  await expect(pin).toHaveAttribute('aria-pressed', 'true');
  await dragAfter(page, beta, auth, () => page.screenshot({ path: testInfo.outputPath('catalog-insertion.png') }));
  await expect(page.getByRole('status').filter({ hasText: 'Public Beta moved to position 3 of 4.' })).toBeVisible();
  await beta.focus();
  await beta.press('Alt+Shift+ArrowUp');
  await expect(page.getByRole('status').filter({ hasText: 'Public Beta moved to position 2 of 4.' })).toBeVisible();
  await expect(beta).toBeFocused();
  await beta.click();
  await page.getByRole('menuitem', { name: 'Move Up' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Public Beta moved to position 1 of 4.' })).toBeVisible();
});
