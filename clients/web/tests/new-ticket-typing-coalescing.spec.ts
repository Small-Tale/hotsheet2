import { expect, type Page, test } from '@playwright/test';

import { desktopApp, dialog, openNewTicket, sessionSaved } from './desktop-draft-files-fixture';
import { waitForSettledMotion } from './settled-motion';

// HS2-458QGG: the new ticket dialog's title and details show each key natively and reach app state
// at typing pauses. These flows type at full speed and act at once, inside the pause, to prove no
// path loses text: Enter, Create, minimize and restore, and a reload's recovery.

const title = (page: Page) => dialog(page).getByRole('textbox', { name: 'Ticket Title' });
const details = (page: Page) => dialog(page).locator('textarea[name="new-ticket-details"]');

interface Row {
  id: string;
  title: string;
}

test.describe('new ticket dialog typing coalescing (HS2-458QGG)', () => {
  test.setTimeout(90_000);

  test('Enter right after fast typing creates the whole title', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const page = await app.launch();
      await openNewTicket(page, true);
      await title(page).click();
      await page.keyboard.type('Typed fast then Enter at once');
      await page.keyboard.press('Enter');
      await expect(dialog(page)).toBeHidden();
      await expect
        .poll(async () => (await app.server.request<Row[]>('/tickets')).map((row) => row.title))
        .toContain('Typed fast then Enter at once');
    } finally {
      await app.stop();
    }
  });

  test('Create right after fast typing in both fields sends both texts', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const page = await app.launch();
      await openNewTicket(page, true);
      await title(page).click();
      await page.keyboard.type('Title typed at full speed');
      await details(page).click();
      await page.keyboard.type('Details typed at full speed, then Create at once.');
      await dialog(page).getByRole('button', { name: 'Create ticket', exact: true }).click();
      await expect(dialog(page)).toBeHidden();
      let created: Row | undefined;
      await expect
        .poll(async () => {
          created = (await app.server.request<Row[]>('/tickets')).find(
            (row) => row.title === 'Title typed at full speed',
          );
          return Boolean(created);
        })
        .toBe(true);
      const ticket = await app.server.request<{ details: string }>(`/tickets/${created!.id}`);
      expect(ticket.details).toBe('Details typed at full speed, then Create at once.');
    } finally {
      await app.stop();
    }
  });

  test('minimizing right after typing keeps the draft for its restore, and a dismissal still clears it', async ({
    context,
    baseURL,
  }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const page = await app.launch();
      await openNewTicket(page, true);
      await title(page).click();
      await page.keyboard.type('Minimized inside the pause');
      await dialog(page).getByRole('button', { name: 'Minimize New Ticket', exact: true }).click();
      await expect(dialog(page)).toBeHidden();
      await page.getByRole('button', { name: 'New ticket…' }).click();
      await expect(dialog(page)).toBeVisible();
      await expect(title(page)).toHaveValue('Minimized inside the pause');
      // Real-app look at the restored, typed draft across widths, wide to narrow to wide.
      for (const [index, width] of [1280, 900, 390, 1280].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await expect(title(page)).toBeVisible();
        // The restore motion settles before the capture. Kerf ends the dialog's enter motion on a
        // timer that can cancel the animation, so wait on state, not `finished` (HS2-BJ4H04).
        await waitForSettledMotion(page);
        await page.screenshot({ path: test.info().outputPath(`hs2-458qgg-composer-${index}-${width}.png`) });
      }
      // Typing on and closing at once dismisses the draft: the late text never refills it.
      await title(page).click();
      await page.keyboard.press('End');
      await page.keyboard.type(' and closed');
      await page.keyboard.press('Escape');
      await expect(dialog(page)).toBeHidden();
      await page.getByRole('button', { name: 'New ticket…' }).click();
      await expect(dialog(page)).toBeVisible();
      await expect(title(page)).toHaveValue('');
      await expect(details(page)).toHaveValue('');
    } finally {
      await app.stop();
    }
  });

  test('a page hide inside the typing pause saves the session with every typed key', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      const page = await app.launch();
      await openNewTicket(page, true);
      await app.projectRemembered();
      await title(page).click();
      await page.keyboard.type('Saved by the page hide');
      // The first project-session write after the hide is the hide's own: it must already hold the last
      // key. Other desktop-storage writes, such as the active project root, can land first (HS2-RQHKZH).
      const next = page.waitForResponse(
        (response) =>
          response.url().endsWith('/__hotsheet/desktop-storage') &&
          response.request().method() === 'PUT' &&
          (response.request().postData() ?? '').includes('hotsheet.workspace.project-session.v1.'),
      );
      await page.evaluate(() => {
        window.dispatchEvent(new PageTransitionEvent('pagehide'));
      });
      expect((await next).request().postData() ?? '').toContain('Saved by the page hide');
    } finally {
      await app.stop();
    }
  });

  test('the saved session carries every typed key, so a relaunch restores the draft', async ({ context, baseURL }) => {
    const app = await desktopApp(context, baseURL!);
    try {
      let page = await app.launch();
      await openNewTicket(page, true);
      await app.projectRemembered();
      await title(page).click();
      await page.keyboard.type('Reloaded inside the pause');
      await details(page).click();
      // The saved session must carry every typed key once typing pauses, though the fields
      // publish only then; a relaunch restores the draft from it.
      const saved = sessionSaved(page, 'Details too');
      await page.keyboard.type('Details too');
      await saved;
      // Quit and relaunch, as the desktop draft recovery flows do; the composer reopens with the draft.
      page = await app.launch(page);
      await openNewTicket(page);
      await expect(title(page)).toHaveValue('Reloaded inside the pause');
      await expect(details(page)).toHaveValue('Details too');
    } finally {
      await app.stop();
    }
  });
});
