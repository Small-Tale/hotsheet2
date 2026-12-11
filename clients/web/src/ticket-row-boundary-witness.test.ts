import { afterEach, describe, expect, it, vi } from 'vitest';

import { Api } from './api';
import { checkoutTicketCountsFixture } from './checkout-ticket-counts-fixture';
import { ServerResponseShapeError } from './server-response-parsers';

const counts = checkoutTicketCountsFixture({ total: 1, queued: 1, open: 1 });
const fixture = {
  store: 'synthetic-source',
  connection_id: 'synthetic-source',
  native_id: 'test-1',
  qualified_id: 'synthetic-source:test-1',
  id: 'test-1',
  slug: 'HS2-ROW1',
  title: 'Synthetic ticket',
  category: 'issue',
  priority: null,
  status: 'not_started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  created_at: null,
  updated_at: null,
  completed_at: null,
  verified_at: null,
  closed_at: null,
  close_reason: null,
  duplicate_of: null,
  claimed_by: null,
  claim_lease_expires_at: null,
  worker_label: null,
  claim_count: 0,
  auto_context: [],
};

function serve(body: unknown) {
  return vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json(body));
}

describe('HS2-55KMNR checkout row boundary', () => {
  afterEach(() => vi.restoreAllMocks());

  const checkout = 'synthetic-checkout';
  const client = () => new Api('/api', '', { trackBusy: false });

  it('refuses a slug-only full row in an ordinary flat checkout read', async () => {
    serve([{ slug: fixture.slug }]);
    await expect(client().checkoutTickets(checkout)).rejects.toThrow(ServerResponseShapeError);
  });

  it('refuses a full row missing its qualified identity in a counted page', async () => {
    serve({ items: [{ ...fixture, qualified_id: undefined }], counts });
    await expect(client().checkoutTicketPage(checkout)).rejects.toThrow(ServerResponseShapeError);
  });

  it('refuses a full row missing its qualified identity in a page without counts', async () => {
    serve({ items: [{ ...fixture, qualified_id: undefined }], counts: null });
    await expect(client().checkoutTicketRowsPage(checkout, 50)).rejects.toThrow(ServerResponseShapeError);
  });

  it('refuses a copy-title projection which omits a requested title', async () => {
    const fetch = serve({ items: [{ slug: fixture.slug, store: fixture.store }], counts: null });
    await expect(client().checkoutTicketRowsPaged(checkout, { fields: ' title , ' })).rejects.toThrow(
      ServerResponseShapeError,
    );
    const address = fetch.mock.calls[0]?.[0];
    if (typeof address !== 'string') throw new Error('Expected a checkout URL');
    expect(new URL(address, 'http://fixture.test').searchParams.get('fields')).toBe(' title , ');
  });

  it('requires a field surrounded by Unicode whitespace accepted by the server', async () => {
    serve([{ slug: fixture.slug, store: fixture.store }]);
    await expect(client().checkoutTickets(checkout, { fields: '\u0085title\u0085' })).rejects.toThrow(
      ServerResponseShapeError,
    );
  });

  it('validates the values of known fields returned by a projected response', async () => {
    serve([{ slug: fixture.slug, store: fixture.store, title: fixture.title, created_at: [] }]);
    await expect(client().checkoutTickets(checkout, { fields: 'title,created_at' })).rejects.toThrow(
      ServerResponseShapeError,
    );
  });

  it('accepts a full row with legacy omitted members and nullable wire fields', async () => {
    serve([{ ...fixture, feedback_needed: undefined, future_extension: { enabled: true } }]);
    await expect(client().checkoutTickets(checkout)).resolves.toMatchObject({
      items: [{ ...fixture, future_extension: { enabled: true } }],
    });
  });

  it('accepts a sparse page with requested details and group legitimately omitted', async () => {
    const projected = { slug: fixture.slug, store: fixture.store, title: fixture.title };
    serve({ items: [projected], counts: null });
    await expect(
      client().checkoutTicketRowsPage(checkout, 50, undefined, { fields: 'title,details,group' }),
    ).resolves.toMatchObject({ items: [projected], counts: null });
  });

  it('allows a counted projection to omit fields outside its request', async () => {
    const row = { slug: fixture.slug, store: fixture.store, title: fixture.title };
    serve({ items: [row], counts, expression_applied: true });
    await expect(client().checkoutTicketPage(checkout, 50, undefined, { fields: 'title' })).resolves.toEqual({
      items: [row],
      counts,
      expression_applied: true,
    });
  });

  it('requires a complete row when a projection contains only commas and whitespace', async () => {
    serve([{ slug: fixture.slug, store: fixture.store }]);
    await expect(client().checkoutTickets(checkout, { fields: ' , , ' })).rejects.toThrow(ServerResponseShapeError);
  });

  it('accepts a nullable requested field when the producer explicitly returns null', async () => {
    const projected = { slug: fixture.slug, store: fixture.store, closed_at: null };
    serve([projected]);
    await expect(client().checkoutTickets(checkout, { fields: 'closed_at' })).resolves.toMatchObject({
      items: [projected],
    });
  });
});
