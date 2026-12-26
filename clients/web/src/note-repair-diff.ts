/**
 * Changed-text highlighting for the note repair preview (HS2-P4ZW5Q).
 *
 * The preview marks only the added or replaced spans of the proposed (After) text; removed content
 * stays visible in Before. The diff is word-level, deterministic, and bounded: a common prefix and
 * suffix are trimmed first, and the remaining middle runs an LCS only while its table fits
 * `NOTE_REPAIR_DIFF_CELL_LIMIT` cells. A larger middle is marked whole, which stays correct (every
 * change is inside it) at a coarser grain.
 */

/** One run of After text, marked when it was added or replaced. */
export interface NoteRepairDiffSegment {
  text: string;
  changed: boolean;
}

/** About 4 MB of LCS table; a long note with a local change never reaches it (prefix/suffix trim). */
export const NOTE_REPAIR_DIFF_CELL_LIMIT = 1_000_000;

// Word runs (letters, digits, combining marks, connector punctuation) except CJK, which has no spaces
// between words and diffs per character; horizontal whitespace runs; each newline; an emoji with its
// joiners, selectors, and skin-tone modifiers; a regional-indicator flag pair; else one code point
// with its combining marks.
const TOKEN =
  /(?:(?![\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}])[\p{L}\p{N}\p{M}\p{Pc}])+|[^\S\n]+|\n|\p{Extended_Pictographic}(?:(?:\p{Join_Control}|\p{Variation_Selector}|\p{Emoji_Modifier}|\p{M})\p{Extended_Pictographic}?)*|\p{Regional_Indicator}{2}|[^]\p{M}*/gu;

/** Split note text into diff tokens whose concatenation is exactly the input. */
export function tokenizeNoteText(text: string): string[] {
  return text.match(TOKEN) ?? [];
}

const isBlank = (text: string) => !/\S/u.test(text);

function push(segments: NoteRepairDiffSegment[], text: string, changed: boolean) {
  if (!text) return;
  const last = segments.at(-1);
  if (last?.changed === changed) last.text += text;
  else segments.push({ text, changed });
}

/** Mark each After token that is not part of a longest common subsequence with Before. */
function middleChanges(before: readonly string[], after: readonly string[], cellLimit: number): boolean[] {
  const n = before.length,
    m = after.length;
  if (!n || (n + 1) * (m + 1) > cellLimit) return after.map(() => true);
  const width = m + 1,
    table = new Uint32Array((n + 1) * width),
    // Out-of-range cells are the zero border row and column.
    cell = (i: number, j: number) => table[i * width + j] ?? 0;
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      table[i * width + j] = before[i] === after[j] ? cell(i + 1, j + 1) + 1 : Math.max(cell(i + 1, j), cell(i, j + 1));
  const changed: boolean[] = [];
  let i = 0,
    j = 0;
  while (j < m) {
    if (i < n && before[i] === after[j]) {
      changed.push(false);
      i++;
      j++;
    } else if (i < n && cell(i + 1, j) >= cell(i, j + 1)) i++;
    else {
      changed.push(true);
      j++;
    }
  }
  return changed;
}

/**
 * The After text as unchanged and changed runs. Whitespace between two changes joins them into one
 * span, and a span's own leading/trailing whitespace stays unmarked unless the change is whitespace
 * only. Concatenating the segments' text always reproduces `after` exactly.
 */
export function noteRepairChangedSegments(
  before: string,
  after: string,
  cellLimit = NOTE_REPAIR_DIFF_CELL_LIMIT,
): NoteRepairDiffSegment[] {
  if (before === after) return after ? [{ text: after, changed: false }] : [];
  const a = tokenizeNoteText(before),
    b = tokenizeNoteText(after);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
  const middle = middleChanges(a.slice(start, a.length - end), b.slice(start, b.length - end), cellLimit);
  const flags = b.map((_, index) => index >= start && index < b.length - end && middle[index - start] === true);
  // Join changes separated only by unchanged whitespace (other than a line break), so "the new" is one span.
  for (let index = 1; index < b.length - 1; index++)
    if (!flags[index] && flags[index - 1] && flags[index + 1] && /^[^\S\n]+$/u.test(b[index] ?? ''))
      flags[index] = true;
  const raw: NoteRepairDiffSegment[] = [];
  b.forEach((token, index) => {
    push(raw, token, flags[index] === true);
  });
  const segments: NoteRepairDiffSegment[] = [];
  for (const segment of raw) {
    if (!segment.changed || isBlank(segment.text)) {
      push(segments, segment.text, segment.changed);
      continue;
    }
    const core = segment.text.trim(),
      lead = segment.text.indexOf(core);
    push(segments, segment.text.slice(0, lead), false);
    push(segments, core, true);
    push(segments, segment.text.slice(lead + core.length), false);
  }
  return segments;
}

/**
 * Split segments into display lines, keeping every literal character visible without a
 * preserve-whitespace text mode (KF-Z6DKKA): a tab becomes four spaces, and a space that starts a
 * line or follows another space becomes a no-break space so indentation and runs do not collapse.
 */
export function noteRepairDisplayLines(segments: readonly NoteRepairDiffSegment[]): NoteRepairDiffSegment[][] {
  let line: NoteRepairDiffSegment[] = [];
  const lines = [line];
  let previous = '\n';
  for (const segment of segments)
    segment.text.split('\n').forEach((piece, index) => {
      if (index > 0) {
        line = [];
        lines.push(line);
        previous = '\n';
      }
      let text = '';
      for (const character of piece.replace(/\t/gu, '    ')) {
        text += character === ' ' && (previous === ' ' || previous === '\n') ? '\u00a0' : character;
        previous = character;
      }
      if (text) line.push({ text, changed: segment.changed });
    });
  return lines;
}
