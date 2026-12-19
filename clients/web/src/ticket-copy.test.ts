import { describe, expect, it, vi } from 'vitest';

import type { TransferOutcome } from './api';
import { defined } from './test-defined';
import { copyTicketsInto, type TicketCopyApi } from './ticket-copy';
import type { ClipboardTicket } from './ticket-operations';

const source = (title: string, extra: Partial<ClipboardTicket> = {}): ClipboardTicket => ({
  id: title,
  slug: `SRC-${title}`,
  connection_id: 'source-git',
  native_id: title,
  title,
  details: 'details',
  category: 'bug',
  status: 'started',
  up_next: true,
  tags: ['ui'],
  notes: [
    { kind: 'activity', text: 'agent progress', summary: 'Progress', actor: { role: 'ai', id: 'fixture-ai' } },
    { kind: 'regular', text: 'context', confidence: 80 },
  ],
  attachments: [{ id: 'a1', filename: 'capture.png' }],
  ...extra,
});

function fakeApi(existingTitles: string[], sourceErrors: string[] = []) {
  let next = 0;
  const created = (connection: string) => {
    next += 1;
    return {
      qualified_id: `${connection}:${next}`,
      connection_id: connection,
      native_id: String(next),
      slug: `DST-${next}`,
      status: 'not_started',
    };
  };
  const api = {
    checkoutTicketRowsPaged: vi.fn(async () => ({
      items: existingTitles.map((title) => ({ title })),
      sourceErrors,
    })),
    copyTicketInto: vi.fn<
      (checkout: string, source: unknown, options: Record<string, unknown>) => Promise<TransferOutcome>
    >(async () => ({
      operation_id: 'op',
      source: { connection_id: 'source-git', native_id: 'x' },
      destination: { connection_id: 'dest-git', native_id: 'copied' },
      moved: false,
    })),
    checkoutTicket: vi.fn(async (_checkout: string, id: string) => ({
      store: 'dest',
      ticket: { ...created('dest-git'), qualified_id: id },
    })),
    createCheckoutTicket: vi.fn(async () => created('dest-git')),
    updateCheckoutTicket: vi.fn<
      (
        checkout: string,
        id: string,
        value: Record<string, unknown>,
      ) => Promise<{ ticket: { qualified_id: string; connection_id: string; native_id: string } }>
    >(async (_checkout, id) => ({
      ticket: { qualified_id: id, connection_id: 'dest-git', native_id: defined(id.split(':')[1]) },
    })),
    copyAttachment: vi.fn(async (_from: unknown, to: { connection_id: string; native_id: string }) => ({
      qualified_id: `${to.connection_id}:${to.native_id}`,
      ...to,
    })),
  };
  return api;
}

describe('ticket copy (HS2-3AJS22)', () => {
  it('copies through the server route on one host with de-duplicated titles and copy options', async () => {
    const api = fakeApi(['Login bug', 'Login bug (Copy)']),
      created: { id: string; slug: string; status: string }[] = [];
    let operation = 0;
    await copyTicketsInto(
      api as unknown as TicketCopyApi,
      [source('Login bug'), source('Login bug')],
      { destination: 'dest', sourceCheckout: 'src', sameHost: true, operationId: () => `op-${++operation}` },
      created,
    );
    expect(api.checkoutTicketRowsPaged).toHaveBeenCalledWith('dest', { fields: 'title' });
    expect(api.copyTicketInto.mock.calls.map((call) => call[2])).toEqual([
      {
        source_checkout: 'src',
        operation_id: 'op-1',
        title: 'Login bug (Copy 2)',
        keep_up_next: true,
        drop_dependencies: true,
      },
      {
        source_checkout: 'src',
        operation_id: 'op-2',
        title: 'Login bug (Copy 3)',
        keep_up_next: true,
        drop_dependencies: true,
      },
    ]);
    expect(api.checkoutTicket).toHaveBeenCalledWith('dest', 'dest-git:copied');
    expect(api.createCheckoutTicket).not.toHaveBeenCalled();
    expect(created).toHaveLength(2);
  });

  it('re-creates the ticket across hosts with every note, its authorship, and attachments', async () => {
    const api = fakeApi([]),
      created: { id: string; slug: string; status: string }[] = [];
    await copyTicketsInto(
      api as unknown as TicketCopyApi,
      [source('Search', { category: '' })],
      { destination: 'dest', sourceCheckout: 'src', sameHost: false, operationId: () => 'unused' },
      created,
    );
    expect(api.copyTicketInto).not.toHaveBeenCalled();
    expect(api.createCheckoutTicket).toHaveBeenCalledWith('dest', {
      title: 'Search',
      details: 'details',
      category: 'issue',
      priority: undefined,
      status: 'not_started',
      up_next: true,
      tags: ['ui'],
    });
    expect(api.updateCheckoutTicket.mock.calls.map((call) => call[2])).toEqual([
      {
        note: 'agent progress',
        note_kind: 'activity',
        note_summary: 'Progress',
        note_confidence: undefined,
        actor: { role: 'ai', id: 'fixture-ai' },
      },
      { note: 'context', note_kind: 'regular', note_summary: undefined, note_confidence: 80, actor: null },
    ]);
    expect(api.copyAttachment).toHaveBeenCalledWith(
      { connection_id: 'source-git', native_id: 'Search', attachment_id: 'a1' },
      { connection_id: 'dest-git', native_id: '1' },
    );
    expect(created).toEqual([{ id: 'dest-git:1', slug: 'DST-1', status: 'not_started' }]);
  });

  it('refuses before copying while a destination source cannot list its titles', async () => {
    const api = fakeApi([], ['GitHub is offline']),
      created: { id: string; slug: string; status: string }[] = [];
    await expect(
      copyTicketsInto(
        api as unknown as TicketCopyApi,
        [source('Login bug')],
        { destination: 'dest', sourceCheckout: 'src', sameHost: true, operationId: () => 'op' },
        created,
      ),
    ).rejects.toThrow('Cannot check destination titles while a ticket source is unavailable: GitHub is offline');
    expect(api.copyTicketInto).not.toHaveBeenCalled();
    expect(created).toEqual([]);
  });

  it('keeps the tickets created before a failure for the caller to roll back', async () => {
    const api = fakeApi([]),
      created: { id: string; slug: string; status: string }[] = [];
    api.copyTicketInto.mockResolvedValueOnce({
      operation_id: 'op',
      source: { connection_id: 'source-git', native_id: 'x' },
      destination: { connection_id: 'dest-git', native_id: 'first' },
      moved: false,
    });
    api.copyTicketInto.mockRejectedValueOnce(new Error('copy refused'));
    await expect(
      copyTicketsInto(
        api as unknown as TicketCopyApi,
        [source('One'), source('Two')],
        { destination: 'dest', sourceCheckout: 'src', sameHost: true, operationId: () => 'op' },
        created,
      ),
    ).rejects.toThrow('copy refused');
    expect(created.map((ticket) => ticket.id)).toEqual(['dest-git:first']);
  });
});
