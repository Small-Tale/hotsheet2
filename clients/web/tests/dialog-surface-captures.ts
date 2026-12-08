import { expect, type Locator, type Page, type TestInfo } from '@playwright/test';

import { waitForSettledMotion } from './settled-motion';

/**
 * Visual QA for a Kerf DialogSurface moved off a raw wa-dialog (HS2-9HDSJB): in both color schemes,
 * capture it wide, medium, narrow, and wide again, keeping the whole panel in the viewport with no
 * horizontal page scroll at each width.
 */
export async function captureDialogAcrossWidths(
  page: Page,
  dialog: Locator,
  name: string,
  testInfo: TestInfo,
): Promise<void> {
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    for (const [width, label] of [
      [1440, 'wide'],
      [900, 'medium'],
      [390, 'narrow'],
      [1440, 'return-wide'],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await waitForSettledMotion(page);
      await expect(dialog).toHaveJSProperty('open', true);
      await expect(dialog).toBeInViewport({ ratio: 1 });
      await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
      await page.screenshot({
        path: testInfo.outputPath(`${name}-${colorScheme}-${label}.png`),
        animations: 'disabled',
      });
    }
  }
  await page.emulateMedia({ colorScheme: null });
}
