import type { NoteCardProps } from './components/note-card';
import { RowItemInterner } from './ticket-row-items';

// A reader stack can open many tickets over time. Keep only the recent note collections.
const maximumCollections = 8;
const collections = new Map<string, RowItemInterner<NoteCardProps>>();

/** HS2-0BGD46: preserve row objects when their rendered data is unchanged. */
export function internTicketNoteRows(listKey: string | undefined, notes: NoteCardProps[]): NoteCardProps[] {
  if (listKey === undefined) return notes;
  const interner = collections.get(listKey) ?? new RowItemInterner<NoteCardProps>();
  collections.delete(listKey);
  collections.set(listKey, interner);
  if (collections.size > maximumCollections) {
    const oldest = collections.keys().next().value;
    if (oldest !== undefined) collections.delete(oldest);
  }
  return interner.intern(notes, (note) => note.id);
}
