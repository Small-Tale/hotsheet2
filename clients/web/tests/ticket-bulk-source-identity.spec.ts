import { execFile } from 'node:child_process';
import { rename } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import type { FullTicket, TicketRow } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

const execute = promisify(execFile);
const peerStorePath = (primary: string) => join(dirname(primary), 'peer-tickets');

function sharedTicketServer() {
  return realTicketServer({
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
      const groups = [{ status: 'not_started', count: 1 }] as const;
      await seedLocalGitTickets(fixture, groups);
      await seedLocalGitTickets({ ...fixture, store }, groups);
    },
  });
}

for (const { selection, scope } of [
  { selection: 'one source copy', scope: 'one' },
  { selection: 'both source copies', scope: 'both' },
] as const) {
  test(`archives ${selection} of a shared native ticket (HS2-MKR1CZ)`, async ({ page }) => {
    const server = await sharedTicketServer();
    try {
      const stores = [server.store, peerStorePath(server.store)];
      const { checkout } = await server.request<{ checkout: { id: string } }>('/projects/open', 'POST', {
        root: server.root,
        stores,
      });
      const checkoutPath = `/checkouts/${checkout.id}`;
      const items = await server.request<TicketRow[]>(`${checkoutPath}/tickets`);
      expect(items).toHaveLength(2);
      const primary = items.at(0);
      const peer = items.at(1);
      if (!primary || !peer) throw new Error('Expected both seeded source rows');
      expect(primary.native_id).toBe(peer.native_id);
      expect(primary.updated_at).toBe(peer.updated_at);
      expect(primary.qualified_id).not.toBe(peer.qualified_id);

      const apiPath = `/__hotsheet/project-api/${checkout.id}`;
      await routeProjectChangeSocket(page, server, checkout.id);
      await page.route(/\/__hotsheet\/folders\/choose$/, (route) => route.fulfill({ json: { path: server.root } }));
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: { id: checkout.id, root: server.root, name: 'Synthetic shared tickets', stores, apiPath },
        }),
      );
      await page.route(`**${apiPath}/**`, async (route) => {
        const request = route.request();
        const incoming = new URL(request.url());
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
        });
        await route.fulfill({ response });
      });
      await page.setViewportSize({ width: 1280, height: 900 });
      await page.goto('/');
      await openMockedProject(page);
      const row = (ticket: TicketRow) =>
        page.locator(`[data-action="select-ticket-row"][data-ticket-key="${ticket.qualified_id}"]`);
      await expect(row(primary)).toBeVisible();
      await expect(row(peer)).toBeVisible();
      await row(peer).click();
      if (scope === 'both') await row(primary).click({ modifiers: ['ControlOrMeta'] });
      await row(peer).click({ button: 'right' });
      const responsePromise = page.waitForResponse(
        (response) =>
          response.request().method() === 'POST' &&
          new URL(response.url()).pathname === `${apiPath}${checkoutPath}/batch`,
      );
      await page.locator('[data-context-menu="ticket"] [data-context-action="Archive ticket"]').click();
      const response = await responsePromise;
      expect(response.ok(), await response.text()).toBe(true);

      const expected = scope === 'both' ? [primary.qualified_id, peer.qualified_id].sort() : [peer.qualified_id];
      const request = response.request().postDataJSON() as { updates: Array<{ id: string }> };
      const updates = (await response.json()) as FullTicket[];
      expect(request.updates.map((item) => item.id).sort()).toEqual(expected);
      expect(updates.map((ticket) => ticket.qualified_id).sort()).toEqual(expected);
      const read = (ticket: TicketRow) =>
        server.request<FullTicket>(`${checkoutPath}/tickets/${encodeURIComponent(ticket.qualified_id)}`);
      expect((await read(peer)).status).toBe('archive');
      expect((await read(primary)).status).toBe(scope === 'both' ? 'archive' : 'not_started');
      await expect(row(peer)).toHaveCount(0);
      if (scope === 'both') await expect(row(primary)).toHaveCount(0);
      else await expect(row(primary)).toBeVisible();
    } finally {
      await server.stop(page);
    }
  });
}

test('refuses an unavailable batch source without changing its matching sibling (HS2-MKR1CZ)', async ({ page }) => {
  const server = await sharedTicketServer();
  const secondStore = peerStorePath(server.store);
  try {
    const stores = [server.store, secondStore];
    const checkout = await server.request<{ id: string; sources: Array<{ connection_id: string; locator: string }> }>(
      '/checkouts',
      'POST',
      { root: server.root, stores },
    );
    const peer = checkout.sources.find((source) => source.locator === secondStore);
    const primary = (await server.request<FullTicket[]>('/tickets')).at(0);
    if (!peer || !primary) throw new Error('Expected the registered peer and the hosted source ticket');
    const checkoutPath = `/checkouts/${checkout.id}`;
    const peerId = `${peer.connection_id}:${primary.id}`;
    const movedStore = `${secondStore}-offline`;
    await rename(secondStore, movedStore);
    try {
      await expect(
        server.request(`${checkoutPath}/batch`, 'POST', {
          updates: [{ id: peerId, status: 'archive', expected_token: primary.updated_at }],
        }),
      ).rejects.toThrow(/^POST \S+\/batch: 409 /u);
      const unchanged = await server.request<FullTicket>(`/tickets/${primary.id}`);
      expect(unchanged.status).toBe('not_started');
      expect(unchanged.updated_at).toBe(primary.updated_at);
    } finally {
      await rename(movedStore, secondStore);
    }
    const restored = await server.request<FullTicket>(`${checkoutPath}/tickets/${encodeURIComponent(peerId)}`);
    expect(restored.status).toBe('not_started');
    expect(restored.updated_at).toBe(primary.updated_at);
  } finally {
    await server.stop(page);
  }
});
