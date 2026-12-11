import { describe, expect, it } from 'vitest';

import type { Capabilities, FullTicket } from './api';
import {
  activeTicketReaderProject,
  adoptCommittedReaderDrafts,
  clearFrameFeedbackReply,
  disposeTicketReaderFrames,
  editReaderFieldConflict,
  linkedReaderCanUpdate,
  linkedReaderDraftBases,
  linkedReaderPatchAllowed,
  popTicketReaderFrame,
  pushTicketReaderFrame,
  reconcileTicketReaderFrame,
  resolveReaderFieldConflict,
  settleReaderFieldConflict,
  showReaderFieldConflict,
  startedPhasePatch,
  ticketEditTarget,
  ticketReaderEditState,
  type TicketReaderFrame,
} from './ticket-reader-stack';

const ticket = (id: string, slug: string): FullTicket => ({
  id,
  native_id: id,
  connection_id: `git-${id}`,
  qualified_id: `git-${id}:${id}`,
  slug,
  title: slug,
  category: 'bug',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-11T00:00:00Z',
  updated_at: '2026-09-11T00:00:00Z',
  details: '',
  concurrency_token: `token-${id}`,
  notes: [],
  attachments: [],
});

const frame = (id: string, projectId: string, slug: string): TicketReaderFrame => ({
  id,
  open: true,
  projectId,
  projectName: projectId,
  apiPath: `/api/${projectId}`,
  ticket: ticket(id, slug),
  activeTab: 'info',
  capabilities: { update: true, notes: true, note_edit: true, note_delete: true } as Capabilities,
  edit: ticketReaderEditState(ticket(id, slug)),
});

describe('layered ticket reader stack', () => {
  it('preserves exact same-slug frames across projects and unwinds in LIFO order', () => {
    const first = frame('one', 'alpha', 'HS2-SAME01');
    const second = frame('two', 'beta', 'HS2-SAME01');
    const stacked = pushTicketReaderFrame(pushTicketReaderFrame([], first), second);
    expect(stacked.map((item) => [item.projectId, item.ticket.qualified_id])).toEqual([
      ['alpha', 'git-one:one'],
      ['beta', 'git-two:two'],
    ]);
    expect(activeTicketReaderProject(stacked, 'workspace')).toBe('beta');
    const popped = popTicketReaderFrame(stacked);
    expect(popped.closed).toBe(second);
    expect(popped.stack).toEqual([first]);
    expect(activeTicketReaderProject(popped.stack, 'workspace')).toBe('alpha');
    expect(activeTicketReaderProject([], 'workspace')).toBe('workspace');
  });

  it('keeps each dirty draft and its original base when the ticket and token refresh (HS2-X7TXDG)', () => {
    const current = frame('one', 'alpha', 'HS2-SAME01');
    current.edit = {
      ...current.edit,
      detailsMode: 'write',
      detailsDraft: 'local details',
      blockedReasonEditing: true,
      blockedReasonDraft: 'local reason',
      editingNoteId: 'note-1',
      noteBase: 'old note',
      noteDraft: 'local note',
    };
    const remote = {
      ...current.ticket,
      concurrency_token: 'refreshed',
      details: 'remote details',
      blocked_reason: 'remote reason',
      notes: [
        {
          id: 'note-1',
          kind: 'regular' as const,
          created_at: '2026-09-11T00:00:00Z',
          edited_at: '2026-09-11T00:00:00Z',
          text: 'remote note',
        },
      ],
    };
    const reconciled = reconcileTicketReaderFrame(current, remote);
    expect(reconciled.ticket).toBe(remote);
    expect(reconciled.edit).toMatchObject({
      detailsDraft: 'local details',
      detailsBase: current.edit.detailsBase,
      blockedReasonDraft: 'local reason',
      blockedReasonBase: current.edit.blockedReasonBase,
      noteDraft: 'local note',
      noteBase: 'old note',
    });
    expect(linkedReaderDraftBases(reconciled, { details: 'local details' })).toEqual({ details: '' });
    expect(linkedReaderDraftBases(reconciled, { blocked_reason: 'local reason' })).toEqual({ blocked_reason: null });
    expect(linkedReaderDraftBases(reconciled, { note_id: 'note-1', note: 'local note' })).toEqual({ note: 'old note' });
    expect(linkedReaderDraftBases(reconciled, { note: 'new reply', response_to: 'note-1' })).toEqual({});
    const clean = reconcileTicketReaderFrame(current, {
      ...remote,
      details: current.edit.detailsDraft,
      blocked_reason: current.edit.blockedReasonDraft,
      notes: remote.notes.map((note) => ({ ...note, text: current.edit.noteDraft })),
    });
    expect(
      linkedReaderDraftBases(clean, { details: 'more', blocked_reason: null, note_id: 'note-1', note: 'more' }),
    ).toEqual({});
  });

  it('adopts committed merged text only into drafts still holding what was sent (HS2-A4XCXE)', () => {
    const current = frame('one', 'alpha', 'HS2-SAME01');
    current.edit = {
      ...current.edit,
      detailsMode: 'write',
      detailsDraft: 'mine',
      blockedReasonEditing: true,
      blockedReasonDraft: 'typed further',
      editingNoteId: 'note-1',
      noteDraft: 'my note',
    };
    const committed = {
      ...current.ticket,
      details: 'mine\nmerged remote line',
      blocked_reason: 'merged reason',
      notes: [
        {
          id: 'note-1',
          kind: 'regular' as const,
          created_at: '2026-09-11T00:00:00Z',
          edited_at: '2026-09-11T00:00:00Z',
          text: 'my note\nmerged',
        },
      ],
    };
    const adopted = adoptCommittedReaderDrafts(
      current,
      { details: 'mine', blocked_reason: 'sent reason', note_id: 'note-1', note: 'my note' },
      committed,
      current.edit,
    );
    expect(adopted.edit).toMatchObject({
      detailsDraft: 'mine\nmerged remote line',
      detailsBase: 'mine\nmerged remote line',
      // The user kept typing after this save was sent, so that draft is left for its own save to rebase.
      blockedReasonDraft: 'typed further',
      blockedReasonBase: 'sent reason',
      noteDraft: 'my note\nmerged',
      noteBase: 'my note\nmerged',
    });
    expect(current.edit.detailsDraft).toBe('mine');

    const reopened = {
      ...current,
      edit: {
        ...current.edit,
        detailsGeneration: current.edit.detailsGeneration + 1,
        detailsBase: 'new edit base',
        detailsDraft: 'new draft',
      },
    };
    expect(adoptCommittedReaderDrafts(reopened, { details: 'mine' }, committed, current.edit).edit).toMatchObject({
      detailsBase: 'new edit base',
      detailsDraft: 'new draft',
    });
  });

  it('does not mutate the caller-owned stack while pushing or popping', () => {
    const original = [frame('one', 'alpha', 'HS2-ONE01')];
    const pushed = pushTicketReaderFrame(original, frame('two', 'alpha', 'HS2-TWO02'));
    const popped = popTicketReaderFrame(pushed);
    expect(original).toHaveLength(1);
    expect(pushed).toHaveLength(2);
    expect(popped.stack).not.toBe(pushed);
  });

  it('disposes every frame owned by a closing project without disturbing the others', () => {
    const alpha = frame('one', 'alpha', 'HS2-ONE01'),
      beta = frame('two', 'beta', 'HS2-TWO02'),
      again = frame('three', 'alpha', 'HS2-THREE3');
    const result = disposeTicketReaderFrames([alpha, beta, again], new Set(['alpha']));
    expect(result.retained).toEqual([beta]);
    expect(result.disposed).toEqual([alpha, again]);
  });

  it('routes field edits to the top linked reader with its own provider capability (HS2-KRVWKF)', () => {
    const selected = ticket('workspace', 'KF-ROOT01'),
      first = frame('one', 'alpha', 'HS2-LINK01'),
      second = frame('two', 'beta', 'HS2-LINK02');
    expect(ticketEditTarget([], selected, () => true)).toEqual({ ticket: selected, canUpdate: true });
    expect(ticketEditTarget([], selected, () => false).canUpdate).toBe(false);
    expect(ticketEditTarget([], null, () => true)).toEqual({ ticket: null, canUpdate: false });
    // A stacked reader wins even when the workspace selection is read-only, and the deepest frame owns it.
    const stacked = pushTicketReaderFrame(pushTicketReaderFrame([], first), second);
    expect(ticketEditTarget(stacked, selected, () => false)).toEqual({
      ticket: second.ticket,
      canUpdate: true,
      frame: second,
    });
    const readOnlyProvider = { ...second, capabilities: { ...second.capabilities, update: false } };
    expect(ticketEditTarget([first, readOnlyProvider], selected, () => true).canUpdate).toBe(false);
    // Unwinding hands editing back to the remaining frame, then to the workspace selection.
    const popped = popTicketReaderFrame(stacked).stack;
    expect(ticketEditTarget(popped, selected, () => true).ticket).toBe(first.ticket);
    expect(ticketEditTarget(popTicketReaderFrame(popped).stack, selected, () => true).ticket).toBe(selected);
  });

  it('offers linked reader field editing only on the active layer of a writable provider (HS2-KRVWKF)', () => {
    const linked = frame('one', 'alpha', 'HS2-LINK01');
    expect(linkedReaderCanUpdate(linked, true)).toBe(true);
    expect(linkedReaderCanUpdate(linked, false)).toBe(false);
    expect(linkedReaderCanUpdate({ ...linked, capabilities: { ...linked.capabilities, update: false } }, true)).toBe(
      false,
    );
  });

  it('gates linked reader patches by the capability each one needs (HS2-ANRXAE)', () => {
    const only = (key: keyof Capabilities) =>
      ({ update: false, notes: false, note_edit: false, note_delete: false, [key]: true }) as unknown as Capabilities;
    const add = { note: 'New note', note_kind: 'regular' },
      edit = { note_id: 'N1', note: 'Edited' },
      prompt = { note_id: 'N1', note: 'Edited', edit_feedback_prompt: true },
      field = { title: 'Renamed' };
    // HS2-CV5NMC: update/text-edit permission cannot silently authorize kind correction.
    expect(linkedReaderPatchAllowed(only('update'), { note_id: 'N1', note_kind: 'regular' })).toBe(false);
    expect(linkedReaderPatchAllowed(only('note_edit'), { note_id: 'N1', note_kind: 'regular' })).toBe(false);
    expect(
      linkedReaderPatchAllowed({ ...only('note_edit'), note_kind_edit: true }, { note_id: 'N1', note_kind: 'regular' }),
    ).toBe(true);
    expect(linkedReaderPatchAllowed(only('notes'), add)).toBe(true);
    expect(linkedReaderPatchAllowed(only('update'), add)).toBe(false);
    expect(linkedReaderPatchAllowed(only('note_edit'), edit)).toBe(true);
    expect(linkedReaderPatchAllowed(only('note_edit'), prompt)).toBe(true);
    expect(linkedReaderPatchAllowed(only('notes'), edit)).toBe(false);
    expect(linkedReaderPatchAllowed(only('update'), field)).toBe(true);
    expect(linkedReaderPatchAllowed(only('notes'), field)).toBe(false);
    // A concurrency token never changes which capability a patch needs; a mixed patch needs update.
    expect(linkedReaderPatchAllowed(only('notes'), { ...add, expected_token: 't' })).toBe(true);
    expect(linkedReaderPatchAllowed(only('notes'), { ...add, title: 'x' })).toBe(false);
    expect(linkedReaderPatchAllowed(only('update'), {})).toBe(true);
    // HS2-Y32T8A: Up Next needs the provider's up_next capability as well as update.
    expect(linkedReaderPatchAllowed(only('update'), { up_next: true })).toBe(false);
    expect(linkedReaderPatchAllowed({ ...only('update'), up_next: true }, { up_next: true })).toBe(true);
    // HS2-J4G9GB: an existing-note response link needs its own capability.
    const link = { note_id: 'N1', response_to: 'R1' };
    expect(linkedReaderPatchAllowed(only('note_edit'), link)).toBe(false);
    expect(linkedReaderPatchAllowed({ ...only('note_edit'), note_response_link: true }, link)).toBe(true);
    expect(
      linkedReaderPatchAllowed({ ...only('note_edit'), note_response_link: true }, { ...link, response_to: null }),
    ).toBe(true);
  });

  it('records a started phase and moves a not-yet-started ticket to Started (HS2-ANRXAE)', () => {
    const started = ticket('one', 'HS2-LINK01');
    expect(startedPhasePatch(started, 'working')).toEqual({ started_phase: 'working' });
    expect(startedPhasePatch(started, '')).toEqual({ started_phase: null });
    expect(startedPhasePatch({ ...started, status: 'not_started' }, 'planning')).toEqual({
      started_phase: 'planning',
      status: 'started',
    });
    expect(startedPhasePatch(null, 'working')).toEqual({ started_phase: 'working', status: 'started' });
  });

  it('keeps each frame composer and feedback draft through reconcile and clears only the answered note', () => {
    const linked = frame('one', 'alpha', 'HS2-LINK01'),
      drafting = {
        ...linked,
        edit: {
          ...linked.edit,
          composingNote: true,
          newNoteDraft: 'Half-typed note',
          inlineFeedbackReplies: { FB1: [{ offset: 3, text: 'inline' }], FB2: [{ offset: 1, text: 'other' }] },
          feedbackChoiceSelections: { FB1: ['a'], FB2: ['b'] },
        },
      };
    // A fresh frame starts with an empty composer and no reply state.
    expect(linked.edit).toMatchObject({
      composingNote: false,
      newNoteDraft: '',
      inlineFeedbackReplies: {},
      feedbackChoiceSelections: {},
    });
    // A remote refresh of the ticket keeps the frame's unsent composer and reply drafts.
    const refreshed = reconcileTicketReaderFrame(drafting, { ...linked.ticket, title: 'Changed remotely' });
    expect(refreshed.edit).toMatchObject({ composingNote: true, newNoteDraft: 'Half-typed note' });
    expect(refreshed.edit.inlineFeedbackReplies.FB1).toEqual([{ offset: 3, text: 'inline' }]);
    const cleared = clearFrameFeedbackReply(refreshed.edit, 'FB1');
    expect(cleared.inlineFeedbackReplies).toEqual({ FB1: [], FB2: [{ offset: 1, text: 'other' }] });
    expect(cleared.feedbackChoiceSelections).toEqual({ FB1: [], FB2: ['b'] });
    expect(cleared.newNoteDraft).toBe('Half-typed note');
  });
  it('HS2-VBFSZJ keeps an explicit response draft through repeated kind changes/removal and resets its purpose', () => {
    const original = frame('one', 'alpha', 'HS2-SAME01');
    const drafting = {
      ...original,
      edit: {
        ...original.edit,
        editingNoteId: 'request',
        responseRequestId: 'request',
        noteDraft: 'Unsent response',
        noteBase: '',
      },
    };
    const changed = {
      ...original.ticket,
      concurrency_token: 'fresh',
      notes: [{ id: 'request', kind: 'regular' as const, text: 'Changed prompt', created_at: '', edited_at: '' }],
    };
    const first = reconcileTicketReaderFrame(drafting, changed);
    expect(first.ticket.concurrency_token).toBe('fresh');
    expect(first.edit.noteDraft).toBe('Unsent response');
    expect(first.edit.noteBase).toBe('');
    const removed = reconcileTicketReaderFrame(first, { ...changed, notes: [] });
    expect(removed.edit.noteDraft).toBe('Unsent response');
    expect(clearFrameFeedbackReply(removed.edit, 'other').responseRequestId).toBe('request');
    expect(clearFrameFeedbackReply(removed.edit, 'other').noteDraft).toBe('Unsent response');
    expect(clearFrameFeedbackReply(removed.edit, 'request').responseRequestId).toBeUndefined();
    expect(clearFrameFeedbackReply(removed.edit, 'request')).toMatchObject({
      editingNoteId: undefined,
      noteDraft: '',
      noteBase: '',
    });
    expect(ticketReaderEditState(changed).responseRequestId).toBeUndefined();
  });

  describe('linked reader field conflict card (HS2-JT2AFG)', () => {
    const conflict = (field: string, key = field) => ({
      key,
      field,
      label: field,
      base: 'base',
      mine: 'mine',
      theirs: 'theirs',
    });
    const editing = () => {
      const current = frame('one', 'alpha', 'HS2-SAME01');
      current.edit = {
        ...current.edit,
        detailsMode: 'write',
        detailsDraft: 'mine',
        detailsBase: 'theirs',
        blockedReasonEditing: true,
        blockedReasonDraft: 'mine reason',
        blockedReasonBase: 'theirs reason',
        editingNoteId: 'note-1',
        noteDraft: 'mine note',
        noteBase: 'theirs note',
      };
      return current;
    };

    it('opens the card on the user text, edits the merge, and keeps it through a refresh', () => {
      const shown = showReaderFieldConflict(editing(), conflict('details'));
      expect(shown.fieldConflict).toEqual({ conflict: conflict('details'), resolution: 'mine' });
      const edited = editReaderFieldConflict(shown, 'mine and theirs');
      expect(edited.fieldConflict?.resolution).toBe('mine and theirs');
      expect(edited.fieldConflict?.conflict).toBe(shown.fieldConflict?.conflict);
      // A refresh of the frame's ticket never drops an unresolved card.
      expect(reconcileTicketReaderFrame(edited, { ...edited.ticket, details: 'later' }).fieldConflict).toEqual(
        edited.fieldConflict,
      );
      // Editing a merge with no card is a no-op.
      const plain = editing();
      expect(editReaderFieldConflict(plain, 'ignored')).toBe(plain);
    });

    it('keeps the merge being written when the same conflict is derived again (HS2-GDDXDH)', () => {
      const edited = editReaderFieldConflict(showReaderFieldConflict(editing(), conflict('details')), 'merged');
      expect(showReaderFieldConflict(edited, { ...conflict('details'), theirs: 'later' })).toBe(edited);
      // Newer local text or another field is a new conflict, which opens on the user's text.
      expect(showReaderFieldConflict(edited, { ...conflict('details'), mine: 'typed again' }).fieldConflict).toEqual({
        conflict: { ...conflict('details'), mine: 'typed again' },
        resolution: 'typed again',
      });
      expect(showReaderFieldConflict(edited, conflict('blocked_reason')).fieldConflict?.resolution).toBe('mine');
    });

    it('settles only the conflict of a field saved again, then accepts a new one', () => {
      const shown = showReaderFieldConflict(editing(), conflict('note', 'note:note-1'));
      expect(settleReaderFieldConflict(shown, ['details'])).toBe(shown);
      const settled = settleReaderFieldConflict(shown, ['note:note-1']);
      expect(settled.fieldConflict).toBeUndefined();
      const plain = editing();
      expect(settleReaderFieldConflict(plain, ['details'])).toBe(plain);
      expect(showReaderFieldConflict(settled, conflict('details')).fieldConflict?.conflict.key).toBe('details');
    });

    it.each([
      ['details', 'details', { detailsDraft: 'chosen', detailsBase: 'remote' }],
      ['blocked_reason', 'blocked_reason', { blockedReasonDraft: 'chosen', blockedReasonBase: 'remote' }],
      ['note', 'note:note-1', { noteDraft: 'chosen', noteBase: 'remote' }],
    ] as const)('resolves a %s conflict into its open editor only', (field, key, expected) => {
      const resolved = resolveReaderFieldConflict(
        showReaderFieldConflict(editing(), conflict(field, key)),
        'chosen',
        'remote',
      );
      expect(resolved.fieldConflict).toBeUndefined();
      expect(resolved.edit).toEqual({ ...editing().edit, ...expected });
    });

    it('clears the card without touching a closed editor or another note, and ignores a frame without one', () => {
      const closed = frame('one', 'alpha', 'HS2-SAME01');
      const resolved = resolveReaderFieldConflict(showReaderFieldConflict(closed, conflict('details')), 'x', 'y');
      expect(resolved.fieldConflict).toBeUndefined();
      expect(resolved.edit).toEqual(closed.edit);
      const otherNote = resolveReaderFieldConflict(
        showReaderFieldConflict(editing(), conflict('note', 'note:note-2')),
        'x',
        'y',
      );
      expect(otherNote.edit).toEqual(editing().edit);
      const title = resolveReaderFieldConflict(showReaderFieldConflict(editing(), conflict('title')), 'x', 'y');
      expect(title.edit).toEqual(editing().edit);
      const plain = editing();
      expect(resolveReaderFieldConflict(plain, 'x', 'y')).toBe(plain);
    });
  });
});
