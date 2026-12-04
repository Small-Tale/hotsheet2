import { describe, expect, it } from 'vitest';

import { ticketHighlight } from './announcer-highlight';

describe('ticketHighlight (HS2-G3HJZH, HS2-HR13S8)', () => {
  it('reads current, replayed, and mixed-version activity as a single highlight', () => {
    const speech = { spoken: 'I started.', speak: true };
    const expected = { kind: 'started', ...speech };
    expect(ticketHighlight({ detail: { ...speech, highlight: 'started' } })).toEqual(expected);
    expect(ticketHighlight({ detail: { ...speech, milestone: 'started' } })).toEqual(expected);
    expect(ticketHighlight({ detail: { ...speech, highlight: 'started', milestone: 'started' } })).toEqual(expected);
    expect(ticketHighlight({ detail: { ...speech, highlight: 'started', milestone: 'testing' } })).toEqual(expected);
    expect(ticketHighlight({ detail: { ...speech, highlight: 12, milestone: 'started' } })).toEqual(expected);
  });

  it('retains speech and importance from legacy activity records', () => {
    expect(
      ticketHighlight({ detail: { milestone: 'question', spoken: ' I have a question (QXVHPB). ', speak: true } }),
    ).toEqual({ kind: 'question', spoken: 'I have a question (QXVHPB).', speak: true });
    expect(ticketHighlight({ detail: { milestone: 'started', spoken: 'I started.', speak: false } })?.speak).toBe(
      false,
    );
    expect(ticketHighlight({ detail: { milestone: 'started', spoken: 'I started.' } })?.speak).toBe(false);
  });

  it('ignores ordinary tool events and malformed details', () => {
    for (const detail of [
      null,
      undefined,
      'text',
      [],
      { path: 'src/a.ts' },
      { milestone: '', spoken: 'x' },
      { milestone: 'started', spoken: '  ' },
      { milestone: 'started', spoken: 3 },
      { milestone: 7, spoken: 'x' },
    ])
      expect(ticketHighlight({ detail })).toBeUndefined();
  });
});
