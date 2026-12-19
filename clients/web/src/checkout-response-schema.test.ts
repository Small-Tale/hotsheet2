import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import { checkoutReplySchema, checkoutSchema, ticketSourceSchema } from './checkout-response-schema';
import { defined } from './test-defined';

const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
  components: { schemas: Record<string, { required: string[]; properties: Record<string, unknown> }> };
};

describe('HS2-D3SXNB checkout schemas', () => {
  it.each([
    { name: 'Checkout', schema: checkoutSchema },
    { name: 'TicketSource', schema: ticketSourceSchema },
  ])('matches the OpenAPI $name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...documented.required].sort());
  });

  it('keeps sources as the only legacy omission', () => {
    const legacy = { id: 'fixture', root: '/synthetic/project', alias: 'fixture', stores: [] };
    expect(checkoutSchema.safeParse(legacy).success).toBe(false);
    expect(checkoutReplySchema.safeParse(legacy).success).toBe(true);
    expect(checkoutSchema.safeParse({ ...legacy, sources: [] }).success).toBe(true);
    expect(checkoutReplySchema.safeParse({ ...legacy, sources: null }).success).toBe(false);
    expect(checkoutReplySchema.safeParse({ ...legacy, stores: undefined }).success).toBe(false);
  });
});
