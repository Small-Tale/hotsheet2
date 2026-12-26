import { describe, expect, it } from 'vitest';

import { NoteRepairReview } from './note-repair-review';

const base = {
  noteId: 'synthetic-note',
  tool: 'Codex',
  projectName: 'Synthetic project',
  before: 'Original synthetic note',
  beforeKind: 'regular',
};
const kindChange = {
  proposal: { note_id: base.noteId, kind: 'feedback_needed' as const },
  patch: { note_kind: 'feedback_needed' },
  changed: true,
  unavailable: [],
};
const actions = (markup: string) => [...markup.matchAll(/data-action="([^"]*note-repair)"/gu)].map(([, name]) => name);

describe('HS2-5E8Y9R repair review', () => {
  it('shows a kind-only proposal and explicit acceptance without repeating unchanged text', () => {
    const markup = String(NoteRepairReview({ ...base, preview: kindChange }));
    expect(markup).toContain('Type: regular');
    expect(markup).toContain('feedback_needed');
    expect(markup).toContain('Text unchanged');
    expect(markup).toContain('Apply Changes');
    expect(markup).not.toContain('Original synthetic note');
  });

  it('shows before and after text when the proposal rewrites the note', () => {
    const markup = String(
      NoteRepairReview({
        ...base,
        preview: { ...kindChange, proposal: { note_id: base.noteId, text: 'Rewritten synthetic note' } },
      }),
    );
    expect(markup).toContain('Original synthetic note');
    // HS2-P4ZW5Q: the replaced word is marked, so compare the After text without its markup.
    expect(markup.replace(/<[^>]+>/gu, '')).toContain('Rewritten synthetic note');
    expect(markup).not.toContain('Text unchanged');
  });

  it('explains unsupported operations and removes acceptance', () => {
    const markup = String(
      NoteRepairReview({
        ...base,
        preview: {
          proposal: { note_id: base.noteId, summary: 'New summary' },
          patch: {},
          changed: false,
          unavailable: ['Summary edits are unavailable'],
        },
      }),
    );
    expect(markup).toContain('Summary edits are unavailable');
    expect(actions(markup)).toEqual(['dismiss-note-repair', 'discuss-note-repair']);
  });

  it('HS2-3TNEJF keys each Cannot Apply banner by its reason so Kerf diffs the list by identity', () => {
    const markup = String(
      NoteRepairReview({
        ...base,
        preview: {
          proposal: { note_id: base.noteId, summary: 'New summary' },
          patch: {},
          changed: false,
          unavailable: ['This source cannot edit notes.', 'Editing an existing note summary is not supported yet.'],
        },
      }),
    );
    const keys = [...markup.matchAll(/<[^>]*\bkui-state-banner\b[^>]*>/gu)].map(
      ([tag]) => /\bdata-key="([^"]*)"/u.exec(tag)?.[1],
    );
    expect(keys).toEqual([
      'cannot-apply:This source cannot edit notes.',
      'cannot-apply:Editing an existing note summary is not supported yet.',
    ]);
  });
});

describe('HS2-YP9WXV repair question in the conversation', () => {
  it('asks like the app question prompts, with Close, Discuss, then Apply', () => {
    const markup = String(NoteRepairReview({ ...base, preview: kindChange }));
    expect(markup).toContain('data-component="note-repair-review"');
    expect(markup).toContain('class="notification-card"');
    expect(markup).toContain('AI waiting for your answer');
    expect(markup).toContain('Codex');
    expect(markup).toContain('Synthetic project');
    expect(markup).toContain('Apply these changes to the note?');
    expect(actions(markup)).toEqual(['dismiss-note-repair', 'discuss-note-repair', 'apply-note-repair']);
    expect(markup).toContain('Close Without Applying');
    expect(markup).toContain('>Discuss<');
    expect(markup).not.toContain('Reject and Close');
  });

  it('disables Apply only while the change saves', () => {
    const markup = String(NoteRepairReview({ ...base, preview: kindChange, applying: true }));
    expect(markup).toMatch(/data-action="apply-note-repair"[^>]*disabled/u);
  });

  it('offers only Discuss and Close when the AI returned no proposal', () => {
    const markup = String(NoteRepairReview({ ...base, issue: 'The AI did not return a JSON note repair proposal.' }));
    expect(markup).toContain('No Proposal to Apply');
    expect(markup).toContain('What would you like to do with this repair?');
    expect(actions(markup)).toEqual(['dismiss-note-repair', 'discuss-note-repair']);
  });

  it('removes Apply and says so when the ticket changed', () => {
    const markup = String(NoteRepairReview({ ...base, preview: kindChange, stale: true }));
    expect(markup).toContain('Ticket Changed');
    expect(actions(markup)).toEqual(['dismiss-note-repair', 'discuss-note-repair']);
  });

  it('keeps the proposal beside a save failure', () => {
    const markup = String(
      NoteRepairReview({ ...base, preview: kindChange, issue: 'The repair could not be saved. Retry.' }),
    );
    expect(markup).toContain('Could Not Apply');
    expect(markup).toContain('Type: regular');
    expect(actions(markup)).toContain('apply-note-repair');
  });
});

describe('HS2-P4ZW5Q highlighted changes in the repair preview', () => {
  const rewrite = (before: string, text: string) =>
    String(
      NoteRepairReview({
        ...base,
        before,
        preview: { ...kindChange, proposal: { note_id: base.noteId, text } },
      }),
    );
  const marks = (markup: string) =>
    [...markup.matchAll(/<u><mark\b[^>]*>([^<]*)<\/mark><\/u>/gu)].map(([, text]) => text);

  it('marks only the added or replaced After spans, as underlined Kerf Mark spans', () => {
    const markup = rewrite(
      'Release check\n\nBuild package package and confirm signature.',
      'Release check\n\nBuild the package and confirm its signature.',
    );
    expect(marks(markup)).toEqual(['the', 'its']);
    expect(markup).toMatch(/<mark class="kui-text__mark"/u);
    expect(markup).toContain('aria-label="Before"');
    expect(markup).toContain('aria-label="After"');
    // Before stays unmarked: the removed repeated word is visible there.
    const before = markup.slice(markup.indexOf('aria-label="Before"'), markup.indexOf('aria-label="After"'));
    expect(before).toContain('Build package package and confirm signature.');
    expect(before).not.toContain('<mark');
    expect(markup).not.toContain('<pre');
  });

  it('keeps line breaks, indentation and Markdown characters literal and escaped', () => {
    const markup = rewrite('- [ ] a <b>\n  - nested', '- [x] a <b>\n  - nested & more');
    expect(marks(markup)).toEqual(['x', '&amp; more']);
    expect(markup).toContain('&lt;b&gt;<br');
    expect(markup).toContain('\u00a0\u00a0- nested');
  });

  it('marks nothing in After for a pure deletion and shows an empty Before as Empty', () => {
    expect(marks(rewrite('Keep this extra text', 'Keep this text'))).toEqual([]);
    const fromEmpty = rewrite('', 'New text');
    expect(marks(fromEmpty)).toEqual(['New text']);
    expect(fromEmpty).toContain('Empty');
  });

  it('shows Text unchanged and no panels when the text is the same', () => {
    const markup = rewrite('Original synthetic note', 'Original synthetic note');
    expect(markup).toContain('Text unchanged');
    expect(markup).not.toContain('aria-label="After"');
  });
});
