import { expect, type Locator, type Page, test } from '@playwright/test';

import { waitForSettledMotion } from './settled-motion';

/**
 * The phone navigation stack (HS2-AZTESX, HS2-ZR6F77). Below the 1024px phone breakpoint the work area
 * is Kerf's compact NavStack: a row tap pushes the ticket's reader (`reader:workspace-reader`), a
 * ticket link pushes another reader view (`reader:<frame id>`), and Back pops one view. There is no
 * right-rail overlay, scrim, inspector toggle, or reader modal on a phone.
 */
export const phoneStack = (page: Page): Locator => page.locator('#app-compact-navigation');

const settled = ':not([data-nav-exiting]):not([data-nav-chrome-copy])';

/** The stack's visible top view (the root workspace when nothing is pushed). */
export const phoneTopView = (page: Page): Locator =>
  phoneStack(page).locator(`[data-nav-key][data-nav-active="true"]${settled}`);

/**
 * Wait until the phone layout has settled after a resize through the breakpoint (HS2-N9Z0HR). The
 * stack's root view exists at every width, so its top view alone does not prove the phone layout: the
 * app's own `data-mobile` is set by the resize handler that also collapses the desktop inspector, and
 * Kerf marks the workbench once its compact navigation is active.
 */
export async function expectPhoneLayoutSettled(page: Page): Promise<void> {
  await expect(page.locator('.app-shell[data-mobile="true"]')).toHaveCount(1);
  await expect(page.locator('section#app')).toHaveAttribute('data-compact-navigation-active', 'true');
  await expect(phoneTopView(page)).toBeVisible();
}

/** Every pushed reader view, oldest first. */
export const phoneReaderViews = (page: Page): Locator =>
  phoneStack(page).locator(`[data-nav-key^="reader:"]${settled}`);

/** The top pushed reader view, whichever ticket it shows. */
export const phoneTopReader = (page: Page): Locator =>
  phoneStack(page).locator(`[data-nav-key^="reader:"][data-nav-active="true"]${settled}`);

/** The pushed reader of the selected ticket (the workspace reader). */
export const phoneTicketView = (page: Page): Locator =>
  phoneStack(page).locator(`[data-nav-key="reader:workspace-reader"]${settled}`);

/** Back on the top view: Kerf's toolbar control, named for the view it returns to. */
export const phoneBack = (page: Page): Locator => phoneStack(page).locator('[data-nav-back]').first();

/**
 * A ticket reader wherever the viewport renders it: the desktop modal named `name` (all open reader
 * dialogs when omitted), or on a phone the top pushed reader view. The locator resolves again on every
 * use, so one handle follows the reader across a resize through the phone breakpoint.
 */
export function ticketReader(page: Page, name?: string | RegExp): Locator {
  return page
    .getByRole('dialog', name === undefined ? {} : { name })
    .and(page.locator('dialog[data-reader-dialog]'))
    .or(phoneTopReader(page));
}

/**
 * Where the selected ticket shows: the desktop right rail, or on a phone its pushed reader view.
 */
export function ticketSurface(page: Page): Locator {
  return page.locator('#app-right-rail').or(phoneTicketView(page));
}

/** Tap a ticket row on a phone and wait for its reader to push; returns the pushed view. */
export async function openTicketOnPhone(page: Page, slug: string, scope: Page | Locator = page): Promise<Locator> {
  await scope.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`).first().click();
  const view = phoneTicketView(page);
  await expect(view).toBeVisible();
  return view;
}

/** Pop the top pushed view with Kerf's Back and wait until `remaining` pushed views are left. */
export async function backOnPhone(page: Page, remaining = 0): Promise<void> {
  await phoneBack(page).click();
  await expect(
    phoneStack(page).locator(`:is([data-nav-key^="reader:"], [data-nav-key="inspector"])${settled}`),
  ).toHaveCount(remaining);
}

/** An inspector uses the same compact history for toolbar Back, browser Back, and unhandled Escape. */
export async function assertPhoneInspectorRoundTrips(
  page: Page,
  { open, content, parent, capture }: { open: () => Promise<void>; content: Locator; parent: Locator; capture: string },
) {
  await expectPhoneLayoutSettled(page);
  await expect(parent).toBeVisible();
  const top = phoneTopView(page),
    rootKey = await top.getAttribute('data-nav-key');
  expect(rootKey).toBeTruthy();
  expect(rootKey).not.toBe('inspector');
  const url = page.url();
  const goBack = () => page.goBack();
  const escape = () => phoneBack(page).press('Escape');
  for (const [scheme, back] of [
    ['light', () => backOnPhone(page)],
    ['dark', goBack],
    ['light', escape],
  ] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await open();
    await expect(top).toHaveAttribute('data-nav-key', 'inspector');
    await expect(content).toBeVisible();
    await expect(page.locator('#app-right-rail')).toHaveCount(0);
    if (back !== escape) {
      await waitForSettledMotion(page);
      await page.screenshot({
        path: test.info().outputPath(`hs2-g9r4wg-${capture}-${scheme}.png`),
        animations: 'disabled',
      });
    }
    await back();
    await expect(top).toHaveAttribute('data-nav-key', rootKey!);
    await expect(parent).toBeVisible();
    await expect(phoneBack(page)).toHaveCount(0);
    expect(page.url()).toBe(url);
  }
}

/** A dropped rail leaves the current compact work area on its root view. */
export async function expectDroppedPhoneInspector(page: Page) {
  await expectPhoneLayoutSettled(page);
  await expect(phoneStack(page).locator('[data-nav-key="inspector"]')).toHaveCount(0);
  await expect(phoneBack(page)).toHaveCount(0);
  await expect(page.locator('#app-right-rail')).toHaveCount(0);
}

/** Check the real reader transition before Kerf hides the workspace (HS2-68QAKM). */
export async function assertPhoneReaderCoversWorkspaceStars(page: Page, slug: string): Promise<void> {
  const workspace = phoneTopView(page);
  const origin = workspace.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`).first();
  const stars = '.ticket-list-row__up-next--active svg';
  await expect(workspace.locator(stars)).toHaveCount(2);
  await page.emulateMedia({ reducedMotion: 'no-preference' });

  type Overlap = { readerReceivesHit: boolean[] } | null;
  type TransitionWindow = Window & { phoneReaderOverlap?: Promise<Overlap> };
  await phoneStack(page).evaluate((stack, stars) => {
    const viewport = stack.querySelector(':scope > [data-nav-stack-viewport]')!;
    const deadline = performance.now() + 2_500;
    (window as TransitionWindow).phoneReaderOverlap = new Promise((resolve) => {
      function sample() {
        const reader = viewport.querySelector(
          ':scope > [data-nav-key="reader:workspace-reader"][data-nav-active="true"]',
        );
        const workspace = viewport.querySelector(':scope > [data-nav-revealed="true"]');
        const transition = reader
          ?.getAnimations()
          .find(
            (animation) =>
              'transitionProperty' in animation &&
              animation.transitionProperty === 'transform' &&
              animation.effect instanceof KeyframeEffect &&
              animation.effect.target === reader,
          );
        const duration = transition?.effect?.getTiming().duration;
        if (reader && workspace && transition && typeof duration === 'number' && duration > 0) {
          transition.pause();
          try {
            // At least one edge of the workspace must still be exposed while the reader covers both stars.
            for (const fraction of [0.72, 0.8, 0.86, 0.91]) {
              transition.currentTime = duration * fraction;
              const cover = reader.getBoundingClientRect();
              const icons = Array.from(workspace.querySelectorAll(stars), (icon) => icon.getBoundingClientRect());
              if (
                cover.left <= viewport.getBoundingClientRect().left + 1 ||
                icons.length !== 2 ||
                !icons.every(
                  ({ left, right, top, bottom }) =>
                    cover.left + 1 <= left && cover.right >= right + 1 && cover.top <= top && cover.bottom >= bottom,
                )
              )
                continue;
              resolve({
                readerReceivesHit: icons.map(({ left, width, top, height }) =>
                  reader.contains(document.elementFromPoint(left + width / 2, top + height / 2)),
                ),
              });
              return;
            }
          } finally {
            transition.play();
          }
        }
        if (performance.now() < deadline) requestAnimationFrame(sample);
        else resolve(null);
      }
      requestAnimationFrame(sample);
    });
  }, stars);

  await origin.click();
  const overlap = await page.evaluate(() => (window as TransitionWindow).phoneReaderOverlap);
  expect(overlap, 'The moving reader must cover both workspace stars before the workspace hides').not.toBeNull();
  expect(overlap?.readerReceivesHit, 'Only the moving reader receives hits where it covers the stars').toEqual([
    true,
    true,
  ]);
  await expect(phoneTicketView(page)).toBeVisible();
  await backOnPhone(page);
  await expect(origin).toBeFocused();
  await expect(origin).toHaveAttribute('aria-selected', 'true');
}
