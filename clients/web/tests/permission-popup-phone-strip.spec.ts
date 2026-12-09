import { expect, test } from '@playwright/test';

import { desktopApp, dialog, openNewTicket } from './desktop-draft-files-fixture';
import { waitForSettledMotion } from './settled-motion';

// HS2-5FNTY7: on a phone the pending permission popup opens 8px below the project strip instead of
// over it, so the Project select stays tappable while a request waits. Real server and real asks.
test.use({ hasTouch: true });

test('keeps the phone Project select tappable while a permission request is pending (HS2-5FNTY7)', async ({
  context,
  baseURL,
}, testInfo) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const pending = new Set<AbortController>();
  try {
    const page = await app.launch();
    await openNewTicket(page, true);
    await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
    const first = app.server.checkoutId;
    await app.addProject(page);
    // A hook's ask stays open until it is answered; aborting it withdraws the prompt like a closed hook.
    const ask = (checkout: string, action: string) => {
      const controller = new AbortController();
      pending.add(controller);
      void fetch(`${app.server.url}/permissions/ask`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
        body: JSON.stringify({
          project: `checkout:${checkout}`,
          connection: `synthetic-${checkout}`,
          tool: 'Bash',
          action,
        }),
        signal: controller.signal,
      })
        .catch(() => undefined)
        .finally(() => pending.delete(controller));
      return controller;
    };
    const popup = page.locator('[data-component="permission-request-popup"][data-layer="top"]');
    // The closed trigger adds the selected project's pending count to its base name once that project
    // owns a request, e.g. "Project: drafts — 1 pending notification" (HS2-49NJRA, HS2-NSJ884).
    const select = page.getByRole('combobox', { name: /^Project(: .+)?$/u });
    const strip = page.locator('.app-shell__main [data-component="project-tab-bar"]');
    // Captures wait for finite transitions (listbox fade, color-scheme change) to settle.
    const capture = async (name: string) => {
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`${name}.png`) });
    };
    // The popup opens 8px below the strip and stays inside the viewport.
    const expectBelowStrip = async (step: string) => {
      await expect
        .poll(
          async () => {
            const [bar, card] = await Promise.all([strip.boundingBox(), popup.boundingBox()]);
            return bar && card ? Math.round(card.y - (bar.y + bar.height)) : undefined;
          },
          { message: step },
        )
        .toBe(8);
      const card = (await popup.boundingBox())!,
        viewport = page.viewportSize()!;
      expect(card.y + card.height, step).toBeLessThanOrEqual(viewport.height - 8);
      expect(card.x, step).toBe(8);
      expect(card.x + card.width, step).toBe(viewport.width - 8);
    };

    ask(first, 'echo synthetic phone strip');
    await expect(popup).toContainText('synthetic phone strip');
    await capture('wide');

    // Wide to narrow: the strip's Project select stays tappable under the pending request.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(select).toBeVisible();
    await expectBelowStrip('narrow');
    await capture('narrow');
    await expect(select).toContainText('other-project');
    await expect(select).toHaveAccessibleName('Project');
    await select.tap();
    const option = page.getByRole('option', { name: 'drafts' });
    await expect(option).toBeVisible();
    await capture('narrow-select-open');
    await option.tap();
    await expect(select).toContainText('drafts');
    await expect(select).toHaveAccessibleName('Project: drafts — 1 pending notification');
    // The request is still pending and still answerable after the switch.
    await expect(popup).toContainText('synthetic phone strip');
    await expectBelowStrip('after the project switch');

    // An expanded terminal drawer shortens the main column; the popup still lies over the drawer.
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).tap();
    await expect(page.locator('[data-component="terminal-drawer"]')).toBeVisible();
    await expectBelowStrip('over the expanded drawer');
    await expect.poll(async () => (await popup.boundingBox())?.height).toBeGreaterThan(300);
    await capture('narrow-drawer');
    // A short phone keeps the popup inside the viewport; it scrolls rather than covering the strip.
    await page.setViewportSize({ width: 390, height: 420 });
    await expectBelowStrip('short phone');
    // The narrowest phone wraps the toolbar onto more rows; the popup follows the strip down.
    await page.setViewportSize({ width: 320, height: 568 });
    await expectBelowStrip('narrowest phone');
    await capture('narrowest');
    await page.setViewportSize({ width: 768, height: 900 });
    await capture('medium');
    // Narrow to wide and back keeps each width's placement, in the dark scheme too.
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 1280, height: 900 });
    await expect(popup).toBeVisible();
    await capture('wide-dark');
    await page.setViewportSize({ width: 390, height: 844 });
    await expectBelowStrip('narrow again');
    await capture('narrow-again-dark');
    await select.tap();
    await expect(page.getByRole('option', { name: 'other-project' })).toBeVisible();
    await page.getByRole('option', { name: 'other-project' }).tap();
    await expect(select).toContainText('other-project');
    await expect(select).toHaveAccessibleName('Project');
    await popup.getByRole('button', { name: 'Deny', exact: true }).tap();
    await expect(popup).toHaveCount(0);
    await page.setViewportSize({ width: 1280, height: 900 });
    await capture('wide-again-dark-answered');
  } finally {
    for (const controller of pending) controller.abort();
    await app.stop();
  }
});
