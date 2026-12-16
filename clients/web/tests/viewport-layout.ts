import { expect, type Page } from '@playwright/test';

import { isMobileViewport } from '../src/mobile-layout';

/**
 * HS2-A2Y55Q: resize the page and wait until the app has laid itself out for the new width.
 * The phone layout follows the window's `resize` event, which can arrive frames after
 * `setViewportSize` resolves (about 55 ms in Chromium). Until then the desktop rails still
 * squeeze the work area, so a measurement read in that window mixes two layouts. The app shell's
 * `data-mobile` flips in the same render that removes the rails, so it marks the new layout.
 */
export async function resizeToLayout(page: Page, size: { width: number; height: number }): Promise<void> {
  await page.setViewportSize(size);
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
    'data-mobile',
    String(isMobileViewport(size.width)),
  );
}
