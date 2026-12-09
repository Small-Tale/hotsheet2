import { expect, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { desktopApp, dialog, openNewTicket, openNotWorking } from './desktop-draft-files-fixture';
import { waitForSettledMotion } from './settled-motion';

// HS2-VX4PW6: text fields that wrote app state per keystroke now show each key natively and reach
// app state at typing pauses. These flows type at full speed and act at once, inside the pause, to
// prove no path loses text or acts on a stale control.

type App = Awaited<ReturnType<typeof desktopApp>>;

async function openProject(app: App) {
  const page = await app.launch();
  await openNewTicket(page, true);
  await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(dialog(page)).toBeHidden();
  return page;
}

const ticketJson = (app: App, ticket: FullTicket) =>
  app.server
    .request<unknown>(
      `/checkouts/${app.server.checkoutId}/tickets/${encodeURIComponent(`${ticket.connection_id}:${ticket.id}`)}`,
    )
    .then((value) => JSON.stringify(value));

async function openNewGroup(page: Page, ticket: FullTicket) {
  await page.locator(`[data-ticket-slug="${ticket.slug}"]`).first().click({ button: 'right' });
  const menu = page.locator('[data-context-menu="ticket"]');
  await menu.getByRole('menuitem', { name: 'Add to Group' }).hover();
  await menu.getByRole('menuitem', { name: 'New Group…' }).click();
  const surface = page.locator('[data-dialog-component="ticket-group-dialog"]');
  await expect(surface.getByLabel('Group Name')).toBeFocused();
  return surface;
}

test.describe('text field typing coalescing (HS2-VX4PW6)', () => {
  test.setTimeout(120_000);

  test('a page hide inside the Not Working note’s typing pause saves every typed key', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const ticket = await app.completedTicket();
      const page = await openProject(app);
      await app.projectRemembered();
      const report = await openNotWorking(page, ticket);
      await report.getByRole('textbox').click();
      await page.keyboard.type('Synthetic note saved by the page hide');
      // The first project-session write after the hide is the hide's own: it must already hold the last
      // key. Other desktop-storage writes, such as the active project root, can land first (HS2-952T49).
      const next = page.waitForResponse(
        (response) =>
          response.url().endsWith('/__hotsheet/desktop-storage') &&
          response.request().method() === 'PUT' &&
          (response.request().postData() ?? '').includes('hotsheet.workspace.project-session.v1.'),
      );
      await page.evaluate(() => {
        window.dispatchEvent(new PageTransitionEvent('pagehide'));
      });
      expect((await next).request().postData() ?? '').toContain('Synthetic note saved by the page hide');
      // Escape inside the next pause dismisses the report; its late text never refills the next one.
      await page.keyboard.type(' and dismissed');
      await page.keyboard.press('Escape');
      await expect(report).toBeHidden();
      const reopened = await openNotWorking(page, ticket);
      await expect(reopened.getByRole('textbox')).toHaveValue('');
    } finally {
      await app.stop();
    }
  });

  test('New Group takes Enter right after fast typing, and its button follows each key', async ({
    context,
    baseURL,
  }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const ticket = await app.completedTicket('Synthetic grouped ticket');
      const page = await openProject(app);
      let surface = await openNewGroup(page, ticket);
      const create = surface.getByRole('button', { name: 'Create Group' });
      await expect(create).toBeDisabled();
      // The first key enables Create Group at once, so an Enter inside the pause is never refused.
      await page.keyboard.type('Typed group name');
      await page.keyboard.press('Enter');
      await expect(surface).toBeHidden();
      await expect(page.locator('[data-ticket-group]').filter({ hasText: 'Typed group name' }).first()).toBeVisible({
        timeout: 20_000,
      });
      // Clearing the field disables Create Group at once; Enter then creates nothing.
      surface = await openNewGroup(page, ticket);
      await page.keyboard.type('x');
      await page.keyboard.press('Backspace');
      await page.keyboard.press('Enter');
      await expect(surface.getByText('Create Group')).toBeVisible();
      await expect(surface.getByRole('button', { name: 'Create Group' })).toBeDisabled();
      // A duplicate typed at full speed shows its error and disables Create Group; real-app look at
      // the dialog across widths, wide to narrow to wide.
      await page.keyboard.type('typed group name');
      await expect(surface.getByText('already exists')).toBeVisible();
      await expect(surface.getByRole('button', { name: 'Create Group' })).toBeDisabled();
      for (const [index, width] of [1280, 900, 390, 1280].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await expect(surface.getByLabel('Group Name')).toBeInViewport();
        // A cancelled motion rejects `finished`; wait on settled state instead (HS2-BJ4H04).
        await waitForSettledMotion(page);
        await page.screenshot({ path: test.info().outputPath(`hs2-vx4pw6-group-name-${index}-${width}.png`) });
      }
      await page.keyboard.press('Escape');
      await expect(surface).toBeHidden();
    } finally {
      await app.stop();
    }
  });

  test('a timeline summary typed fast and saved with Enter keeps every key', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const ticket = await app.completedTicket('Synthetic summarized ticket');
      const page = await openProject(app);
      await page.locator(`[data-ticket-slug="${ticket.slug}"]`).first().click();
      const inspector = page.locator('#app-right-rail');
      // The status change's activity note has a timeline summary.
      await inspector.getByRole('button', { name: 'Note Actions' }).last().click();
      await page.getByRole('menuitem', { name: 'Edit Timeline Summary' }).last().click();
      const field = page.locator('[name="note-metadata-summary"]');
      await expect(field).toBeFocused();
      await field.fill('');
      await page.keyboard.type('Synthetic summary typed fast');
      await page.keyboard.press('Enter');
      await expect(field).toBeHidden();
      await expect.poll(() => ticketJson(app, ticket), { timeout: 20_000 }).toContain('Synthetic summary typed fast');
    } finally {
      await app.stop();
    }
  });
});
