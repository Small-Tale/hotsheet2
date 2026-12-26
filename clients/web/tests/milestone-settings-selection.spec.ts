import { expect, type Page, test } from '@playwright/test';

import { milestoneSettingsCard, openMilestoneSettings } from './milestone-settings-entry';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

/**
 * HS2-S0AC2V: Project Settings › Milestones keeps its cards and its one selected card, which fills the
 * inspector (HS2-JK2XD0). The workspace toolbar's "…" names that selection and opens the selected card's
 * own menu below itself, the same entries a right-click or Shift+F10 opens; at narrow widths the
 * toolbar's overflow menu carries the same route. All data is synthetic.
 */

const progress = {
  members: 0,
  not_started: 0,
  started: 0,
  awaiting_ci: 0,
  finished: 0,
  completed: 0,
  verified: 0,
  dropped: 0,
  unavailable: [],
};

const summary = (id: string, title: string, state: 'open' | 'closed' = 'open') => ({
  id,
  title,
  state,
  named: true,
  duplicate: false,
  rollup: {
    progress,
    health: state === 'closed' ? 'done' : 'on_track',
    overdue: false,
    risk: [],
    clarity: [],
    open_members: [],
  },
});

const MILESTONES = [
  summary('0000000001', 'Public Beta'),
  summary('0000000002', 'Toolchain Upgrade'),
  summary('0000000003', 'Documentation Refresh', 'closed'),
];

async function routeMilestones(page: Page) {
  const pins = new Set<string>();
  const pinWrites: { id: string; pinned: boolean }[] = [];
  const listing = () => ({ milestones: MILESTONES.map(({ id, title }) => ({ id, title })), pinned_ids: [...pins] });
  await page.route(
    (url) => /\/checkouts\/[^/]+\/(?:milestones|milestone-settings)(?:\/|$)/u.test(url.pathname),
    async (route) => {
      const request = route.request(),
        path = new URL(request.url()).pathname;
      const pin = /\/milestone-settings\/([^/]+)\/pin$/u.exec(path);
      if (pin && request.method() === 'PUT') {
        const id = decodeURIComponent(pin[1]!),
          { pinned } = request.postDataJSON() as { pinned: boolean };
        pinWrites.push({ id, pinned });
        if (pinned) pins.add(id);
        else pins.delete(id);
        return route.fulfill({ json: listing() });
      }
      if (/\/milestone-settings$/u.test(path)) return route.fulfill({ json: listing() });
      if (/\/milestones$/u.test(path) && request.method() === 'GET')
        return route.fulfill({ json: { registry: true, time_zone: 'UTC', milestones: MILESTONES } });
      return route.fallback();
    },
  );
  return pinWrites;
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-S0AC2V opens the selected milestone card menu from the workspace toolbar "…" @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const pinWrites = await routeMilestones(page);
  await page.goto('/');
  await openMockedProject(page);
  const region = await openMilestoneSettings(page);
  const card = (id: string) => milestoneSettingsCard(page, id);
  const more = page.getByRole('button', { name: 'More Actions for Selected Milestone' });
  const betaMenu = page.getByRole('menu', { name: 'Actions for Public Beta' });
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-s0ac2v-${browserName}-${name}.png`) });
  await expect(card('0000000001')).toBeVisible();
  await settled(page);

  // Nothing selected: the toolbar "…" names the page's selection and is disabled.
  await expect(more).toBeDisabled();
  await expect(page.getByRole('button', { name: 'More Actions for Selected Tickets' })).toHaveCount(0);

  // Selecting a card enables it, and it opens that card's own menu.
  await card('0000000001').click();
  await expect(card('0000000001')).toHaveAttribute('aria-selected', 'true');
  await expect(more).toBeEnabled();
  await more.click();
  await expect(betaMenu).toBeVisible();
  for (const name of ['Pin', 'Edit…', 'Move Up', 'Move Down', 'Delete…'])
    await expect(betaMenu.getByRole('menuitem', { name, exact: true })).toBeVisible();
  await expect(betaMenu.getByRole('menuitem', { name: 'Move Up', exact: true })).toBeDisabled();
  // The menu opens below the toolbar button, not at the card.
  const [button, menuBox] = [await more.boundingBox(), await betaMenu.boundingBox()];
  expect(menuBox!.y).toBeGreaterThanOrEqual(button!.y + button!.height - 1);
  await settled(page);
  await capture('toolbar-menu-wide');

  // Its entries act on the selected milestone, then focus returns to the toolbar button.
  await betaMenu.getByRole('menuitem', { name: 'Pin', exact: true }).click();
  await expect.poll(() => pinWrites).toEqual([{ id: '0000000001', pinned: true }]);
  await expect(region.getByRole('button', { name: 'Pin Public Beta', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await more.click();
  await expect(betaMenu.getByRole('menuitem', { name: 'Unpin', exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(betaMenu).toBeHidden();
  await expect(more).toBeFocused();

  // Another card selected: the toolbar follows it; Edit… opens the shared Edit Milestone dialog.
  await card('0000000002').click();
  await more.click();
  const toolchain = page.getByRole('menu', { name: 'Actions for Toolchain Upgrade' });
  await expect(toolchain.getByRole('menuitem', { name: 'Move Down', exact: true })).toBeDisabled();
  await toolchain.getByRole('menuitem', { name: 'Edit…', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Edit Milestone' });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('textbox', { name: 'Title' })).toHaveValue('Toolchain Upgrade');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  // A selected closed milestone keeps its toolbar route while the Closed section is collapsed.
  await region.getByRole('button', { name: /Closed Milestones/u }).click();
  await card('0000000003').click();
  await region.getByRole('button', { name: /Closed Milestones/u }).click();
  await expect(card('0000000003')).toBeHidden();
  await more.click();
  const closed = page.getByRole('menu', { name: 'Actions for Documentation Refresh' });
  await expect(closed).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(closed).toBeHidden();

  // Wide to narrow to wide: the cards fit, and at narrow widths the overflow menu carries the route.
  await card('0000000001').click();
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await region.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `milestone settings fit at ${String(width)}px`).toBe(true);
    if (await more.isVisible()) await more.click();
    else {
      await page.getByRole('button', { name: 'More Workspace Controls' }).click();
      await page.getByRole('menuitem', { name: 'Show Selected Milestone Actions…' }).click();
    }
    await expect(betaMenu).toBeVisible();
    await settled(page);
    await capture(`toolbar-menu-${String(width)}`);
    await page.keyboard.press('Escape');
    await expect(betaMenu).toBeHidden();
  }
});

// HS2-S0AC2V: the catalog demo wires the production toolbar route over the production cards and menus.
test('HS2-S0AC2V demos the toolbar route to the selected milestone card menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=milestone-settings');
  const first = page.locator('[data-settings-card-id="0000000001"]').first();
  await first.click();
  await expect(first).toHaveAttribute('aria-selected', 'true');
  // A host's toolbar "…" carries the shared action; the demo has no toolbar, so the test clicks a
  // stand-in inside the wired root at once, before a demo re-render can replace it.
  await page.evaluate(() => {
    const button = document.createElement('button');
    button.type = 'button';
    button.dataset.action = 'open-settings-selection-actions';
    document.querySelector('[data-component="milestone-settings"]')!.parentElement!.append(button);
    button.click();
  });
  await expect(page.getByRole('menu', { name: 'Actions for Public Beta' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu', { name: 'Actions for Public Beta' })).toBeHidden();
});
