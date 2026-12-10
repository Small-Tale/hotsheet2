import { describe, expect, it } from 'vitest';

import type { ConversationMessage } from './ai-conversation';
import { noteRepairTurn } from './note-repair-conversation';

const noteId = 'synthetic-note';
const proposal = (kind: string) => JSON.stringify({ note_id: noteId, kind });
const user = (id: string, content = 'Synthetic question'): ConversationMessage => ({ id, role: 'user', content });
const reply = (id: string, content: string, status: ConversationMessage['status'] = 'completed') =>
  ({ id, role: 'assistant', content, status }) as ConversationMessage;
const earlier = [user('old-q'), reply('old-a', proposal('status'))];

describe('HS2-YP9WXV note repair question in the conversation', () => {
  it('waits while the AI works and before its first completed reply', () => {
    const asked = [...earlier, user('repair')];
    expect(noteRepairTurn({ messages: asked, noteId, firstResponseIndex: 2, busy: false })).toEqual({ show: false });
    expect(
      noteRepairTurn({
        messages: [...asked, reply('a', '{"note_id"', 'streaming')],
        noteId,
        firstResponseIndex: 2,
        busy: false,
      }),
    ).toEqual({ show: false });
    expect(
      noteRepairTurn({
        messages: [...asked, reply('a', proposal('feedback_needed'))],
        noteId,
        firstResponseIndex: 2,
        busy: true,
      }),
    ).toEqual({ show: false });
  });

  it('asks about the proposal once the reply completes, ignoring replies before the repair', () => {
    const turn = noteRepairTurn({
      messages: [...earlier, user('repair'), reply('a', proposal('feedback_needed'))],
      noteId,
      firstResponseIndex: 2,
      busy: false,
    });
    expect(turn).toEqual({ show: true, proposal: { note_id: noteId, kind: 'feedback_needed' } });
  });

  it('explains a reply that is not a proposal, and a failed turn without any reply', () => {
    expect(
      noteRepairTurn({
        messages: [user('repair'), reply('a', 'Here is what I think.')],
        noteId,
        firstResponseIndex: 0,
        busy: false,
      }),
    ).toEqual({ show: true, issue: 'The AI did not return a JSON note repair proposal.' });
    expect(
      noteRepairTurn({ messages: [user('repair')], noteId, firstResponseIndex: 0, busy: false, error: 'Turn failed.' }),
    ).toEqual({ show: true, issue: 'Turn failed.' });
  });

  it('hides the question after Discuss until the next reply, then keeps the newest proposal', () => {
    const proposed = [user('repair'), reply('a', proposal('feedback_needed'))];
    expect(noteRepairTurn({ messages: proposed, noteId, firstResponseIndex: 0, discussFrom: 2, busy: false })).toEqual({
      show: false,
    });
    const discussed = [...proposed, user('why'), reply('b', 'Because it asks for a decision.')];
    // A prose answer keeps the earlier proposal.
    expect(noteRepairTurn({ messages: discussed, noteId, firstResponseIndex: 0, discussFrom: 2, busy: false })).toEqual(
      { show: true, proposal: { note_id: noteId, kind: 'feedback_needed' } },
    );
    const revised = [...discussed, user('make it status'), reply('c', proposal('status'))];
    expect(noteRepairTurn({ messages: revised, noteId, firstResponseIndex: 0, discussFrom: 4, busy: false })).toEqual({
      show: true,
      proposal: { note_id: noteId, kind: 'status' },
    });
  });

  it('asks again with the last proposal when a discussion turn fails', () => {
    const messages = [user('repair'), reply('a', proposal('feedback_needed')), user('why')];
    expect(
      noteRepairTurn({ messages, noteId, firstResponseIndex: 0, discussFrom: 2, busy: false, error: 'Turn failed.' }),
    ).toEqual({ show: true, proposal: { note_id: noteId, kind: 'feedback_needed' } });
  });

  it('never reads a discussion start before the repair began', () => {
    expect(noteRepairTurn({ messages: earlier, noteId, firstResponseIndex: 2, discussFrom: 0, busy: false })).toEqual({
      show: false,
    });
  });
});
