import { describe, expect, it } from 'vitest';

import {
  NOTE_REPAIR_DIFF_CELL_LIMIT,
  noteRepairChangedSegments,
  noteRepairDisplayLines,
  tokenizeNoteText,
} from './note-repair-diff';

const marked = (before: string, after: string, limit?: number) =>
  noteRepairChangedSegments(before, after, limit)
    .filter((segment) => segment.changed)
    .map((segment) => segment.text);
const joined = (before: string, after: string, limit?: number) =>
  noteRepairChangedSegments(before, after, limit)
    .map((segment) => segment.text)
    .join('');

describe('HS2-P4ZW5Q note repair changed-text diff', () => {
  it('tokenizes losslessly into words, whitespace runs, newlines, punctuation, CJK and emoji', () => {
    const text =
      'Build  the\tpkg.\n\n- [x] \u4fee\u590d\u8bf4\u660e \u{1f469}\u{1f3fd}\u200d\u{1f4bb} \u{1f1ef}\u{1f1f5} caf\u00e9 e\u0301';
    const tokens = tokenizeNoteText(text);
    expect(tokens.join('')).toBe(text);
    expect(tokens).toContain('  ');
    expect(tokens).toContain('\n');
    expect(tokens).toContain('\u4fee');
    expect(tokens).toContain('\u{1f469}\u{1f3fd}\u200d\u{1f4bb}');
    expect(tokens).toContain('\u{1f1ef}\u{1f1f5}');
    expect(tokens).toContain('caf\u00e9');
    expect(tokens).toContain('e\u0301');
    expect(tokenizeNoteText('')).toEqual([]);
  });

  it('leaves identical text unmarked, including empty text', () => {
    expect(noteRepairChangedSegments('Same note.', 'Same note.')).toEqual([{ text: 'Same note.', changed: false }]);
    expect(noteRepairChangedSegments('', '')).toEqual([]);
  });

  it('marks a pure insertion, and marks all of After when Before is empty', () => {
    expect(marked('Build and confirm.', 'Build it and confirm.')).toEqual(['it']);
    expect(marked('Ship', 'Ship it now')).toEqual(['it now']);
    expect(noteRepairChangedSegments('', 'New note')).toEqual([{ text: 'New note', changed: true }]);
  });

  it('marks nothing for a pure deletion, whose text is only visible in Before', () => {
    expect(marked('Build package package and confirm.', 'Build package and confirm.')).toEqual([]);
    expect(joined('Build package package and confirm.', 'Build package and confirm.')).toBe(
      'Build package and confirm.',
    );
    expect(noteRepairChangedSegments('Old note', '')).toEqual([]);
  });

  it('marks only the replacing words and joins changes separated by one space', () => {
    expect(
      marked('Build package package and confirm signature.', 'Build the package and confirm its signature.'),
    ).toEqual(['the', 'its']);
    expect(marked('Use the old flow here.', 'Use a brand new path here.')).toEqual(['a brand new path']);
  });

  it('keeps line breaks out of joined spans and handles multiline Markdown', () => {
    const before = 'Release check\n\n- Build\n- Upload',
      after = 'Release check\n\n- Build the package\n- Upload after review';
    expect(marked(before, after)).toEqual(['the package', 'after review']);
    expect(joined(before, after)).toBe(after);
    expect(marked('A\nB', 'A\n\nB')).toEqual(['\n']);
  });

  it('matches repeated text deterministically', () => {
    const before = 'a b a b a b',
      after = 'a b a c a b';
    expect(marked(before, after)).toEqual(['c']);
    expect(noteRepairChangedSegments(before, after)).toEqual(noteRepairChangedSegments(before, after));
  });

  it('marks a whitespace-only change so it is never silently unmarked', () => {
    expect(marked('one two', 'one  two')).toEqual(['  ']);
  });

  it('diffs unicode at word or character grain without splitting clusters', () => {
    expect(marked('\u4fee\u590d\u8bf4\u660e', '\u4fee\u6539\u8bf4\u660e')).toEqual(['\u6539']);
    expect(marked('Ship \u{1f680} today', 'Ship \u{1f469}\u{1f3fd}\u200d\u{1f4bb} today')).toEqual([
      '\u{1f469}\u{1f3fd}\u200d\u{1f4bb}',
    ]);
    expect(marked('caf\u00e9 au lait', 'cafe\u0301 au lait')).toEqual(['cafe\u0301']);
  });

  it('stays exact and local for a very long note with one change', () => {
    const words = Array.from({ length: 20_000 }, (_, index) => `word${index % 97}`);
    const before = words.join(' '),
      after = [...words.slice(0, 10_000), 'changed', ...words.slice(10_001)].join(' ');
    expect(marked(before, after)).toEqual(['changed']);
    expect(joined(before, after)).toBe(after);
  });

  it('marks the whole differing middle when the LCS table would exceed its bound', () => {
    const before = 'keep x1 x2 x3 x4 end',
      after = 'keep y1 x2 y3 x4 end';
    expect(marked(before, after)).toEqual(['y1', 'y3']);
    expect(marked(before, after, 4)).toEqual(['y1 x2 y3']);
    expect(joined(before, after, 4)).toBe(after);
    expect(NOTE_REPAIR_DIFF_CELL_LIMIT).toBeGreaterThan(100_000);
  });

  it('splits display lines and keeps indentation, space runs and tabs visible', () => {
    const lines = noteRepairDisplayLines(noteRepairChangedSegments('- a\n  - b', '- a\n  - b  c\n\n\tz'));
    expect(lines.map((line) => line.map((segment) => segment.text).join(''))).toEqual([
      '- a',
      '\u00a0\u00a0- b \u00a0c',
      '',
      '\u00a0\u00a0\u00a0\u00a0z',
    ]);
    expect(lines[1]!.filter((segment) => segment.changed).map((segment) => segment.text)).toEqual(['c']);
    expect(noteRepairDisplayLines([])).toEqual([[]]);
  });
});
