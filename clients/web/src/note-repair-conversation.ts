import type { ConversationMessage } from './ai-conversation';
import { errorText } from './json-value';
import { type NoteRepairProposal, parseNoteRepairProposal } from './note-repair-proposal';

/** What the repair conversation asks the person right now (HS2-YP9WXV). */
export type NoteRepairTurn =
  | { show: false }
  | { show: true; proposal: NoteRepairProposal; issue?: undefined }
  | { show: true; proposal?: undefined; issue: string };

export interface NoteRepairTurnInput {
  messages: readonly ConversationMessage[];
  noteId: string;
  /** The transcript length when the repair prompt was sent: earlier messages belong to other work. */
  firstResponseIndex: number;
  /** The transcript length when the person chose Discuss; the question waits for a reply after it. */
  discussFrom?: number;
  busy: boolean;
  error?: string;
}

/**
 * The conversation asks about the proposed changes once the AI has replied and is idle. The newest
 * reply that parses as a proposal wins, so a prose answer during a discussion keeps the last proposal;
 * with no proposal at all the question shows why, and the person can still discuss or close.
 */
export function noteRepairTurn({
  messages,
  noteId,
  firstResponseIndex,
  discussFrom,
  busy,
  error,
}: NoteRepairTurnInput): NoteRepairTurn {
  if (busy) return { show: false };
  const replies = (from: number) =>
    messages.slice(from).filter((item) => item.role === 'assistant' && item.status === 'completed');
  const all = replies(firstResponseIndex);
  // A failed turn asks again at once, so the person can discuss or close instead of waiting.
  if (!error && replies(Math.max(discussFrom ?? firstResponseIndex, firstResponseIndex)).length === 0)
    return { show: false };
  if (all.length === 0) return { show: true, issue: String(error) };
  const attempts = [...all].reverse().map((reply): NoteRepairTurn => {
    try {
      return { show: true, proposal: parseNoteRepairProposal(reply.content, noteId) };
    } catch (reason) {
      return { show: true, issue: errorText(reason) };
    }
  });
  return attempts.find((attempt) => attempt.show && attempt.proposal) ?? attempts[0] ?? { show: false };
}
