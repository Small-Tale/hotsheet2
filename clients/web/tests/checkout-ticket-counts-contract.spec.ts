import { expect, test } from '@playwright/test';

import { Api } from '../src/api';
import { ticketBoardGroupTotal } from '../src/ticket-board-layout';
import { realTicketServer } from './real-ticket-server';

test('HS2-BDE4K9 reads real checkout counts and preserves the count-free page', async () => {
  const server = await realTicketServer();
  try {
    const started = await server.request<{ id: string }>('/tickets', 'POST', { title: 'Synthetic started ticket' });
    await server.request(`/tickets/${started.id}`, 'PATCH', { status: 'started' });
    await server.request('/tickets', 'POST', { title: 'Synthetic queued ticket' });
    const client = new Api(server.url, server.secret, { trackBusy: false });

    const page = await client.checkoutTicketPage(server.checkoutId);
    expect(page.counts).toMatchObject({ total: 2, queued: 2, open: 2, started: 1, completed_today: 0 });
    expect(page.counts.completion_trend).toEqual(Array.from({ length: 7 }, () => 0));
    expect(page.counts.sources).toEqual([
      expect.objectContaining({ source: expect.any(String), started: 1, completed_today: 0 }),
    ]);
    expect(ticketBoardGroupTotal('not-started', 0, 'all', page.counts, false)).toBe(1);
    expect(ticketBoardGroupTotal('started', 0, 'all', page.counts, false)).toBe(1);

    const uncounted = await client.checkoutTicketRowsPage(server.checkoutId, 200);
    expect(uncounted.counts).toBeNull();
    expect(uncounted.items).toEqual(page.items);
  } finally {
    await server.stop();
  }
});
