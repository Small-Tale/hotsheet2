import type { NoteActor } from './api';
import { aiToolName } from './note-authorship';

/**
 * Whether an AI filed the ticket on its own initiative (HS2-9FPHWY). A ticket an AI created
 * because a person asked for it (`on_behalf_of: human`, HS2-BZQ5V6) is the person's ticket:
 * it is neither quiet nor matched by `is:ai-created`.
 */
export function isAiInitiatedCreator(createdBy: NoteActor | undefined): boolean {
  return createdBy?.role === 'ai' && createdBy.on_behalf_of === undefined;
}

/**
 * Whether a `created-by:` search value names this creator (HS2-F3WJ5Z): the actor id or the
 * role (`human`, `ai`, `system`), ASCII case-insensitive. A ticket with no recorded creator never
 * matches. Mirrors `NoteActor::matches_creator` in Rust and the index's SQL.
 */
export function creatorMatches(createdBy: NoteActor | undefined, value: string): boolean {
  const wanted = asciiLower(value.trim());
  return (
    Boolean(wanted) &&
    createdBy !== undefined &&
    (asciiLower(createdBy.role) === wanted || (createdBy.id !== undefined && asciiLower(createdBy.id) === wanted))
  );
}

const asciiLower = (value: string) => value.replace(/[A-Z]/g, (letter) => letter.toLowerCase());

/**
 * The accessible label a ticket summary shows for an AI-created ticket (HS2-9FPHWY), or
 * `undefined` when the ticket keeps the prominent presentation: a person, Hot Sheet itself,
 * an AI acting for a person (HS2-BZQ5V6), or an unknown creator (tickets created before the
 * field existed, unspecified callers, and external providers) are never marked as AI-created.
 */
export function aiCreatorLabel(createdBy: NoteActor | undefined): string | undefined {
  if (!createdBy || !isAiInitiatedCreator(createdBy)) return undefined;
  const tool = aiToolName(createdBy.id);
  return tool === 'AI' ? 'Created by AI' : `Created by AI (${tool})`;
}

/**
 * How a ticket's creation reads where its history is shown as text (HS2-BZQ5V6). A ticket an
 * AI created for a person stays honestly attributed: "Created by AI (Claude) for you".
 * Every other creator keeps the plain "Ticket created".
 */
export function ticketCreationTitle(createdBy: NoteActor | undefined): string {
  if (createdBy?.role !== 'ai' || createdBy.on_behalf_of !== 'human') return 'Ticket created';
  const tool = aiToolName(createdBy.id);
  return tool === 'AI' ? 'Created by AI for you' : `Created by AI (${tool}) for you`;
}
