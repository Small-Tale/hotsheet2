import { expect, type Page, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openDemoProject } from './mobile-project-fixture';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-8VAEM7: Settings › Commands rows join the shared settings selection (HS2-JK2XD0). No row has its own
 * "…"; right-click, Shift+F10 and the workspace toolbar's "…" open one selection menu, Delete N Commands
 * removes several at once and the selection moves to the next command, and double-click still edits. On
 * the shipped parent, Chromium and WebKit.
 */

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-8VAEM7 selects commands, opens the selection menu from the keyboard and the toolbar, and deletes several @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await openDemoProject(page, false, 1, undefined, undefined, {
    commands: [
      { id: 'lint', title: 'Lint project', kind: 'shell', command: 'npm run lint', cwd: '/work/demo' },
      { id: 'test', title: 'Test project', kind: 'shell', command: 'npm test', cwd: '/work/demo' },
      { id: 'build', title: 'Build project', kind: 'shell', command: 'npm run build', cwd: '/work/demo' },
      { id: 'ship', title: 'Ship project', kind: 'shell', command: 'npm run ship', cwd: '/work/demo' },
    ],
  });
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Commands', exact: true }).click();
  const editor = page.locator('[data-component="command-settings-editor"]');
  const row = (title: string) => editor.locator('.command-settings-editor__row', { hasText: title });
  const pressed = editor.locator('.command-settings-editor__row[aria-pressed="true"]');
  const more = page.getByRole('button', { name: 'More Actions for Selected Commands' });
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-8vaem7-${browserName}-${name}.png`) });
  await expect(row('Ship project')).toBeVisible();
  await settled(page);

  // No row carries its own "…".
  await expect(editor.getByRole('button', { name: /^Actions for / })).toHaveCount(0);

  // Plain click, Shift-click range, Cmd/Ctrl-click toggle.
  await row('Lint project').click();
  await expect(row('Lint project')).toHaveAttribute('aria-pressed', 'true');
  await expect(more).toBeEnabled();
  await row('Build project').click({ modifiers: ['Shift'] });
  await expect(pressed).toHaveCount(3);
  await row('Test project').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(row('Test project')).toHaveAttribute('aria-pressed', 'false');
  await settled(page);
  await capture('two-selected-wide');

  // Shift+F10 on a selected row keeps both and offers the batch delete.
  await row('Build project').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Commands' });
  await expect(several.getByRole('menuitem', { name: 'Delete 2 Commands' })).toBeVisible();
  await expect(several.getByRole('menuitem', { name: 'Edit' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // A right-click on an unselected row selects just it; Edit opens its editor.
  await row('Ship project').click({ button: 'right' });
  const ship = page.getByRole('menu', { name: 'Actions for Ship project' });
  await expect(ship.getByRole('menuitem', { name: 'Delete' })).toBeVisible();
  await ship.getByRole('menuitem', { name: 'Edit' }).click();
  const dialog = page.locator('#command-editor-dialog');
  await expect(dialog.getByLabel('Button Label')).toHaveValue('Ship project');
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(pressed).toHaveCount(1);

  // Double-click still edits.
  await row('Test project').dblclick();
  await expect(dialog.getByLabel('Button Label')).toHaveValue('Test project');
  await dialog.getByRole('button', { name: 'Done' }).click();

  // The toolbar's "…" opens the selection menu; Delete 2 Commands removes both and the next command
  // becomes the selection.
  await row('Lint project').click();
  await row('Build project').click({ modifiers: [await settingsSelectionModifier(page)] });
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  await several.getByRole('menuitem', { name: 'Delete 2 Commands' }).click();
  await expect(editor.locator('.command-settings-editor__row')).toHaveCount(2);
  await expect(row('Lint project')).toHaveCount(0);
  await expect(row('Build project')).toHaveCount(0);
  await expect(pressed).toHaveCount(1);
  await expect(row('Test project')).toHaveAttribute('aria-pressed', 'true');
  // The menu the delete came from stays closed; it does not reopen for the newly selected command.
  await expect(page.getByRole('menu', { name: 'Actions for Test project' })).toHaveCount(0);

  // Wide to narrow to wide keeps the list inside the workspace.
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await editor.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `command settings fit at ${String(width)}px`).toBe(true);
    await capture(`selected-${String(width)}`);
  }
});

// HS2-8VAEM7: the catalog demo wires the production selection over the production editor.
test('HS2-8VAEM7 demos selectable commands and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=command-settings-editor');
  const editor = page.locator('[data-component="command-settings-editor"][data-load-state="ready"]').first();
  const verify = editor.locator('.command-settings-editor__row', { hasText: 'Verify project' });
  await verify.click({ button: 'right' });
  await expect(verify).toHaveAttribute('aria-pressed', 'true');
  const menu = page.getByRole('menu', { name: 'Actions for Verify project' });
  await expect(menu.getByRole('menuitem', { name: 'Edit' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
});
