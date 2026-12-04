import { expect, type Page } from '@playwright/test';

import { isMobileViewport } from '../src/mobile-layout';

/** HS2-P36R6N: resize delivery, the desktop restore RAF, and CSS motion precede a resting rail.
 * An empty getAnimations() result alone can arrive before any of those have started. */
export async function expectProjectSidebarLayout(page: Page, expanded: boolean) {
  const rail = page.locator('#app-left-rail'),
    content = rail.locator(':scope > .kui-workbench__panel-content');
  await expect(rail).toHaveAttribute('data-collapsed', String(!expanded));
  if (expanded) {
    await expect(content).toHaveCSS('transform', 'none');
    await expect.poll(async () => Math.round((await content.boundingBox())!.x)).toBe(0);
  } else {
    await expect
      .poll(async () => {
        const bounds = (await content.boundingBox())!;
        return Math.round(bounds.x + bounds.width);
      })
      .toBe(0);
  }
  expect(await page.evaluate(() => window.scrollX)).toBe(0);
}

/**
 * HS2-Y32YFS: resize to `width` and show the project sidebar there. The app moves between its inline
 * rail and its mobile drawer only once the resize reaches it, so a check made straight after
 * `setViewportSize` can still see the previous layout; under load that skipped the drawer's toggle and
 * left the sidebar off screen. Wait for the shell's own layout first, then open the drawer when the
 * width is a mobile one.
 */
export async function showProjectSidebarAt(page: Page, width: number, height = 900) {
  await page.setViewportSize({ width, height });
  const mobile = isMobileViewport(width),
    rail = page.locator('#app-left-rail');
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', String(mobile));
  if (mobile && (await rail.getAttribute('data-collapsed')) === 'true')
    await page.getByRole('button', { name: 'Show Project Sidebar', exact: true }).click();
  await expect(rail).toHaveAttribute('data-collapsed', 'false');
}

/**
 * HS2-N7HB3E: open (`open: true`) or close the left rail, the Project or the Settings sidebar,
 * at the current viewport. A one-shot `isVisible()` check of a toggle right after a resize,
 * reload, or view switch can sample the previous layout and skip the toggle. Wait for the
 * shell's own layout, then toggle only while the opposite control is not yet showing, so a
 * late restore of the rail is corrected rather than raced.
 */
export async function setLeftRail(
  page: Page,
  open: boolean,
  name: 'Project Sidebar' | 'Settings Sidebar' = 'Project Sidebar',
) {
  const width = page.viewportSize()?.width ?? 1280,
    toggle = (verb: 'Show' | 'Hide') => page.getByRole('button', { name: `${verb} ${name}`, exact: true });
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
    'data-mobile',
    String(isMobileViewport(width)),
  );
  const wanted = toggle(open ? 'Hide' : 'Show'),
    action = toggle(open ? 'Show' : 'Hide');
  await expect(async () => {
    // Sub-budget action cap (HS2-4DCFMG): each attempt is short so toPass can re-read the rail when a
    // late layout restore hides the toggle or reverses the click; toPass bounds the whole wait.
    if (!(await wanted.isVisible())) await action.click({ timeout: 2_000 });
    await expect(wanted).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 15_000 });
}
