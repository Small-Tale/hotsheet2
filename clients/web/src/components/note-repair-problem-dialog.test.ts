import { describe, expect, it } from 'vitest';

import { NoteRepairProblemDialog } from './note-repair-problem-dialog';

describe('HS2-W3SJDZ NoteRepairProblemDialog', () => {
  it('renders the approved presets and enables Continue only when the draft describes a problem', () => {
    const empty = String(NoteRepairProblemDialog({ draft: { problem: '', details: '' } }));
    expect(empty).toContain('Formatting is broken');
    expect(empty).toContain('Duplicated text');
    expect(empty).toContain('Wrong section');
    expect(empty).toContain('Something else');
    expect(empty).toContain('Describe the Problem');
    expect(empty).toMatch(/data-action="continue-note-repair-problem"[^>]*disabled/u);
    const filled = String(NoteRepairProblemDialog({ draft: { problem: 'other', details: 'Fix it' } }));
    expect(filled).not.toMatch(/data-action="continue-note-repair-problem"[^>]*disabled/u);
  });
});
