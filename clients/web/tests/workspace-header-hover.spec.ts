import { expect, test } from '@playwright/test';

test('sort hover stays within one centered pill surface', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 500 });
  await page.goto('/ux-demo?component=workspace-header');

  const group = page.locator('.workspace-header__sort-group');
  // HS2-BV9PCH: the sort is a caret-free PopupMenu nested in the single group.
  const select = group.locator('[data-workspace-sort-menu]');
  const comboboxBackground = () =>
    select.evaluate((node) => {
      const combobox = node.querySelector(':scope > .kui-popup-menu__trigger');
      return combobox ? getComputedStyle(combobox).backgroundColor : 'missing';
    });

  await select.hover();
  // Kerf 5.0.0-beta.51 lights the whole single-control group as one hover surface; the Select's own
  // trigger must stay transparent so it never draws a second, offset pill inside it (HS2-KMDJRH).
  await expect.poll(comboboxBackground).toBe('rgba(0, 0, 0, 0)');
  // Kerf's icon-only trigger owns its width (HS2-06GDW3); it must stay centered inside the single
  // group surface rather than drawing its own offset pill.
  const geometry = await group.evaluate((node) => {
    const outer = node.getBoundingClientRect(),
      inner = node.querySelector<HTMLElement>('[data-workspace-sort-menu] > button')!.getBoundingClientRect();
    return { left: inner.left - outer.left, right: outer.right - inner.right, inside: inner.width <= outer.width };
  });
  expect(geometry.inside).toBe(true);
  expect(Math.abs(geometry.left - geometry.right)).toBeLessThanOrEqual(1);
  await group.screenshot({ path: test.info().outputPath('hs2-0sphk7-sort-hover.png') });
});
