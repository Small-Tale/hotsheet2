import type { ActivityEvent } from './api';

/**
 * A ticket highlight the server recorded from a ticket write (HS2-G3HJZH; `docs/15` §15.6.1): a ticket
 * started with initial thoughts, a progress note, a question, a follow-up created, a block, a test
 * phase, or a completion. Its shown text is the event's structured summary; what is said is
 * `detail.spoken`, worded by the person's AI tool or the server's template, and live narration says it
 * only when the server's importance score selected it (`detail.speak`).
 */
export interface TicketHighlight {
  kind: string;
  spoken: string;
  speak: boolean;
}

/** The highlight an activity event carries, or undefined for an ordinary tool event. */
export function ticketHighlight(event: Pick<ActivityEvent, 'detail'>): TicketHighlight | undefined {
  const detail = event.detail;
  if (detail === null || typeof detail !== 'object' || Array.isArray(detail)) return undefined;
  const fields = detail as Record<string, unknown>;
  // HS2-HR13S8: older servers and replayed records carry the original field.
  const kind = [fields.highlight, fields.milestone].find(
    (value): value is string => typeof value === 'string' && value.length > 0,
  );
  if (!kind || typeof fields.spoken !== 'string' || !fields.spoken.trim()) return undefined;
  return { kind, spoken: fields.spoken.trim(), speak: fields.speak === true };
}
