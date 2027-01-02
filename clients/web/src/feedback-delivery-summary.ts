/**
 * What the person is told about where their saved note went (HS2-XG3RP6). The server routes a
 * person's note to the ticket's live claim, the AI that asked, the ticket's last session, or the
 * project's fallback, and reports why. These pure helpers turn that report into the toast and the
 * ticket inspector notice, naming the receiving session by its drawer tab title.
 */
import type { FeedbackDelivery, FeedbackRoute } from './api';

/** Why the session received the note, as a sentence about the session. */
const ROUTE_DETAIL: Readonly<Record<FeedbackRoute, string>> = {
  live_claim: 'It holds the claim on this ticket.',
  asker: 'It asked the question you answered.',
  last_session: 'It last worked on this ticket.',
  chosen_primary: 'It is the session you chose for feedback in this project.',
  primary: 'It is the feedback session for this project.',
  only_session: 'It is the only session in this project.',
  person_chose: 'You chose it.',
};

/** The sentence added when the ticket's last session was not connected (HS2-XG3RP6). */
export const LAST_SESSION_GONE = 'The session that last worked on this ticket is not connected.';

export interface FeedbackDeliveryNotice {
  title: string;
  detail: string;
}

/**
 * The ticket inspector notice for a delivered note: `Sent to Claude 2` with why, and a fallback
 * sentence when the ticket's last session was gone. `label` is the session's tab title (or tool).
 * A chooser, Start, or an unshared note has no notice: the app-level prompt or the toast covers it.
 */
export function feedbackDeliveryNotice(delivery: FeedbackDelivery, label: string): FeedbackDeliveryNotice | undefined {
  if (delivery.status !== 'sent' && delivery.status !== 'queued') return undefined;
  const detail = [
    delivery.route ? ROUTE_DETAIL[delivery.route] : undefined,
    delivery.status === 'queued' ? 'It receives the note after its current turn.' : undefined,
    delivery.fallback_from ? LAST_SESSION_GONE : undefined,
  ]
    .filter(Boolean)
    .join(' ');
  return { title: `${delivery.status === 'sent' ? 'Sent to' : 'Queued for'} ${label}`, detail };
}

/** The toast after a note is saved and delivered; names the session when its label is known. */
export function feedbackDeliveryToast(delivery: FeedbackDelivery, label: string | undefined): string | undefined {
  const gone = delivery.status !== 'not_shared' && delivery.fallback_from ? ` ${LAST_SESSION_GONE}` : '';
  const who = label ?? 'the AI session';
  if (delivery.status === 'sent') return `Your note was sent to ${who}.${gone}`;
  if (delivery.status === 'queued')
    return `${label ?? 'The AI session'} receives your note after its current turn.${gone}`;
  // HS2-H9Z9KZ: delivery is best-effort; the note stays on the ticket for the AI's next read.
  if (delivery.status === 'not_shared') return 'Saved, but the AI session could not be told right now.';
  return undefined;
}
