import { expect, type Page, test } from '@playwright/test';
import type { WebSocket } from 'ws';

import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

/**
 * HS2-PYP3P1: an orchestrated project's List follows its target lines on the `tickets` channel, not a long
 * poll. One real server plays this machine; another owner machine's display lines are pushed to it through
 * the hosted observations route (HS2-KB2Y51), so every change is a real server change. The tickets socket is
 * piped to the server the way the web host bridge pipes it: with the machine credential and the project's own
 * checkout. Synthetic tickets and ids only.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const OWNER = '01ARZ3NDEKTSV4RRFFQ69G5FA0';

interface Ticket {
  id: string;
  slug: string;
  connection_id: string;
}

const line = (ticket: Ticket, state: string) => ({
  owner_checkout_id: 'atlas',
  owner_label: 'Atlas',
  proposed: false,
  item: {
    step_id: `step-${ticket.slug}`,
    goal: { connection_id: 'goals', native_id: 'goal-atl-7' },
    goal_slug: 'ATL-7',
    target: { target_id: '01ARZ3NDEKTSV4RRFFQ69G5FJ8', connection_id: ticket.connection_id, native_id: ticket.id },
    slug: ticket.slug,
    project_label: 'API',
    location: 'local',
    state,
    level: 'confirmed',
  },
});

/** Pipe the project's tickets channel to the real server, as the bridge does; `drop` ends every open socket. */
async function routeTicketsChannel(page: Page, apiPath: string, server: Server) {
  const open = new Set<WebSocket>();
  let opened = 0;
  const target = new URL('/rt/tickets/ws', server.url);
  target.protocol = 'ws:';
  target.searchParams.set('secret', server.secret);
  target.searchParams.set('checkout', server.checkoutId);
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/tickets/ws`,
    (route) => {
      const upstream = openUpstreamSocket(route, target);
      if (!upstream) return;
      opened += 1;
      open.add(upstream);
      const pending: Array<string | Buffer> = [];
      route.onMessage((message) => {
        if (upstream.readyState === upstream.OPEN) upstream.send(message);
        else pending.push(message);
      });
      upstream.on('open', () => {
        for (const message of pending.splice(0)) upstream.send(message);
      });
      upstream.on('message', (data: Buffer, binary) => {
        if (upstream.readyState === upstream.OPEN) route.send(binary ? data : data.toString('utf8'));
      });
      upstream.on('close', () => open.delete(upstream));
    },
  );
  return {
    opened: () => opened,
    drop() {
      for (const socket of open) socket.close();
    },
  };
}

test('HS2-PYP3P1 an orchestrated List follows its target lines on the tickets channel', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ticket = await server.request<Ticket>('/tickets', 'POST', { title: 'Synthetic orchestrated work' });
    let sequence = 0;
    const push = (state: string) =>
      server.request(`/checkouts/${server.checkoutId}/target-line-observations`, 'PUT', {
        owner_server_id: OWNER,
        sequence: ++sequence,
        lines: [line(ticket, state)],
      });
    await push('ready');

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const targetLineReads: string[] = [];
    const channelPolls: string[] = [];
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Launch', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const path = incoming.pathname.slice(apiPath.length);
      if (path.endsWith('/orchestration/target-lines')) targetLineReads.push(incoming.searchParams.get('after') ?? '-');
      if (path === '/rt/tickets/poll') channelPolls.push(incoming.search);
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    const tickets = await routeTicketsChannel(page, apiPath, server);

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await page.getByRole('button', { name: 'Open Project', exact: true }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect(page.getByRole('tab', { name: 'Launch' })).toBeVisible();
    await page.locator('[data-segment-value="list"]').first().click();
    const state = page
      .locator(`[data-ticket-slug="${ticket.slug}"]`)
      .first()
      .locator('[data-row-context-line="true"] [data-context-line-part="state"]');
    await expect(state).toHaveText('Ready', { timeout: 30_000 });
    await expect.poll(() => tickets.opened()).toBeGreaterThan(0);

    // Each change on the server reaches the List through the channel; the one opening read is the only HTTP read.
    await push('waits_for_permission');
    await expect(state).toHaveText('Waits for permission', { timeout: 30_000 });
    expect(targetLineReads).toEqual(['-']);

    // The socket drops; the channel reconnects and the next change still arrives without a long poll.
    const before = tickets.opened();
    tickets.drop();
    await expect.poll(() => tickets.opened(), { timeout: 30_000 }).toBeGreaterThan(before);
    await push('waits_for_decision');
    await expect(state).toContainText('decision', { timeout: 30_000 });

    // Across the whole run, idle gaps and the reconnect included, nothing held or repeated a request: the one
    // opening read is the only target-lines read, and the channel never fell back to its long poll.
    expect(targetLineReads).toEqual(['-']);
    expect(channelPolls).toEqual([]);
  } finally {
    await server.stop(page);
  }
});
