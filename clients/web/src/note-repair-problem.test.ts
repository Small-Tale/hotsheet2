import { describe, expect, it } from 'vitest';

import { noteRepairProblemDescription } from './note-repair-problem';

describe('HS2-W3SJDZ note repair problem', () => {
  it('requires a specific preset or nonblank details', () => {
    expect(noteRepairProblemDescription('', ' ')).toBe('');
    expect(noteRepairProblemDescription('other', '')).toBe('');
    expect(noteRepairProblemDescription('unknown', '')).toBe('');
    expect(noteRepairProblemDescription('formatting', '')).toBe('Formatting is broken');
    expect(noteRepairProblemDescription('duplicate', '  Keep the explanation.  ')).toBe(
      'Duplicated text. Keep the explanation.',
    );
    expect(noteRepairProblemDescription('', ' Broken list ')).toBe('Broken list');
    expect(noteRepairProblemDescription('other', 'Broken list')).toBe('Broken list');
  });
});
