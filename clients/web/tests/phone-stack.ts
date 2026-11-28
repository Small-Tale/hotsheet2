import { expect, type Locator, type Page } from '@playwright/test';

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
