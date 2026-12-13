import { isApplePlatform } from '@kerfjs/ui/selection';
import type { Locator, Page } from '@playwright/test';

/**
 * Desktop WebKit input conventions that Chromium-only specs assumed away (HS2-RT2K4V). Each helper
 * keeps the Chromium gesture and switches only WebKit to the gesture a Safari or WKWebView user makes.
 */

const macWebKit = (browserName: string) => browserName === 'webkit' && process.platform === 'darwin';

/**
 * Activate a control whose focus a spec then expects to come back to it. WebKit never focuses a button
 * on a mouse press (it even moves focus off a focused one), so after a click nothing holds focus to
 * return to; a WebKit user who relies on focus return reaches the control from the keyboard.
 */
export async function activateKeepingFocus(control: Locator, browserName: string): Promise<void> {
  if (browserName !== 'webkit') return control.click();
  // `press` skips the actionability checks `click` makes; wait for the same ready, stable control.
  await control.click({ trial: true });
  await control.press('Space');
}

/**
 * The key that moves focus to the next or previous control of any kind. macOS WebKit's plain Tab stops
 * only at text fields unless Full Keyboard Access is on; Option+Tab reaches buttons too.
 */
export function focusTabKey(browserName: string, { back = false }: { back?: boolean } = {}): string {
  const tab = back ? 'Shift+Tab' : 'Tab';
  return macWebKit(browserName) ? `Alt+${tab}` : tab;
}

/**
 * Press Home in a text field and leave the caret at the start of its line. macOS WebKit's Home scrolls
 * instead of moving the caret, so there Command+Left moves it after Home has had its chance to reach
 * any shortcut listener.
 */
export async function pressLineStart(field: Locator, browserName: string): Promise<void> {
  await field.press('Home');
  if (macWebKit(browserName)) await field.press('Meta+ArrowLeft');
}

/**
 * The command modifier the app expects in this page: Meta where it reads an Apple user agent, Control
 * elsewhere (`isAppleShortcutPlatform`). Playwright's ControlOrMeta follows the test host instead, and
 * Playwright's Linux WebKit reports a Macintosh user agent, so there the app waits for Meta while
 * ControlOrMeta sends Control (HS2-KFKE5D).
 */
export async function appCommandModifier(page: Page): Promise<'Meta' | 'Control'> {
  const apple = await page.evaluate(() => /macintosh|mac os|iphone|ipad|ipod/i.test(navigator.userAgent));
  return apple ? 'Meta' : 'Control';
}

/** Settings row selection follows Kerf's platform-first input handling (HS2-EP5X1D). */
export async function settingsSelectionModifier(page: Page): Promise<'Meta' | 'Control'> {
  const browser = await page.evaluate(() => {
    const current = navigator as Navigator & { userAgentData?: { platform: string } };
    return {
      platform: current.platform,
      userAgent: current.userAgent,
      userAgentData: current.userAgentData && { platform: current.userAgentData.platform },
    };
  });
  return isApplePlatform(browser) ? 'Meta' : 'Control';
}
