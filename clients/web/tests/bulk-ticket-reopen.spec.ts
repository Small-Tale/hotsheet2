import { execFile } from 'node:child_process';
import { dirname, join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import type { FullTicket, TicketRow } from '../src/api';
import { defined } from '../src/test-defined';
import { appCommandModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);
const peerStorePath = (primary: string) => join(dirname(primary), 'peer-tickets');

for (const opener of ['row context', 'selected More Actions'] as const) {
  test(`HS2-BWVD81 reopens and undoes two archived tickets through ${opener}`, async ({ page }, testInfo) => {
    const server = await realTicketServer({
      canonicalRoot: true,
      async seed(fixture) {
        const store = peerStorePath(fixture.store);
        await execute(
          fixture.cli,
          ['--test-fixture-credentials', 'init', '--standalone', '--at', store, '--prefix', 'HS2'],
          {
            cwd: fixture.root,
            env: fixture.env,
          },
        );
        await seedLocalGitTickets(fixture, [{ status: 'not_started', count: 2 }]);
        await seedLocalGitTickets({ ...fixture, store }, [{ status: 'not_started', count: 1 }]);
      },
    });
    try {
      const peerStore = peerStorePath(server.store),
        stores = [server.store, peerStore],
        { id, sources } = await server.request<{
          id: string;
          sources: Array<{ connection_id: string; locator: string }>;
        }>('/checkouts', 'POST', { root: server.root, stores }),
        checkout = `/checkouts/${id}`,
        list = await server.request<TicketRow[]>(`${checkout}/tickets`),
        primarySource = sources.find((source) => source.locator === server.store),
        primary = list.filter((ticket) => ticket.connection_id === primarySource?.connection_id),
        peer = list.find((ticket) => ticket.connection_id !== primarySource?.connection_id);
      if (primary.length !== 2 || !peer) throw new Error('Expected two primary tickets and one peer ticket');
      expect(primary.map((ticket) => ticket.native_id)).toContain(peer.native_id);

      const ticketPath = (ticket: TicketRow) => `${checkout}/tickets/${encodeURIComponent(ticket.qualified_id)}`;
      const archived: FullTicket[] = [];
      for (const [index, ticket] of primary.entries()) {
        const path = ticketPath(ticket);
        await server.request(path, 'PATCH', { status: 'completed' });
        await server.request(path, 'PATCH', { status: 'verified' });
        const archive = await server.request<FullTicket>(path, 'PATCH', {
          status: 'archive',
          title: index === 0 ? 'Synthetic archived first' : 'Synthetic archived second',
        });
        expect(archive).toMatchObject({
          status: 'archive',
          completed_at: expect.any(String),
          verified_at: expect.any(String),
        });
        archived.push(archive);
      }
      const untouched = await server.request<FullTicket>(ticketPath(peer), 'PATCH', {
        status: 'archive',
        title: 'Synthetic peer archive',
      });
      const queued = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title: 'Synthetic queue witness',
      });
      const verified = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title: 'Synthetic verified witness',
      });
      await server.request(`${checkout}/tickets/${verified.id}`, 'PATCH', { status: 'verified' });

      const apiPath = `/__hotsheet/project-api/${id}`;
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: { id, root: server.root, name: 'Synthetic', stores, apiPath },
        }),
      );
      await page.route(`**${apiPath}/**`, async (route) => {
        const incoming = new URL(route.request().url());
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        });
        await route.fulfill({ response });
      });
      await routeProjectChangeSocket(page, server, id);
      await page.setViewportSize({ width: 1280, height: 900 });
      await page.goto('/');
      await openMockedProject(page);

      const row = (ticket: FullTicket) =>
          page.locator(`[data-component="summary-row"][data-ticket-key="${ticket.qualified_id}"]`),
        [first, second] = archived.map(row),
        menu = page.locator('[data-context-menu="ticket"]'),
        reopen = menu.getByRole('menuitem', { name: 'Reopen Tickets', exact: true }),
        more = page.getByRole('button', { name: 'More Actions for Selected Tickets', exact: true }),
        command = await appCommandModifier(page);
      await row(queued).click();
      await row(verified).click({ modifiers: [command] });
      await more.click();
      await expect(menu.getByRole('menu').first()).toBeVisible();
      await expect(reopen).toHaveCount(0);
      await page.keyboard.press('Escape');

      await page.getByRole('button', { name: /^Archive\b/ }).click();
      await expect(defined(first)).toHaveAttribute('data-status', 'archive');
      await expect(row(untouched)).toBeVisible();
      await defined(first).click({ button: 'right' });
      await expect(menu.getByRole('menuitem', { name: 'Reopen Ticket', exact: true })).toBeVisible();
      await expect(reopen).toHaveCount(0);
      await page.keyboard.press('Escape');
      await defined(first).click();
      await defined(second).click({ modifiers: [command] });

      if (opener === 'row context') {
        for (const colorScheme of ['light', 'dark'] as const) {
          await page.emulateMedia({ colorScheme });
          for (const [step, width] of [1280, 900, 390, 1280].entries()) {
            await page.setViewportSize({ width, height: 900 });
            await defined(first).click({ button: 'right' });
            await expect(reopen).toBeVisible();
            await waitForSettledMotion(page);
            await page.screenshot({ path: testInfo.outputPath(`${colorScheme}-${step}-${width}.png`) });
            if (width === 390) {
              const move = menu.getByRole('menuitem', { name: 'Move to Backlog', exact: true });
              await move.scrollIntoViewIfNeeded();
              await expect(move).toBeInViewport({ ratio: 0.99 });
              await move.click({ trial: true });
            }
            await page.keyboard.press('Escape');
          }
        }
        await defined(first).click({ button: 'right' });
      } else {
        await more.click();
      }

      const nextBatch = () =>
        page.waitForResponse(
          (response) => response.request().method() === 'POST' && new URL(response.url()).pathname.endsWith('/batch'),
        );
      const batch = nextBatch();
      await expect(reopen).toBeEnabled();
      await reopen.click();
      const response = await batch;
      expect(response.ok()).toBe(true);
      const updates = response.request().postDataJSON().updates;
      expect(updates).toHaveLength(2);
      expect(updates).toEqual(
        expect.arrayContaining(
          archived.map((ticket) =>
            expect.objectContaining({
              id: ticket.qualified_id,
              status: 'not_started',
              up_next: true,
              expected_token: expect.any(String),
            }),
          ),
        ),
      );
      const get = (ticket: FullTicket) => server.request<FullTicket>(ticketPath(ticket));
      for (const ticket of archived) {
        const reopened = await get(ticket);
        expect(reopened).toMatchObject({ status: 'not_started', up_next: true });
        expect(reopened).not.toMatchObject({ completed_at: expect.any(String) });
        expect(reopened).not.toMatchObject({ verified_at: expect.any(String) });
      }
      expect(await get(untouched)).toMatchObject({ status: 'archive', updated_at: untouched.updated_at });
      await expect(defined(first)).toHaveCount(0);
      await expect(defined(second)).toHaveCount(0);
      await expect(row(untouched)).toContainText('Synthetic peer archive', { timeout: 5000 });

      await page.locator('.app-shell__work-area').focus();
      const undo = nextBatch();
      await page.keyboard.press(`${command}+z`);
      expect((await undo).ok()).toBe(true);
      for (const ticket of archived) expect(await get(ticket)).toMatchObject({ status: 'archive', up_next: false });
      await expect(defined(first)).toBeVisible();
      await expect(defined(second)).toBeVisible();
      await expect(row(untouched)).toContainText('Synthetic peer archive');
      expect(await get(untouched)).toMatchObject({ status: 'archive', updated_at: untouched.updated_at });
    } finally {
      await server.stop(page);
    }
  });
}
