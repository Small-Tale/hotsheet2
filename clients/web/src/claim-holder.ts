import type { TicketRow as WireTicketRow } from './api';

/** The holder name shown for a claim from a separate Hot Sheet server (HS2-DQJPW0). */
export const REMOTE_CLAIM_HOLDER = 'Remote server';

/** The server's marker for a holder whose label this machine cannot decrypt (`claim_gate::UNREADABLE_HOLDER`). */
export const UNREADABLE_CLAIM_HOLDER_MARKER = '(holder unreadable: configuration key not available)';
/** HS2-T0ENZG: how ticket views name that holder. */
export const UNREADABLE_CLAIM_HOLDER = 'Unreadable holder';

/** A claim holder as ticket views name it: the unreadable-holder marker reads as a short name. */
export function readableClaimHolder(holder: string): string {
  return holder === UNREADABLE_CLAIM_HOLDER_MARKER ? UNREADABLE_CLAIM_HOLDER : holder;
}

/**
 * Who holds a ticket's live claim, for row and inspector labels. A claim made by a separate Hot Sheet
 * server and seen through the synced store names that server rather than its worker, whose name is
 * local to that machine (HS2-DQJPW0). A claim whose origin is unknown (written before hosts were
 * recorded) keeps its worker name.
 */
export function claimHolderName(ticket: Pick<WireTicketRow, 'worker_label' | 'claimed_by' | 'claim_origin'>): string {
  if (ticket.claim_origin === 'remote') return REMOTE_CLAIM_HOLDER;
  return readableClaimHolder(ticket.worker_label || ticket.claimed_by || 'AI');
}
