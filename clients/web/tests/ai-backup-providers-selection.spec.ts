import { expect, type Page, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

/**
 * HS2-ZXPBRX: Project Settings › AI tools › Backup AI Providers rows select like any settings list
 * (HS2-JK2XD0). No row has its own "…"; right-click, Shift+F10 and the workspace toolbar's "…" open one
 * selection menu whose Remove drops one backup or several in one save, removed rows leave the selection,
 * Alt+Shift+Arrow still reorders, and Add Backup Provider… is the workspace toolbar pill.
 */

const tool = (id: string, display_name: string) => ({
  id,
  display_name,
  models: [{ id: `${id}-model`, label: `${display_name} Model`, effort_levels: ['low', 'high'] }],
  default_model: `${id}-model`,
  default_effort: 'low',
  actions: ['change_model', 'change_effort'],
});
const TOOLS = [tool('codex', 'Codex'), tool('claude', 'Claude'), tool('gemini', 'Gemini'), tool('qwen', 'Qwen')];

async function routeAi(page: Page) {
  const state = {
    defaults: { tool: 'codex', fallback_tools: ['claude', 'gemini', 'qwen'] } as Record<string, unknown>,
  };
  const saves: unknown[] = [];
  await page.route(
    (url) => url.pathname.endsWith('/ai-tools') || url.pathname.endsWith('/ai-settings'),
    async (route) => {
      const request = route.request();
      if (request.url().includes('/ai-tools')) return route.fulfill({ json: TOOLS });
      if (request.method() === 'PUT') {
        state.defaults = request.postDataJSON() as Record<string, unknown>;
        saves.push(state.defaults);
      }
      return route.fulfill({ json: state.defaults });
    },
  );
  return saves as { fallback_tools?: string[] }[];
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-ZXPBRX selects backups, opens the selection menu from the keyboard and the toolbar, and removes several @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const saves = await routeAi(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: /AI tools/ }).click();
  const section = page
    .locator('[data-component="ai-tool-settings"]')
    .getByRole('region', { name: 'Backup AI Providers' });
  const rows = section.locator('[data-ai-backup]');
  const row = (name: string) => rows.filter({ hasText: name });
  const more = page.getByRole('button', { name: 'More Actions for Selected Backup Providers' });
  const pill = page.getByRole('button', { name: /^(Add )?Backup Provider…$/ });
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-zxpbrx-${browserName}-${name}.png`) });
  await expect(rows).toHaveCount(3);
  await settled(page);

  // No row "…" and no header "+"; every provider is used, so the pill is disabled.
  await expect(section.getByRole('button', { name: /^Actions for / })).toHaveCount(0);
  await expect(pill).toBeDisabled();
  await expect(more).toBeDisabled();

  // Plain click, Shift range, Cmd/Ctrl toggle.
  await row('Claude').click();
  await expect(row('Claude')).toHaveAttribute('aria-pressed', 'true');
  await row('Qwen').click({ modifiers: ['Shift'] });
  await expect(section.locator('[data-ai-backup][aria-pressed="true"]')).toHaveCount(3);
  await row('Gemini').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(row('Gemini')).toHaveAttribute('aria-pressed', 'false');
  await settled(page);
  await capture('two-selected-wide');

  // Shift+F10 on a selected row keeps both.
  await row('Qwen').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Backup Providers' });
  await expect(several.getByRole('menuitem', { name: 'Remove 2 Backup Providers' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // Alt+Shift+ArrowUp still moves the focused row in the order tried.
  await row('Qwen').click();
  // WebKit does not focus a clicked button.
  await row('Qwen').focus();
  await page.keyboard.press('Alt+Shift+ArrowUp');
  await expect.poll(() => saves.at(-1)?.fallback_tools).toEqual(['claude', 'qwen', 'gemini']);
  await row('Claude').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(section.locator('[data-ai-backup][aria-pressed="true"]')).toHaveCount(2);

  // The toolbar's "…" opens the same menu; one save removes both, and they leave the selection.
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  const before = saves.length;
  await several.getByRole('menuitem', { name: 'Remove 2 Backup Providers' }).click();
  await expect.poll(() => saves.at(-1)?.fallback_tools).toEqual(['gemini']);
  expect(saves.length).toBe(before + 1);
  await expect(rows).toHaveCount(1);
  await expect(more).toBeDisabled();

  // Providers are left to add: the pill opens Add Backup Provider.
  await expect(pill).toBeEnabled();
  await pill.click();
  const dialog = page.locator('[data-ai-backup-dialog]');
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();

  // Wide to narrow to wide keeps the settings inside the workspace.
  await row('Gemini').click();
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await page
      .locator('[data-component="ai-tool-settings"]')
      .evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `AI tools settings fit at ${String(width)}px`).toBe(true);
    await capture(`selected-${String(width)}`);
  }
});

// HS2-ZXPBRX: the catalog demo wires the production selection over the production component.
test('HS2-ZXPBRX demos selectable backups and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ai-tool-settings');
  const qwen = page.locator('[data-ai-backup="qwen"]').first();
  await qwen.click({ button: 'right' });
  await expect(qwen).toHaveAttribute('aria-pressed', 'true');
  const menu = page.getByRole('menu', { name: 'Actions for Qwen' });
  await expect(menu.getByRole('menuitem', { name: 'Remove' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
});
