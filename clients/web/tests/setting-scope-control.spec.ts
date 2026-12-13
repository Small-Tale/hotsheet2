import { expect, test } from '@playwright/test';

/**
 * HS2-8D5S9E: the settings scope chip in the UX demo, driven through its production wiring and the
 * production move and reset plans. The settings views adopt it in HS2-KGAA88.
 */
test('the settings scope chip moves a setting between scopes and resets it', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=setting-scope-control');
  const interactive = page.locator('[data-setting-key="auto_group_new_tickets"]').first();
  const chip = interactive.getByRole('button', { name: /^Group new tickets Storage: / });
  await expect(chip).toHaveAccessibleName('Group new tickets Storage: Only on studio-mac');
  await expect(interactive).toContainText('Overrides Shared with project (Off)');
  await page.screenshot({ path: test.info().outputPath('hs2-8d5s9e-states-1280.png'), fullPage: true });

  // The menu offers each allowed scope with where it is stored; the current one is checked.
  await chip.click();
  const menu = page.getByRole('menu');
  await expect(menu.getByRole('menuitemradio', { name: 'Only on studio-mac' })).toBeChecked();
  await expect(menu.getByRole('menuitemradio')).toHaveCount(3);
  await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveCount(1);
  await expect(menu).toContainText('.hotsheet2/settings.json, committed');
  // The menu fades in; capture it settled.
  await menu.evaluate((node) =>
    // A cancelled motion rejects `finished` (HS2-BJ4H04).
    Promise.all(node.getAnimations({ subtree: true }).map((animation) => animation.finished.catch(() => undefined))),
  );
  await page.screenshot({ path: test.info().outputPath('hs2-8d5s9e-menu-1280.png') });
  // Moving it wider removes the narrower value, so the new scope supplies it.
  await menu.getByText('Shared with project', { exact: true }).click();
  await expect(chip).toHaveAccessibleName('Group new tickets Storage: Shared with project');
  await expect(interactive).not.toContainText('Overrides');

  // Moving it narrower keeps the shared value, which it now overrides; Reset removes the override.
  await chip.click();
  await expect(menu.getByRole('menuitemradio', { name: 'Shared with project' })).toBeChecked();
  await menu.getByRole('menuitemradio', { name: 'Only on studio-mac' }).click();
  await expect(chip).toHaveAccessibleName('Group new tickets Storage: Only on studio-mac');
  await expect(interactive).toContainText('Overrides Shared with project');
  await interactive.getByRole('button', { name: 'Reset Group new tickets to Shared with project' }).click();
  await expect(chip).toHaveAccessibleName('Group new tickets Storage: Shared with project');

  // Keyboard: the chip opens its menu with Enter.
  await chip.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('menu')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);

  for (const width of [768, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(chip).toBeVisible();
    await page.screenshot({ path: test.info().outputPath(`hs2-8d5s9e-states-${width}.png`), fullPage: true });
  }
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.screenshot({ path: test.info().outputPath('hs2-8d5s9e-states-dark-1280.png'), fullPage: true });
});
