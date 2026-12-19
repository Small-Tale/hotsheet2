import { readFileSync } from 'node:fs';

import { afterEach, describe, expect, it, vi } from 'vitest';
import { parse } from 'yaml';

import { Api } from './api';
import { checkoutTicketCountsSchema, sourceCompletionSchema } from './checkout-ticket-counts-schema';
import { ServerResponseShapeError } from './server-response-parsers';
import { defined } from './test-defined';
import { ticketBoardGroupTotal } from './ticket-board-layout';

const established = {
  total: 8,
  queued: 6,
  backlog: 1,
  archive: 1,
  open: 5,
  up_next: 2,
  active: 1,
  started: 2,
  completed_today: 0,
};

function returnCounts(counts: unknown) {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({ items: [], counts }));
  return new Api('/api', '', { trackBusy: false }).checkoutTicketPage('synthetic-checkout');
}

describe('HS2-BDE4K9 checkout counts contract', () => {
  const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
    components: { schemas: Record<string, { required: string[]; properties: Record<string, unknown> }> };
  };

  it.each([
    { name: 'CheckoutTicketCounts', schema: checkoutTicketCountsSchema },
    { name: 'SourceCompletion', schema: sourceCompletionSchema },
  ])('matches the OpenAPI $name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key)
      .sort();
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required).toEqual([...documented.required].sort());
  });

  it('describes both counted and count-free pages', () => {
    expect(contract.components.schemas.CheckoutTicketPage?.properties.counts).toEqual({
      oneOf: [{ $ref: '#/components/schemas/CheckoutTicketCounts' }, { type: 'null' }],
    });
  });
});

describe('HS2-BDE4K9 the ordinary counted checkout response boundary', () => {
  afterEach(() => vi.restoreAllMocks());

  it('rejects a missing open count before a board column can compute NaN', async () => {
    const readColumn = async () =>
      ticketBoardGroupTotal(
        'not-started',
        0,
        'all',
        (await returnCounts({ ...established, open: undefined })).counts,
        false,
      );
    await expect(readColumn()).rejects.toThrow(ServerResponseShapeError);
  });

  it.each([
    { started: '2' },
    { backlog: -1 },
    { active: 1.5 },
    { completion_trend: [0, '2'] },
    { sources: [{ source: 'synthetic', started: 1, completed_today: null, completion_trend: [0] }] },
  ])('rejects an invalid scalar or nested count value %j', async (override) => {
    await expect(returnCounts({ ...established, ...override })).rejects.toThrow(ServerResponseShapeError);
  });

  it('accepts established counts while preserving a later extension and omitted additions', async () => {
    const counts = { ...established, future: { sample: 5 } };
    const page = await returnCounts(counts);
    expect(page.counts).toEqual(counts);
    expect(ticketBoardGroupTotal('not-started', 0, 'all', page.counts, false)).toBe(3);
  });

  it('accepts the current nested completion data', async () => {
    const counts = {
      ...established,
      verified: 1,
      completion_trend: [0, 2],
      sources: [{ source: 'synthetic', started: 2, completed_today: 0, completion_trend: [0, 2] }],
    };
    await expect(returnCounts(counts)).resolves.toMatchObject({ counts });
  });
});
