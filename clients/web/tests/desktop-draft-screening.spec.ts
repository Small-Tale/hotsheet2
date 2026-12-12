import { expect, test } from '@playwright/test';

import { createAndExpectStored, desktopApp, dialog, openNewTicket, stage } from './desktop-draft-files-fixture';

for (const initialFinishesFirst of [true, false]) {
  test(`HS2-CWRM4V re-enables Create after both retained writes settle (${initialFinishesFirst ? 'initial first' : 'initial last'})`, async ({
    context,
    baseURL,
  }) => {
    const app = await desktopApp(context, baseURL!);
    const draftScope = `composer:${app.server.checkoutId}:`;
    let initialKey = '',
      laterKey = '';
    const initial = app.pauseBridge((method, key) => {
      if (method !== 'PUT' || !key.startsWith(draftScope)) return false;
      initialKey ||= key;
      return key === initialKey;
    });
    let later: ReturnType<typeof app.pauseBridge> | undefined;

    try {
      const page = await app.launch();
      await openNewTicket(page, true);
      await dialog(page).getByRole('textbox', { name: 'Ticket Title' }).fill('Retained attachment draft');
      await stage(page, [{ name: 'initial.bin', bytes: [5, 5] }]);
      await initial.started;

      // Reverse the close in the same event turn rather than depending on an exit-animation length.
      const reversal = await dialog(page).evaluateHandle((composer) => {
        const events: string[] = [];
        composer.addEventListener('close', () => events.push('native-close'), { once: true });
        composer.addEventListener(
          'kui-request-close',
          (event) => {
            events.push('close-request');
            queueMicrotask(() => {
              if (event.defaultPrevented) return;
              const launcher = Array.from(
                document.querySelectorAll<HTMLElement>('[data-action="expand-ticket-composer"]'),
              ).find((candidate) => candidate.getClientRects().length > 0);
              if (launcher) {
                events.push('reopen');
                launcher.click();
              }
            });
          },
          { once: true },
        );
        return events;
      });
      await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect.poll(() => reversal.evaluate((events) => [...events])).toEqual(['close-request', 'reopen']);
      await reversal.dispose();
      await expect(dialog(page).getByRole('textbox', { name: 'Ticket Title' })).toHaveValue(
        'Retained attachment draft',
      );
      await expect(dialog(page).getByText('initial.bin', { exact: true })).toBeVisible();

      later = app.pauseBridge((method, key) => {
        if (method !== 'PUT' || !key.startsWith(draftScope) || key === initialKey) return false;
        laterKey ||= key;
        return key === laterKey;
      });
      await stage(page, [{ name: 'later.bin', bytes: [8, 9] }]);
      await later.started;
      // The bridge persists both files before holding either browser acknowledgment.
      expect(await app.records()).toHaveLength(2);
      const create = dialog(page).getByRole('button', { name: 'Create ticket', exact: true });
      await expect(create).toBeDisabled();
      const acknowledged: string[] = [];
      const responseFor = async (key: string) => {
        const response = await page.waitForResponse(
          (response) =>
            response.url().includes('/__hotsheet/desktop-draft-files') &&
            response.request().method() === 'PUT' &&
            new URL(response.url()).searchParams.get('key') === key,
        );
        acknowledged.push(key);
        return response;
      };
      const initialWrite = { hold: initial, response: responseFor(initialKey), key: initialKey };
      const laterWrite = { hold: later, response: responseFor(laterKey), key: laterKey };
      const [first, second] = initialFinishesFirst ? [initialWrite, laterWrite] : [laterWrite, initialWrite];
      first.hold.release();
      expect((await first.response).ok()).toBe(true);
      expect(acknowledged).toEqual([first.key]);
      if (!initialFinishesFirst)
        await expect(dialog(page).getByText('Checking attachment files…', { exact: true })).toHaveCount(0);
      await expect(create).toBeDisabled();

      second.hold.release();
      expect((await second.response).ok()).toBe(true);
      expect(acknowledged).toEqual([first.key, second.key]);
      await expect(dialog(page).getByText("Couldn't", { exact: false })).toHaveCount(0);
      await expect(dialog(page).getByText('initial.bin', { exact: true })).toBeVisible();
      await expect(dialog(page).getByText('later.bin', { exact: true })).toBeVisible();
      await expect(create).toBeEnabled();
      await createAndExpectStored(page, app, { 'initial.bin': [5, 5], 'later.bin': [8, 9] });
    } finally {
      initial.release();
      later?.release();
      await app.stop();
    }
  });
}
