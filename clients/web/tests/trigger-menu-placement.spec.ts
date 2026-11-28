import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

/**
 * Button-opened menus anchor to their trigger's box (HS2-52JZA3, HS2-G2CN36). Kerf's
 * `openPopupMenuAt(..., { opener, anchorTo: 'opener' })` (KF-RBCV74) opens the menu below its button
 * whenever it fits there, even when there is more room above, and flips it above the button only when
 * it does not fit below. The app estimates no menu size. Each case runs the shipped parent's production
 * wiring (the terminal dashboard's `wireTerminalDashboardMenu` and the ticket group header's
 * `wireTicketGroups`) inside the UX demo, with synthetic demo data only.
 */
const HEIGHT = 844;
const captures = join('target', 'visual-captures', 'hs2-52jza3');
mkdirSync(captures, { recursive: true });
/** Kerf opens the menu flush against the button; allow sub-pixel rounding. */
const ADJACENT = 2;

type Room = 'fits-below' | 'near-bottom';

/** Two frames, so a resize or scroll lands before the next press. */
async function settle(page: Page) {
  await page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            resolve(undefined);
          }),
        ),
      ),
  );
}

/**
 * Put the trigger mid-stage, then size the viewport so exactly `below` px remain under the trigger. The
 * catalog keeps examples at their natural place, so the viewport height moves instead of the trigger.
 */
async function placeTrigger(page: Page, trigger: Locator, width: number, below: number) {
  await page.setViewportSize({ width, height: HEIGHT });
  await trigger.evaluate((node) => {
    node.scrollIntoView({ block: 'center' });
  });
  for (let attempt = 0; attempt < 6; attempt += 1) {
    await settle(page);
    const box = (await trigger.boundingBox())!,
      height = page.viewportSize()!.height,
      room = height - (box.y + box.height);
    if (Math.abs(room - below) <= 2) return;
    await page.setViewportSize({ width, height: Math.round(height - (room - below)) });
  }
}

/** Open the menu by pressing the trigger where it is: an actionability scroll would move it. */
async function openFrom(page: Page, trigger: Locator, menu: Locator) {
  await settle(page);
  const opener = (await trigger.boundingBox())!;
  await page.mouse.click(opener.x + opener.width / 2, opener.y + opener.height / 2);
  await expect(menu).toBeVisible();
  await expect(menu).toBeInViewport({ ratio: 1 });
  await settle(page);
  expect(await trigger.boundingBox(), 'the trigger does not move').toEqual(opener);
  return { opener, box: (await menu.boundingBox())! };
}

async function close(page: Page, menu: Locator) {
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
}

async function exercise(page: Page, trigger: Locator, menu: Locator, width: number, name: string) {
  // Measure the menu once, opened with the trigger mid-stage.
  await page.setViewportSize({ width, height: HEIGHT });
  await trigger.evaluate((node) => {
    node.scrollIntoView({ block: 'center' });
  });
  const { box: measured } = await openFrom(page, trigger, menu);
  await close(page, menu);
  const browser = page.context().browser()?.browserType().name() ?? 'browser';
  const rooms: Record<Room, number> = {
    // Room for the menu below, but more room above: below-first, not "the side with more room".
    'fits-below': Math.ceil(measured.height) + 48,
    // Less room below than the menu needs, so Kerf flips it above the button. At phone width the
    // catalog's toolbar overlays the bottom of the viewport, so the trigger stays clear of it.
    'near-bottom': Math.min(124, Math.floor(measured.height) - 24),
  };
  for (const room of ['fits-below', 'near-bottom'] as const) {
    const label = `${name} ${room} at ${width}px`;
    await placeTrigger(page, trigger, width, rooms[room]);
    const { opener, box } = await openFrom(page, trigger, menu),
      height = page.viewportSize()!.height,
      roomBelow = height - (opener.y + opener.height);
    if (room === 'fits-below') {
      expect(roomBelow, `${label}: the menu fits below`).toBeGreaterThanOrEqual(box.height);
      expect(opener.y, `${label}: more room above than below`).toBeGreaterThan(roomBelow);
      // The menu's top edge touches the trigger's bottom edge.
      expect(
        Math.abs(box.y - (opener.y + opener.height)),
        `${label}: menu top meets trigger bottom`,
      ).toBeLessThanOrEqual(ADJACENT);
    } else {
      expect(roomBelow, `${label}: the menu does not fit below`).toBeLessThan(box.height);
      // Flipped: the menu's bottom edge touches the trigger's top edge, never covering it.
      expect(Math.abs(opener.y - (box.y + box.height)), `${label}: menu bottom meets trigger top`).toBeLessThanOrEqual(
        ADJACENT,
      );
    }
    // Trailing edges line up unless the viewport edge shifts the menu inward.
    const trailing = opener.x + opener.width;
    if (trailing - box.width >= 10)
      expect(Math.abs(box.x + box.width - trailing), `${label}: trailing edges`).toBeLessThanOrEqual(ADJACENT);
    await page.screenshot({ path: join(captures, `${name}-${room}-${width}-${browser}.png`), animations: 'disabled' });
    await close(page, menu);
  }
}

for (const width of [1280, 390]) {
  test(`anchors the terminal More Actions menu below its trigger, flipping only near the bottom, at ${width}px (HS2-52JZA3)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: HEIGHT });
    await page.goto('/ux-demo?component=terminal-dashboard');
    // The UX Review link loads after the first render and can wrap the pane header (HS2-C4WMX1).
    await expect(page.getByRole('link', { name: /in UX Review$/ })).toHaveCount(1);
    const tile = page.locator('[data-component="terminal-tile"][data-terminal-key="demo:halted"]');
    await expect(tile).toHaveAttribute('data-halted', 'true');
    await exercise(
      page,
      tile.getByRole('button', { name: 'More Actions' }),
      page.getByRole('menu', { name: 'Terminal Actions' }),
      width,
      'terminal-menu',
    );
  });

  test(`anchors the ticket group header menu below its overflow button, flipping only near the bottom, at ${width}px (HS2-52JZA3)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: HEIGHT });
    await page.goto('/ux-demo?component=ticket-group');
    await expect(page.getByRole('link', { name: /in UX Review$/ })).toHaveCount(1);
    await exercise(
      page,
      page.getByRole('button', { name: 'Board drag & drop Group Actions' }).first(),
      page.getByRole('menu', { name: 'Board drag & drop Group Actions' }),
      width,
      'group-menu',
    );
  });
}
