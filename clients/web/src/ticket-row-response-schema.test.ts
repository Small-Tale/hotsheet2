import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import { defined } from './test-defined';
import { ticketRowReplySchema, ticketRowResponseSchema } from './ticket-row-response-schema';

const complete = {
  connection_id: 'fixture-source',
  native_id: 'fixture-ticket',
  qualified_id: 'fixture-source:fixture-ticket',
  id: 'fixture-ticket',
  slug: 'HS2-SYNTHETIC',
  title: 'Synthetic ticket',
  up_next: false,
  tags: ['sample'],
  blocked_by: [],
  claim_count: 0,
};

describe('HS2-55KMNR ticket row responses', () => {
  it('covers the documented compact and expanded row fields plus checkout store metadata', () => {
    const contract = parse(
      readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8'),
    ) as {
      components: { schemas: Record<string, { properties: Record<string, unknown> }> };
    };
    const { Ticket, TicketRow } = contract.components.schemas;
    const fields = new Set([
      ...Object.keys(defined(Ticket).properties),
      ...Object.keys(defined(TicketRow).properties),
      'store',
    ]);
    expect(Object.keys(ticketRowReplySchema.shape).sort()).toEqual([...fields].sort());
  });

  it.each([undefined, '', ' , , '])('treats a blank projection (%s) as a complete row', (fields) => {
    const schema = ticketRowResponseSchema(fields);
    expect(schema.parse(complete)).toEqual({ ...complete, feedback_needed: false });
    expect(schema.safeParse({ slug: complete.slug }).success).toBe(false);
  });

  it.each(Object.keys(complete))('requires %s in a complete row', (key) => {
    const incomplete = { ...complete, [key]: undefined };
    expect(ticketRowReplySchema.safeParse(incomplete).success).toBe(false);
  });

  it('accepts omitted newer members and validates old nullable members when present', () => {
    const legacy = { ...complete, closed_at: null, status: null };
    expect(ticketRowReplySchema.parse(legacy)).toEqual({ ...legacy, feedback_needed: false });
    expect(ticketRowReplySchema.safeParse({ ...legacy, closed_at: [] }).success).toBe(false);
    expect(ticketRowReplySchema.safeParse({ ...legacy, feedback_needed: 'yes' }).success).toBe(false);
    expect(ticketRowReplySchema.safeParse({ ...legacy, needs_review: 'yes' }).success).toBe(false);
  });

  it('requires slug and every requested field emitted by both producers', () => {
    const schema = ticketRowResponseSchema(' title , closed_at, title , , ');
    const projected = { slug: complete.slug, title: complete.title, closed_at: null, store: 'fixture-source' };
    expect(schema.parse(projected)).toEqual(projected);
    for (const key of ['slug', 'title', 'closed_at']) {
      const result = schema.safeParse({ ...projected, [key]: undefined });
      expect(result.success).toBe(false);
      if (result.success) throw new Error('Expected an incomplete ticket row');
      expect(result.error.issues.map((issue) => issue.path)).toContainEqual([key]);
    }
  });

  it('requires a newer guaranteed field only when it was explicitly requested', () => {
    const schema = ticketRowResponseSchema('feedback_needed');
    const row = { slug: complete.slug };
    expect(schema.safeParse(row).success).toBe(false);
    expect(schema.parse({ ...row, feedback_needed: false })).toEqual({ ...row, feedback_needed: false });
  });

  it('accepts fields a source or compact mode can intentionally omit', () => {
    const schema = ticketRowResponseSchema('title,details,group,attachments,claim_history,milestone,notes');
    const compact = { slug: complete.slug, title: complete.title };
    expect(schema.parse(compact)).toEqual(compact);
    const extended = { ...compact, details: 'Details', group: null, attachments: [], claim_history: [] };
    expect(schema.parse(extended)).toEqual(extended);
  });

  it('validates known optional values even when another field was requested', () => {
    const schema = ticketRowResponseSchema('title');
    const row = { slug: complete.slug, title: complete.title };
    for (const badField of [
      { qualified_id: 123 },
      { created_at: ['unexpected'] },
      { store: [] },
      { claim_count: -1 },
      { group: false },
      { created_by: { role: 'unknown' } },
      { claim_standing: { kind: 'lost' } },
      { auto_context: [{ source: 'fixture', key: 'hint' }] },
      { attachments: [{ filename: 'example.txt' }] },
    ]) {
      expect(schema.safeParse({ ...row, ...badField }).success).toBe(false);
    }
  });

  it('preserves extension data at the row and nested provider boundaries', () => {
    const schema = ticketRowResponseSchema('title,attachments,notes');
    const row = {
      slug: complete.slug,
      title: complete.title,
      extension: { available: true },
      attachments: [{ id: 'attachment-1', filename: 'fixture.txt', mime_type: 'text/plain' }],
      notes: [{ id: 'note-1', text: 'Synthetic note', kind: 'note', authored_at: 'fixture-clock' }],
    };
    expect(schema.parse(row)).toEqual(row);
  });
});
