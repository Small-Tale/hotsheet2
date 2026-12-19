import { expect, test } from '@playwright/test';

import type { Note, TicketRow } from '../src/api';
import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { phoneTicketView } from './phone-stack';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

test('HS2-7G2YV1 opens only recent notes and reveals earlier notes in the inspector and reader', async ({
  page,
}, testInfo) => {
  const notes: Pick<Note, 'kind' | 'text'>[] = [
    { kind: 'feedback_needed', text: 'FEEDBACK NEEDED: Confirm the synthetic acceptance result.' },
    ...Array.from({ length: 63 }, (_value, index) => ({
      kind: 'activity' as const,
      text: `Synthetic verification activity ${index + 2}.`,
    })),
  ];
  const server = await realTicketServer({
    seed: async (fixture) => {
      await seedLocalGitTickets(fixture, [
        { status: 'started', count: 1, notes },
        { status: 'started', count: 1, notes: notes.slice(-3) },
      ]);
    },
  });
  try {
    const [long, short] = (await server.request<TicketRow[]>(`/checkouts/${server.checkoutId}/tickets`)).sort((a, b) =>
      a.slug.localeCompare(b.slug),
    );
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Synthetic note history',
          stores: [server.store],
          apiPath,
        },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const request = route.request(),
        url = new URL(request.url());
      await route.fulfill({
        response: await proxyFetch(route, {
          url: `${server.url}${url.pathname.slice(apiPath.length)}${url.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        }),
      });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);

    const row = (ticket: TicketRow) =>
      page.locator(`[data-component="summary-row"][data-ticket-slug="${ticket.slug}"]`);
    const sidebar = page.locator('[data-component="ticket-inspector-body"][data-presentation="sidebar"]');
    const sidebarCards = sidebar.locator('[data-component="note-card"]');
    await row(defined(short)).click();
    await expect(sidebarCards).toHaveCount(3);
    await expect(sidebar.getByRole('button', { name: /earlier notes?/ })).toHaveCount(0);

    await row(defined(long)).click();
    await expect(sidebarCards).toHaveCount(10);
    await expect(sidebarCards.first()).toContainText('Synthetic verification activity 55.');
    await expect(sidebarCards.last()).toContainText('Synthetic verification activity 64.');
    const sidebarEarlier = sidebar.getByRole('button', { name: 'Show 50 earlier notes' });
    await sidebarEarlier.focus();
    await page.keyboard.press('Enter');
    await expect(sidebarCards).toHaveCount(60);
    await expect(sidebarCards.first()).toContainText('Synthetic verification activity 5.');
    const lastBatch = sidebar.getByRole('button', { name: 'Show 4 earlier notes' });
    await expect(lastBatch).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(sidebarCards).toHaveCount(64);
    await expect(sidebar.getByRole('button', { name: /earlier notes?/ })).toHaveCount(0);
    await expect(sidebarCards.first()).toBeFocused();

    await page.getByRole('button', { name: 'Open Ticket Reader' }).click();
    const reader = page.locator('[data-component="ticket-inspector-body"][data-presentation="reader"]').filter({
      visible: true,
    });
    const readerCards = reader.locator('[data-component="note-card"]');
    const earlierNotes = { name: 'Show 50 earlier notes' };
    const readerEarlier = reader.getByRole('button', earlierNotes);
    const desktopReader = page.locator('dialog[data-reader-dialog][data-reader-frame-id="workspace-reader"][open]');
    await expect(readerCards).toHaveCount(10);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [
        ['wide', 1440],
        ['medium', 1024],
        ['narrow', 390],
        ['wide-again', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        // HS2-1N4RDJ: the phone reader can still be visible as the restored desktop modal opens.
        const captureReader = step === 'narrow' ? phoneTicketView(page) : desktopReader;
        const captureEarlier = captureReader.getByRole('button', earlierNotes);
        await expect(captureEarlier).toBeVisible();
        await captureEarlier.scrollIntoViewIfNeeded();
        await expect(captureEarlier).toBeInViewport();
        await expect(captureReader.locator('[data-component="note-card"]')).toHaveCount(10);
        await waitForSettledMotion(page);
        await page.screenshot({ path: testInfo.outputPath(`note-window-${step}-${width}-${scheme}.png`) });
      }
    }

    await readerEarlier.click();
    await expect(readerCards).toHaveCount(60);
    const dialog = page.getByRole('dialog', { name: new RegExp(`^Read and edit ${defined(long).slug} in `) });
    await dialog.getByRole('button', { name: 'Close Ticket Reader' }).click();
    await expect(dialog).toHaveCount(0);
    await expect(sidebarCards).toHaveCount(64);

    // The inspector can explicitly open a feedback request older than the reader's initial window.
    await sidebar.getByRole('button', { name: 'Respond to Feedback' }).click();
    await expect(readerCards).toHaveCount(11);
    await expect(readerCards.first()).toContainText('Confirm the synthetic acceptance result.');
    await expect(reader.getByRole('textbox', { name: 'Feedback response' })).toBeFocused();
  } finally {
    await server.stop(page);
  }
});
