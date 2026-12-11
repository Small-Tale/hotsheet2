import { expect, test } from '@playwright/test';

import { Api } from '../src/api';
import { ticketRowReplySchema, ticketRowResponseSchema } from '../src/ticket-row-response-schema';
import { realTicketServer } from './real-ticket-server';

test('HS2-55KMNR reads real full and projected checkout rows through the client', async () => {
  const server = await realTicketServer();
  try {
    const title = 'Synthetic row projection';
    const details = 'Synthetic ticket details';
    const { id, slug } = await server.request<{ id: string; slug: string }>('/tickets', 'POST', { title, details });
    const client = new Api(server.url, server.secret, { trackBusy: false });
    const checkout = server.checkoutId;
    const full = await client.checkoutTickets(checkout);
    expect(full.items).toHaveLength(1);
    expect(ticketRowReplySchema.array().parse(full.items)).toEqual(full.items);
    expect(full.items[0]).toMatchObject({
      connection_id: expect.any(String),
      native_id: id,
      qualified_id: expect.any(String),
      slug,
      title,
      closed_at: null,
      up_next: false,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
    });
    expect(full.items[0]).not.toHaveProperty('details');

    const page = await client.checkoutTicketPage(checkout);
    expect(page.items).toEqual(full.items);
    expect(page.counts.total).toBe(1);
    const uncounted = await client.checkoutTicketRowsPage(checkout, 1);
    expect(uncounted.items).toEqual(full.items);
    expect(uncounted.counts).toBeNull();

    const expected = { slug, store: expect.any(String), title, closed_at: null };
    const projection = { fields: ' \u0085title\u0085, closed_at, details, group, ' };
    const projectedRows = ticketRowResponseSchema(projection.fields).array();
    const sparse = await client.checkoutTicketRowsPaged(checkout, projection);
    expect(sparse.items).toEqual([expected]);
    expect(projectedRows.parse(sparse.items)).toEqual(sparse.items);
    expect(sparse.sourceErrors).toEqual([]);
    const expanded = await client.checkoutTickets(checkout, { ...projection, compact: false });
    expect(expanded.items).toEqual([{ ...expected, details }]);
    expect(projectedRows.parse(expanded.items)).toEqual(expanded.items);
  } finally {
    await server.stop();
  }
});
