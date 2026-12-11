import type { Api, CheckoutTicketProjectionQuery } from './api';
import { type ClipboardTicket, deduplicateTitle } from './ticket-operations';
import type { ProjectedTicketRow } from './ticket-row-response-schema';
import { copiedTicketPlacement } from './ticket-transfer';

/** A ticket a copy created, for selection, undo/redo and rollback. */
export interface CopiedTicket {
  id: string;
  slug: string;
  status: string;
}

/** The destination calls one copy makes; `Api` satisfies it. */
export type TicketCopyApi = Pick<
  Api,
  'copyTicketInto' | 'checkoutTicket' | 'createCheckoutTicket' | 'updateCheckoutTicket' | 'copyAttachment'
> & {
  checkoutTicketRowsPaged(
    checkout: string,
    query: CheckoutTicketProjectionQuery,
  ): Promise<{ items: ProjectedTicketRow[]; sourceErrors: string[] }>;
};

export interface TicketCopyRequest {
  /** The destination checkout. */
  readonly destination: string;
  /** The checkout the sources were read through. */
  readonly sourceCheckout: string;
  /** Whether one server hosts both projects, so the server's copy route can carry each ticket. */
  readonly sameHost: boolean;
  /** A fresh operation id per ticket, the transfer's idempotency key. */
  readonly operationId: () => string;
}

/**
 * HS2-3AJS22: the one ticket copy that paste and drag share. Titles are de-duplicated against
 * every destination title (bounded pages, HS2-CYXS0N), and each copy starts Not Started with the
 * source's Up Next. On one host, the server's `ticket-copies` route carries notes with their
 * authorship and activity notes, attachments, the creator and source provenance, and drops
 * dependencies. Across hosts, the client re-creates the ticket with the same note metadata.
 * Each created ticket is appended to `created` as soon as it exists, so the caller can roll back.
 */
export async function copyTicketsInto(
  api: TicketCopyApi,
  sources: readonly ClipboardTicket[],
  request: TicketCopyRequest,
  created: CopiedTicket[],
): Promise<void> {
  const destinationRows = await api.checkoutTicketRowsPaged(request.destination, { fields: 'title' });
  if (destinationRows.sourceErrors.length)
    throw new Error(
      `Cannot check destination titles while a ticket source is unavailable: ${destinationRows.sourceErrors.join(' · ')}`,
    );
  const titles = destinationRows.items.map((ticket) => {
    if (ticket.title === undefined) throw new Error('A destination ticket is missing its title.');
    return ticket.title;
  });
  for (const source of sources) {
    const title = deduplicateTitle(source.title, titles);
    titles.push(title);
    if (request.sameHost) {
      const outcome = await api.copyTicketInto(
        request.destination,
        { connection_id: source.connection_id, native_id: source.native_id },
        {
          source_checkout: request.sourceCheckout,
          operation_id: request.operationId(),
          title,
          keep_up_next: true,
          drop_dependencies: true,
        },
      );
      const { ticket } = await api.checkoutTicket(
        request.destination,
        `${outcome.destination.connection_id}:${outcome.destination.native_id}`,
      );
      created.push({ id: ticket.qualified_id, slug: ticket.slug, status: ticket.status ?? 'not_started' });
      continue;
    }
    let ticket = await api.createCheckoutTicket(request.destination, {
      title,
      details: source.details,
      category: source.category || 'issue',
      priority: source.priority,
      ...copiedTicketPlacement(source),
      tags: source.tags,
    });
    created.push({ id: ticket.qualified_id, slug: ticket.slug, status: ticket.status ?? 'not_started' });
    for (const note of source.notes)
      ticket = (
        await api.updateCheckoutTicket(request.destination, ticket.qualified_id, {
          note: note.text,
          note_kind: note.kind,
          note_summary: note.summary,
          note_confidence: note.confidence,
          // A copied note keeps its author; `null` keeps unknown authorship unattributed
          // rather than claiming the copier wrote it (HS2-XF81CJ).
          actor: note.actor ?? null,
        })
      ).ticket;
    for (const attachment of source.attachments)
      ticket = await api.copyAttachment(
        { connection_id: source.connection_id, native_id: source.native_id, attachment_id: attachment.id },
        { connection_id: ticket.connection_id, native_id: ticket.native_id },
      );
  }
}
