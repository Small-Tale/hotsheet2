import { expect, type Page, test } from '@playwright/test';

import type { FeedbackDelivery, FullTicket } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-XG3RP6: a person's note on a real ticket server is answered with the server's delivery report,
 * and the inspector where the note was posted names the receiving session and why, at wide, medium and
 * narrow sizes. The report's shape is pinned by the Rust real-flow test
 * `hs2_xg3rp6_a_note_reaches_the_tickets_last_session_and_says_so`; live AI sessions are not started here.
 */
test('HS2-XG3RP6 the inspector names where a saved note went, including a gone last session', async ({ page }) => {
  const server = await realTicketServer();
  try {
    const created = await server.request<FullTicket>('/tickets', 'POST', { title: 'Synthetic routed feedback' });
    await server.request(`/tickets/${created.id}`, 'PATCH', { status: 'started' });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const deliveries: FeedbackDelivery[] = [];
    const next: Array<(noteId: string) => FeedbackDelivery> = [
      (noteId) => ({
        status: 'sent',
        note_id: noteId,
        connection_id: 'term-last',
        route: 'last_session',
        tool: 'claude',
        worker: 'claude-synthetic-last',
      }),
      (noteId) => ({
        status: 'sent',
        note_id: noteId,
        connection_id: 'term-primary',
        route: 'primary',
        tool: 'codex',
        worker: 'codex-synthetic-primary',
        fallback_from: 'claude-synthetic-last',
      }),
    ];
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'routing', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const request = route.request(),
        incoming = new URL(request.url()),
        path = incoming.pathname.slice(apiPath.length);
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
      });
      if (request.method() === 'PATCH' && /\/checkouts\/[^/]+\/tickets\/[^/]+$/u.test(path)) {
        const body = request.postDataJSON() as Record<string, unknown>;
        const report = next.shift();
        if (typeof body.note === 'string' && report) {
          const saved = (await response.json()) as FullTicket;
          expect(body.actor).toEqual({ role: 'human' });
          const delivery = report(saved.notes.at(-1)?.id ?? '');
          deliveries.push(delivery);
          await route.fulfill({ response, json: { ...saved, feedback_delivery: delivery } });
          return;
        }
      }
      await route.fulfill({ response });
    });
    await page.setViewportSize({ width: 1280, height: 850 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${created.slug}"]`).click();
    const inspector = page.locator('#app-right-rail');
    const notice = inspector.locator('[data-note-delivery]');
    await expect(notice).toHaveCount(0);
    const addNote = async (text: string) => {
      await inspector.getByRole('button', { name: 'Add Note' }).first().click();
      const editor = inspector.getByRole('textbox', { name: 'New note' });
      await editor.fill(text);
      await editor.blur();
    };

    // The ticket's last session received it: the notice and the toast name it, with no chooser.
    await addNote('Synthetic answer for the last session');
    await expect(notice).toContainText('Sent to Claude');
    await expect(notice).toContainText('It last worked on this ticket.');
    await expect(notice.getByRole('status')).toBeVisible();
    await expect(page.locator('[data-app-toast]').first()).toContainText('Your note was sent to Claude.');
    await expect(page.locator('[data-component="note-delivery-popup"]')).toHaveCount(0);
    await captureAcrossSizes(page, created.slug, 'last-session');

    // A repeated answer after the last session left: the fallback received it and the notice says so.
    await addNote('Synthetic answer after the last session left');
    await expect(notice).toContainText('Sent to Codex');
    await expect(notice).toContainText(
      'It is the feedback session for this project. The session that last worked on this ticket is not connected.',
    );
    await expect(page.locator('[data-app-toast]').first()).toContainText(
      'Your note was sent to Codex. The session that last worked on this ticket is not connected.',
    );
    await captureAcrossSizes(page, created.slug, 'fallback');
    // The notice follows the dark color scheme on the real backdrop.
    await page.emulateMedia({ colorScheme: 'dark' });
    await waitForSettledMotion(page);
    await expect(notice).toBeVisible();
    await page.screenshot({ path: test.info().outputPath('note-delivery-fallback-dark.png') });
    expect(deliveries.map((delivery) => delivery.status)).toEqual(['sent', 'sent']);
    const stored = await server.request<FullTicket>(`/tickets/${created.id}`);
    expect(stored.notes.filter((note) => note.text.startsWith('Synthetic answer'))).toHaveLength(2);
  } finally {
    await server.stop(page);
  }
});

/** Wide, medium, narrow, and back to wide: the notice stays readable inside the viewport. */
async function captureAcrossSizes(page: Page, slug: string, name: string) {
  for (const [width, height, size] of [
    [1280, 850, 'wide'],
    [768, 850, 'medium'],
    [390, 844, 'narrow'],
    [1280, 850, 'wide-return'],
  ] as const) {
    await page.setViewportSize({ width, height });
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
      'data-mobile',
      String(isMobileViewport(width)),
    );
    await waitForSettledMotion(page);
    // Phone widths push the ticket's reader over the list; its notice is the same production banner.
    const shown = page.locator('[data-note-delivery]').filter({ visible: true }).first();
    if (!(await shown.isVisible())) {
      expect(isMobileViewport(width)).toBe(true);
      await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`).first().click();
    }
    await expect(shown).toBeVisible();
    await expect
      .poll(async () => {
        const box = await shown.boundingBox();
        return Boolean(box && box.x >= 0 && box.x + box.width <= width + 0.5);
      })
      .toBe(true);
    await page.screenshot({ path: test.info().outputPath(`note-delivery-${name}-${size}.png`) });
  }
  // The phone reader returns as a reader dialog at wide; close it to post the next note in the inspector.
  const close = page.getByRole('button', { name: 'Close Ticket Reader' }).filter({ visible: true });
  if (await close.count()) await close.first().click();
  await expect(page.locator('#app-right-rail [data-note-delivery]')).toBeVisible();
}
