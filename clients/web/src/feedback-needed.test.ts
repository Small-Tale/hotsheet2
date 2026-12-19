import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import {
  DETAILS_FEEDBACK_ID,
  detailsRequestFeedback,
  detailsTextRequestsFeedback,
  fullTicketFeedbackNeeded,
  hasFeedbackExchange,
  isFeedbackNeeded,
  isStaleDescriptionFeedbackDismissal,
  isStaleFeedbackDismissal,
  NO_RESPONSE_NEEDED_NOTE,
  presentedNoteKind,
  textRequestsFeedback,
} from './feedback-needed';
import { defined } from './test-defined';

const note = (id: string, kind: 'regular' | 'activity' | 'feedback_needed', created_at: string) => ({
  id,
  kind,
  created_at,
});

describe('isStaleDescriptionFeedbackDismissal (HS2-M6ETWA)', () => {
  const current = { feedback_needed: true, details: 'FEEDBACK NEEDED: choose one', notes: [] };
  const dismissal = { note: NO_RESPONSE_NEEDED_NOTE, note_kind: 'regular' };

  it('keeps an explicit current description dismissal without manufacturing a response target', () => {
    expect(isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, current)).toBe(false);
    expect(isStaleDescriptionFeedbackDismissal(undefined, dismissal, { ...current, feedback_needed: false })).toBe(
      false,
    );
    expect(isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, { ...dismissal, response_to: 'R1' }, current)).toBe(
      false,
    );
  });

  it('drops only the captured description action after the request is resolved or replaced', () => {
    expect(
      isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, { ...current, feedback_needed: false }),
    ).toBe(true);
    expect(
      isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, { ...current, details: 'Resolved' }),
    ).toBe(true);
    expect(
      isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, {
        ...current,
        notes: [{ id: 'R1', kind: 'feedback_needed', created_at: '2026-10-29T00:00:00Z' }],
      }),
    ).toBe(true);
  });
});

describe('details feedback yields to a note exchange (HS2-NVD36W)', () => {
  const details = 'FEEDBACK NEEDED is on this ticket.';
  const request = {
    id: 'R1',
    kind: 'feedback_needed' as const,
    created_at: '2026-11-04T00:01:00Z',
    feedback_request: true,
  };
  const reply = { id: 'A1', kind: 'regular' as const, created_at: '2026-11-04T00:02:00Z', response_to: 'R1' };
  const activity = note('X1', 'activity', '2026-11-04T00:00:00Z');
  const rating = { ...note('T1', 'regular', '2026-11-04T00:03:00Z'), feedback_for: 'R1' };

  it('treats requests, replies, and ordinary notes as an exchange but not activity or thumbs ratings', () => {
    expect(hasFeedbackExchange([])).toBe(false);
    expect(hasFeedbackExchange([activity, rating])).toBe(false);
    expect(hasFeedbackExchange([request])).toBe(true);
    expect(hasFeedbackExchange([reply])).toBe(true);
    expect(hasFeedbackExchange([note('N1', 'regular', '2026-11-04T00:00:00Z')])).toBe(true);
  });

  it('walks details only, typed request, answered, second request, and dismissal', () => {
    const shown = (feedbackNeeded: boolean, notes: Parameters<typeof hasFeedbackExchange>[0]) =>
      detailsRequestFeedback(feedbackNeeded, details, notes);
    expect(shown(true, [activity])).toBe(true);
    expect(shown(true, [activity, request])).toBe(false);
    // The reported shape: an older server still said feedback_needed after the reply.
    expect(shown(true, [activity, request, reply])).toBe(false);
    const second = { ...request, id: 'R2', created_at: '2026-11-04T00:04:00Z' };
    const dismissal = { ...reply, id: 'A2', created_at: '2026-11-04T00:05:00Z', response_to: 'R2' };
    expect(shown(true, [activity, request, reply, second])).toBe(false);
    expect(shown(false, [activity, request, reply, second, dismissal])).toBe(false);
    expect(detailsRequestFeedback(true, '> FEEDBACK NEEDED quoted', [])).toBe(false);
    expect(shown(false, [])).toBe(false);
  });

  it('agrees with the core when an older server omits feedback_needed', () => {
    expect(fullTicketFeedbackNeeded({ details, notes: [activity, request, reply] })).toBe(false);
    expect(fullTicketFeedbackNeeded({ details, notes: [activity, request] })).toBe(true);
    expect(fullTicketFeedbackNeeded({ details, notes: [activity, rating] })).toBe(true);
  });

  it('keeps a description dismissal only while the details are the open request', () => {
    const dismissal = { note: NO_RESPONSE_NEEDED_NOTE, note_kind: 'regular' };
    expect(isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, { details, notes: [activity] })).toBe(
      false,
    );
    expect(
      isStaleDescriptionFeedbackDismissal(DETAILS_FEEDBACK_ID, dismissal, {
        feedback_needed: true,
        details,
        notes: [note('N1', 'regular', '2026-11-04T00:00:00Z')],
      }),
    ).toBe(true);
  });
});

describe('isFeedbackNeeded', () => {
  it('uses the latest regular or feedback-needed note as the response state', () => {
    expect(isFeedbackNeeded([])).toBe(false);
    expect(isFeedbackNeeded([note('1', 'feedback_needed', '2026-09-02T00:00:00Z')])).toBe(true);
    expect(
      isFeedbackNeeded([
        note('1', 'feedback_needed', '2026-09-02T00:00:00Z'),
        note('2', 'activity', '2026-09-02T00:01:00Z'),
      ]),
    ).toBe(true);
    expect(
      isFeedbackNeeded([
        note('1', 'feedback_needed', '2026-09-02T00:00:00Z'),
        note('2', 'regular', '2026-09-02T00:02:00Z'),
      ]),
    ).toBe(false);
    expect(
      isFeedbackNeeded([
        note('1', 'feedback_needed', '2026-09-02T00:00:00Z'),
        note('2', 'regular', '2026-09-02T00:02:00Z'),
        note('3', 'feedback_needed', '2026-09-02T00:03:00Z'),
      ]),
    ).toBe(true);
  });

  it('keeps an open feedback request open across AI thumbs ratings', () => {
    const ask = note('ask', 'feedback_needed', '2026-09-02T00:00:00Z');
    const rating = {
      ...note('rating', 'regular', '2026-09-02T00:01:00Z'),
      text: 'AI feedback for note:source: Helpful — keep suggestions like this.',
    };
    expect(isFeedbackNeeded([ask, rating])).toBe(true);
    expect(presentedNoteKind(ask, [ask, rating])).toBe('feedback_needed');
    expect(fullTicketFeedbackNeeded({ details: '', notes: [ask, rating] })).toBe(true);
    expect(isFeedbackNeeded([ask, { ...rating, text: 'Edited rating', feedback_for: 'source' }])).toBe(true);
  });

  it('presents answered asks as regular notes without changing later unanswered asks', () => {
    const ask = note('1', 'feedback_needed', '2026-09-02T00:00:00Z'),
      response = note('2', 'regular', '2026-09-02T00:01:00Z'),
      next = note('3', 'feedback_needed', '2026-09-02T00:02:00Z'),
      notes = [ask, response, next];
    expect(presentedNoteKind(ask, notes)).toBe('regular');
    expect(presentedNoteKind(response, notes)).toBe('regular');
    expect(presentedNoteKind(next, notes)).toBe('feedback_needed');
  });
  it('keeps independently tracked requests open through unrelated and repeated replies in either order', () => {
    const oldest = { ...note('oldest', 'feedback_needed', '2026-09-02T00:00:00Z'), feedback_request: true };
    const newest = { ...note('newest', 'feedback_needed', '2026-09-02T00:01:00Z'), feedback_request: true };
    const unrelated = note('unrelated', 'regular', '2026-09-02T00:02:00Z');
    for (const [first, second] of [
      [oldest, newest],
      [newest, oldest],
    ]) {
      const pending = [oldest, newest, unrelated];
      expect(isFeedbackNeeded(pending)).toBe(true);
      expect(presentedNoteKind(oldest, pending)).toBe('feedback_needed');
      expect(presentedNoteKind(newest, pending)).toBe('feedback_needed');
      const reply = { ...note('reply', 'regular', '2026-09-02T00:03:00Z'), response_to: defined(first).id };
      const partlyAnswered = [...pending, reply, { ...reply, id: 'repeat' }];
      expect(isFeedbackNeeded(partlyAnswered)).toBe(true);
      expect(presentedNoteKind(defined(first), partlyAnswered)).toBe('regular');
      expect(presentedNoteKind(defined(second), partlyAnswered)).toBe('feedback_needed');
      const allAnswered = [...partlyAnswered, { ...reply, id: 'other', response_to: defined(second).id }];
      expect(isFeedbackNeeded(allAnswered)).toBe(false);
      expect(fullTicketFeedbackNeeded({ details: '', notes: allAnswered })).toBe(false);
    }
  });
  const markerCases = () =>
    JSON.parse(
      readFileSync(
        new URL('../../../crates/hotsheet-model/src/details_feedback_marker_cases.json', import.meta.url),
        'utf8',
      ),
    ) as { opens: string[]; never: string[]; notes_also_open: string[] };
  it('HS2-RG6Z9H notes open a request only from a line-start marker, case for case with the core', () => {
    expect(textRequestsFeedback('Context. FEEDBACK NEEDED: choose one')).toBe(false);
    expect(textRequestsFeedback('Context.\n\nFEEDBACK NEEDED: choose one')).toBe(true);
    expect(textRequestsFeedback('IMMEDIATE FEEDBACK NEEDED: choose one')).toBe(true);
    expect(textRequestsFeedback('feedback needed from someone')).toBe(false);
    const cases = markerCases();
    expect(cases.notes_also_open.length).toBeGreaterThan(0);
    for (const text of cases.opens) expect(textRequestsFeedback(text), JSON.stringify(text)).toBe(true);
    for (const text of cases.never)
      expect(textRequestsFeedback(text), JSON.stringify(text)).toBe(cases.notes_also_open.includes(text));
  });
  it('HS2-FF9ZMS details open a request only from a line-start marker, case for case with the core', () => {
    const cases = markerCases();
    expect(cases.opens.length).toBeGreaterThan(5);
    expect(cases.never.length).toBeGreaterThan(5);
    for (const text of cases.opens) expect(detailsTextRequestsFeedback(text), JSON.stringify(text)).toBe(true);
    for (const text of cases.never) expect(detailsTextRequestsFeedback(text), JSON.stringify(text)).toBe(false);
  });
  it('HS2-FF9ZMS a new ticket whose details only mention the marker needs no feedback', () => {
    const prose = 'Describes the derived FEEDBACK NEEDED state and the needs-review flag.';
    expect(fullTicketFeedbackNeeded({ details: prose, notes: [] })).toBe(false);
    expect(detailsRequestFeedback(true, prose, [])).toBe(false);
    expect(fullTicketFeedbackNeeded({ details: 'FEEDBACK NEEDED: which layout?', notes: [] })).toBe(true);
    expect(detailsRequestFeedback(true, 'FEEDBACK NEEDED: which layout?', [])).toBe(true);
  });
  it('ignores the marker inside quoted reply lines but honors an unquoted new request (HS2-HG7FZ0)', () => {
    expect(textRequestsFeedback('> Context. FEEDBACK NEEDED: choose one\n\nGo with A.')).toBe(false);
    expect(textRequestsFeedback('>> deeply quoted FEEDBACK NEEDED\n\nThanks.')).toBe(false);
    expect(textRequestsFeedback('> quoted FEEDBACK NEEDED\n\nFEEDBACK NEEDED: which one?')).toBe(true);
  });
  it('infers full-ticket state for older servers while trusting an explicit new-server value', () => {
    expect(fullTicketFeedbackNeeded({ details: 'FEEDBACK NEEDED: choose one', notes: [] })).toBe(true);
    expect(
      fullTicketFeedbackNeeded({
        details: 'FEEDBACK NEEDED: choose one',
        notes: [note('1', 'regular', '2026-09-02T00:00:00Z')],
      }),
    ).toBe(false);
    expect(
      fullTicketFeedbackNeeded({ feedback_needed: false, details: 'FEEDBACK NEEDED: choose one', notes: [] }),
    ).toBe(false);
  });
});

describe('isStaleFeedbackDismissal (HS2-VBFSZJ)', () => {
  const request = { id: 'R1', kind: 'feedback_needed' as const, created_at: '2026-10-27T00:00:00Z' };
  const dismissal = { note: NO_RESPONSE_NEEDED_NOTE, note_kind: 'regular', response_to: 'R1' };

  it('keeps an explicit dismissal of a still-open request', () => {
    expect(isStaleFeedbackDismissal('R1', dismissal, [request])).toBe(false);
  });

  it('drops only an explicit dismissal whose exact request became regular, was removed, or was answered', () => {
    expect(isStaleFeedbackDismissal('R1', dismissal, [{ ...request, kind: 'regular' }])).toBe(true);
    expect(isStaleFeedbackDismissal('R1', dismissal, [])).toBe(true);
    const answer = { id: 'A1', kind: 'regular' as const, created_at: '2026-10-27T00:01:00Z', response_to: 'R1' };
    expect(isStaleFeedbackDismissal('R1', dismissal, [request, answer])).toBe(true);
    expect(isStaleFeedbackDismissal('R2', dismissal, [])).toBe(false);
  });

  it('never infers dismissal from typed text, including the exact button body', () => {
    expect(isStaleFeedbackDismissal(undefined, dismissal, [])).toBe(false);
    expect(isStaleFeedbackDismissal(undefined, { ...dismissal, note: 'Use option B' }, [])).toBe(false);
    expect(isStaleFeedbackDismissal('R1', { note: NO_RESPONSE_NEEDED_NOTE }, [])).toBe(false);
    expect(isStaleFeedbackDismissal('R1', { note: NO_RESPONSE_NEEDED_NOTE, response_to: 7 }, [])).toBe(false);
  });
  it('does not mistake description feedback for a removed note target (HS2-M6ETWA)', () => {
    expect(isStaleFeedbackDismissal(DETAILS_FEEDBACK_ID, { ...dismissal, response_to: DETAILS_FEEDBACK_ID }, [])).toBe(
      false,
    );
  });
});

describe('HS2-QYCATJ feedback order uses instants, not text', () => {
  const request = note('A', 'feedback_needed', '2026-11-01T00:00:00.39331Z');
  const earlierReply = note('B', 'regular', '2026-11-01T00:00:00.39Z');

  it('keeps a legacy request open when the regular note was written earlier in that second', () => {
    expect(isFeedbackNeeded([earlierReply, request])).toBe(true);
    expect(isFeedbackNeeded([request, note('C', 'regular', '2026-11-01T00:00:00.4Z')])).toBe(false);
  });

  it('presents the request as feedback until a later regular note answers it', () => {
    expect(presentedNoteKind(request, [request, earlierReply])).toBe('feedback_needed');
    expect(presentedNoteKind(request, [request, note('C', 'regular', '2026-11-01T00:00:00.4Z')])).toBe('regular');
  });
});
