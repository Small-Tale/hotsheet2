import { expect, type Page, test } from '@playwright/test';

import type { RegisteredProject } from '../src/registered-projects-model';
import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

const OPEN = 'web-4c1d2e3f4a5b';
const READ_FAILURE = 'Could not load the project list. The Hot Sheet host is unavailable.';

/**
 * The host-only bridge routes App Settings → Projects uses, as a stateful fixture with the real
 * shapes: GET lists every registered project with `available`, DELETE answers `{ removed: true }`,
 * and removing the project open in a window is refused with 409 and the server's reason.
 */
async function routeRegisteredProjects(page: Page) {
  let list: RegisteredProject[] = [
    { id: 'api-1a2b3c4d5e6f', alias: 'api', root: '/Users/synthetic/Projects/api', available: true },
    { id: OPEN, alias: 'web', root: '/Users/synthetic/Projects/web', available: true },
    {
      id: 'archive-9f8e7d6c5b4a',
      alias: 'archive',
      root: '/Volumes/Synthetic Backup/old clones/a very long folder name that wraps on a phone/archive',
      available: false,
    },
  ];
  const requests: string[] = [];
  let failRead = false;
  await page.route('**/__hotsheet/registered-projects**', async (route) => {
    const request = route.request(),
      url = new URL(request.url());
    requests.push(`${request.method()} ${url.pathname}`);
    if (request.method() === 'GET') {
      if (failRead) {
        failRead = false;
        return route.fulfill({ status: 503, json: { error: 'The Hot Sheet host is unavailable.' } });
      }
      return route.fulfill({ json: list });
    }
    const id = decodeURIComponent(url.pathname.split('/').pop() ?? '');
    if (id === OPEN)
      return route.fulfill({ status: 409, json: { error: 'web is open in a window; close it before removing it.' } });
    list = list.filter((project) => project.id !== id);
    return route.fulfill({ json: { removed: true } });
  });
  return {
    requests,
    failNextRead: () => {
      failRead = true;
    },
  };
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

/** HS2-622N6C: right-clicking a row selects just it and opens the selection menu, whose entry removes it. */
async function remove(page: Page, name: string) {
  const row = page.locator('[data-registered-project]', { hasText: name }).first();
  await row.click({ button: 'right' });
  // The row is the ListItem's own button.
  await expect(row).toHaveAttribute('aria-pressed', 'true');
  const menu = page.getByRole('menu', { name: `Actions for ${name}` });
  await menu.getByRole('menuitem', { name: 'Remove from Hot Sheet' }).click();
  await expect(menu).toBeHidden();
}

async function openProjectsSettings(page: Page) {
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Projects', exact: true }).click();
  return page.locator('[data-component="registered-projects-settings"]');
}

// HS2-R806FZ: App Settings → Projects lists every registered project, marks a missing folder, refuses
// to remove a project open in a window, and removes another, through the shipped settings parent.
test('HS2-SWDSPZ toasts removal results in App Settings → Projects', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const { requests } = await routeRegisteredProjects(page);
  const settings = await openProjectsSettings(page);
  const toast = page.locator('[data-app-toast]');

  await expect(page.locator('[data-component="settings-workspace"]')).toHaveAttribute(
    'data-settings-category',
    'projects',
  );
  await expect(settings.getByRole('heading', { name: 'Projects' })).toBeVisible();
  const rows = settings.locator('[data-registered-project]');
  await expect(rows).toHaveCount(3);
  // Sorted by name; only the missing folder carries the badge and the folder-x icon.
  await expect(rows.nth(0)).toContainText('api');
  await expect(rows.nth(1)).toContainText('archive');
  await expect(rows.nth(1)).toContainText('Folder Missing');
  await expect(rows.nth(1)).toHaveAttribute('data-project-available', 'false');
  await expect(
    rows.nth(1).locator('svg.lucide-folder-x, [data-lucide="folder-x"], [data-icon="folder-x"]'),
  ).toHaveCount(1);
  await expect(rows.nth(0)).not.toContainText('Folder Missing');
  await expect(rows.nth(2)).toContainText('/Users/synthetic/Projects/web');
  expect(requests).toEqual(['GET /__hotsheet/registered-projects']);
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-r806fz-projects-wide.png') });

  // Medium and narrow widths keep every row, including the missing folder, readable and inside the
  // workspace; then back to wide.
  for (const width of [820, 390]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    await expect(rows).toHaveCount(3);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `projects settings fits at ${String(width)}px`).toBe(true);
    await settings.screenshot({ path: test.info().outputPath(`hs2-r806fz-projects-${String(width)}.png`) });
  }
  // On the phone, a project open in a window is refused, stays listed, and explains how to recover.
  await remove(page, 'web');
  await expect(settings.getByRole('alert')).toHaveText('web is open in a window; close it before removing it.');
  await expect(toast).toHaveText('Could not remove the project. web is open in a window; close it before removing it.');
  await expect(rows).toHaveCount(3);
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-swdspz-refused-phone.png') });

  await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
  await expect(toast).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 860 });
  await settled(page);
  await expect(settings.getByRole('alert')).toHaveText('web is open in a window; close it before removing it.');

  // Removing the missing archive clears the inline refusal, reloads, and drops the row.
  await remove(page, 'archive');
  await expect(toast).toHaveText('archive removed from Hot Sheet.');
  await expect(rows).toHaveCount(2);
  await expect(settings.getByRole('alert')).toHaveCount(0);
  await expect(settings.getByText('Folder Missing')).toHaveCount(0);
  expect(requests).toEqual([
    'GET /__hotsheet/registered-projects',
    `DELETE /__hotsheet/registered-projects/${OPEN}`,
    'DELETE /__hotsheet/registered-projects/archive-9f8e7d6c5b4a',
    'GET /__hotsheet/registered-projects',
  ]);
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-swdspz-removed-wide.png') });

  // HS2-622N6C: no row carries its own "…".
  await expect(settings.getByRole('button', { name: /^Actions for / })).toHaveCount(0);
  await expect(rows).toHaveCount(2);
});

// HS2-622N6C: Projects rows select like any desktop list, and the selection's Remove from Hot Sheet opens
// from the workspace toolbar's "…", Shift+F10 on a focused row, and right-click, through the shipped parent.
test('HS2-622N6C selects projects and removes several from the toolbar "…"', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const { requests } = await routeRegisteredProjects(page);
  const settings = await openProjectsSettings(page);
  const rows = settings.locator('[data-registered-project]'),
    toast = page.locator('[data-app-toast]'),
    more = page.getByRole('button', { name: 'More Actions for Selected Projects' });
  const row = (name: string) => rows.filter({ hasText: name }).first(),
    control = row;
  await expect(rows).toHaveCount(3);
  // Nothing is selected, so the toolbar's "…" waits.
  await expect(more).toBeDisabled();

  await control('api').click();
  await expect(control('api')).toHaveAttribute('aria-pressed', 'true');
  await expect(more).toBeEnabled();
  // Shift-click extends to archive; Cmd/Ctrl-click toggles web in and back out.
  await control('archive').click({ modifiers: ['Shift'] });
  await control('web').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(settings.locator('[data-registered-project][aria-pressed="true"]')).toHaveCount(3);
  await control('web').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(control('web')).toHaveAttribute('aria-pressed', 'false');
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-622n6c-two-selected-wide.png') });

  // Shift+F10 on a selected row keeps the selection and names it.
  await control('archive').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Projects' });
  await expect(several.getByRole('menuitem', { name: 'Remove 2 Projects from Hot Sheet' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // The toolbar's "…" opens the same menu below itself; its entry removes both, with one toast.
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-622n6c-toolbar-menu-wide.png') });
  await several.getByRole('menuitem', { name: 'Remove 2 Projects from Hot Sheet' }).click();
  await expect(toast).toHaveText('2 projects removed from Hot Sheet.');
  await expect(rows).toHaveCount(1);
  await expect(row('web')).toBeVisible();
  // The removed projects leave the selection, so the toolbar's "…" waits again.
  await expect(more).toBeDisabled();
  expect(requests).toEqual([
    'GET /__hotsheet/registered-projects',
    'DELETE /__hotsheet/registered-projects/api-1a2b3c4d5e6f',
    'DELETE /__hotsheet/registered-projects/archive-9f8e7d6c5b4a',
    'GET /__hotsheet/registered-projects',
  ]);

  // Wide to narrow to wide keeps the remaining row inside the workspace.
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `projects settings fits at ${String(width)}px`).toBe(true);
  }
});

test('HS2-SWDSPZ keeps list errors inline before and after a removal', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const host = await routeRegisteredProjects(page);
  host.failNextRead();
  const settings = await openProjectsSettings(page);
  const alert = settings.getByRole('alert'),
    rows = settings.locator('[data-registered-project]'),
    toast = page.locator('[data-app-toast]');
  await expect(alert).toHaveText(READ_FAILURE);
  await expect(toast.filter({ hasText: READ_FAILURE })).toHaveCount(0);
  await expect(rows).toHaveCount(0);
  await expect(settings.getByText('No projects are registered.')).toHaveCount(0);
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-swdspz-first-read-error-wide.png') });

  await page.getByRole('button', { name: 'Notifications', exact: true }).click();
  await page.getByRole('button', { name: 'Projects', exact: true }).click();
  await expect(rows).toHaveCount(3);
  await expect(alert).toHaveCount(0);
  await page.setViewportSize({ width: 820, height: 860 });

  host.failNextRead();
  await remove(page, 'archive');
  await expect(toast).toHaveText('archive removed from Hot Sheet.');
  await expect(alert).toHaveText(READ_FAILURE);
  await expect(rows).toHaveCount(3);
  await settled(page);
  await page.screenshot({ path: test.info().outputPath('hs2-swdspz-removed-with-read-error-medium.png') });
});

// HS2-2EHATQ: at narrow widths the toolbar "…" folds into More Workspace Controls, whose Show Selected
// Projects Actions… entry opens the selection menu anchored below that button, not at the window's
// top-left corner (the entry it was chosen from has closed by then). On the shipped parent.
test('HS2-2EHATQ anchors the selection menu opened from the narrow overflow to its trigger @ci-webkit', async ({
  page,
  browserName,
}) => {
  // Open the page wide, where its category button shows, then narrow to fold the toolbar "…".
  await page.setViewportSize({ width: 1280, height: 844 });
  await installTerminalFixture(page);
  await routeRegisteredProjects(page);
  const settings = await openProjectsSettings(page);
  const rows = settings.locator('[data-registered-project]');
  await expect(rows).toHaveCount(3);
  await rows.filter({ hasText: 'api' }).first().click();
  await rows
    .filter({ hasText: 'archive' })
    .first()
    .click({ modifiers: ['Shift'] });
  await expect(settings.locator('[data-registered-project][aria-pressed="true"]')).toHaveCount(2);
  const overflow = page.getByRole('button', { name: 'More Workspace Controls' }),
    more = page.getByRole('button', { name: 'More Actions for Selected Projects' }),
    menu = page.getByRole('menu', { name: 'Actions for 2 Selected Projects' });
  // 390 px folds the toolbar "…" into the overflow; 820 px shows it, and its menu stays anchored after
  // narrowing and widening again.
  for (const width of [390, 820, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await settled(page);
    const opener = width === 390 ? overflow : more;
    await opener.click();
    if (width === 390) await page.getByRole('menuitem', { name: 'Show Selected Projects Actions…' }).click();
    await expect(menu.getByRole('menuitem', { name: 'Remove 2 Projects from Hot Sheet' })).toBeVisible();
    await settled(page);
    const trigger = await opener.boundingBox(),
      box = await menu.boundingBox();
    if (!trigger || !box) throw new Error('the menu button and the selection menu both render');
    // Below the trigger (it fits there): the menu's top meets the trigger's bottom, trailing edges aligned.
    expect(Math.abs(box.y - (trigger.y + trigger.height)), `menu top at ${String(width)}px`).toBeLessThan(12);
    expect(Math.abs(box.x + box.width - (trigger.x + trigger.width)), `menu end at ${String(width)}px`).toBeLessThan(
      12,
    );
    await page.screenshot({
      path: test.info().outputPath(`hs2-2ehatq-${browserName}-overflow-menu-${String(width)}.png`),
    });
    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
  }
});
