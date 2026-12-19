import { type BrowserContext, expect, test } from '@playwright/test';

import { desktopApp, dialog, openNewTicket, responded, sessionSaved, stage } from './desktop-draft-files-fixture';

// HS2-RR4PMF: the packaged desktop client collects unreferenced draft records once per page load
// through the bridge's process-owned ownership index (HS2-K17CD0). This fixture's bridge uses no
// wait between proofs, so the second launch deletes what the first marked. Synthetic bytes only.

const orphan = 'composer:forgotten-project:orphan';
/** The next page load's collection, answered by the bridge. */
const collection = (context: BrowserContext) =>
  context
    .waitForEvent('response', {
      predicate: (response) =>
        response.url().endsWith('/__hotsheet/desktop-draft-files/collect') && response.status() === 200,
    })
    .then(async (response) => (await response.json()) as Record<string, unknown>);

test.describe('desktop draft collection (HS2-RR4PMF)', () => {
  test.setTimeout(150_000);

  test('marks an unowned unreferenced record, sweeps it on the next launch, and keeps a staged file', async ({
    context,
    baseURL,
  }) => {
    const app = await desktopApp(context, baseURL!, {}, { sweepDelayMs: 0 });
    try {
      // A record left by an app that quit between staging and its session save.
      await app.plantRecord(orphan, 'orphan-proof.bin', [1, 2, 3]);
      const first = collection(context);
      let page = await app.launch();
      expect(await first).toMatchObject({ status: 'collected', marked: [orphan], deleted: [] });
      await openNewTicket(page, true);
      await dialog(page).getByRole('textbox', { name: 'Ticket Title' }).fill('Draft kept through collection');
      const saved = responded(page, 'PUT'),
        persisted = sessionSaved(page, 'kept-proof.bin');
      await stage(page, [{ name: 'kept-proof.bin', bytes: [9, 8, 7] }]);
      await saved;
      await persisted;
      expect(await app.records()).toHaveLength(2);

      const second = collection(context);
      page = await app.launch(page);
      expect(await second).toMatchObject({ status: 'collected', deleted: [orphan], marked: [] });
      expect(await app.records()).toHaveLength(1);
      await openNewTicket(page);
      await expect(dialog(page).getByText('kept-proof.bin')).toBeVisible();
    } finally {
      await app.stop();
    }
  });
});
