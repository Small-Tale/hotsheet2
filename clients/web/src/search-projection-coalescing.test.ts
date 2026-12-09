import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { flushDraftInputs } from './draft-input-coalescing';
import type { InlineSearchToken } from './inline-search';
import {
  createSearchProjection,
  isStructuralSearchChange,
  issuedSearchCovers,
  searchProjectionSignature,
  type SearchProjectionState,
} from './search-projection-coalescing';

const tag = (value: string, offset?: number): InlineSearchToken =>
  ({ kind: 'tag', value, raw: `tag:${value}`, offset }) as InlineSearchToken;

function harness() {
  let current: SearchProjectionState = { query: '', tokens: [] };
  const published: Array<{ query: string; coalesced: boolean }> = [];
  const projection = createSearchProjection(
    () => current,
    (next, coalesced) => {
      current = next;
      published.push({ query: next.query, coalesced });
    },
  );
  return { projection, published, current: () => current };
}

describe('isStructuralSearchChange (HS2-X72PD6)', () => {
  it('treats chips and clearing as structural, and plain typing, including the first character, as not', () => {
    const state = (query: string, tokens: InlineSearchToken[] = []) => ({ query, tokens });
    // HS2-XQ3FZW: the first character is plain typing; publishing it at once rendered the app mid-typing.
    expect(isStructuralSearchChange(state(''), state('a'))).toBe(false);
    expect(isStructuralSearchChange(state('  '), state(' a'))).toBe(false);
    expect(isStructuralSearchChange(state('a'), state(' '))).toBe(true);
    expect(isStructuralSearchChange(state('a'), state(''))).toBe(true);
    expect(isStructuralSearchChange(state('a'), state('ab'))).toBe(false);
    expect(isStructuralSearchChange(state('a'), state('a', [tag('x')]))).toBe(true);
    expect(isStructuralSearchChange(state('a', [tag('x')]), state('a', [tag('y')]))).toBe(true);
    // A chip moving because text was typed before it is not structural.
    expect(isStructuralSearchChange(state('a', [tag('x', 1)]), state('ab', [tag('x', 2)]))).toBe(false);
  });
});

describe('createSearchProjection (HS2-X72PD6)', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('publishes a whole typing burst, first character included, once at the pause (HS2-XQ3FZW)', () => {
    const { projection, published } = harness();
    projection.update({ query: 'f', tokens: [] });
    expect(published).toEqual([]);
    expect(projection.pending()).toBe(true);
    for (const query of ['fo', 'fox', 'foxe']) {
      projection.update({ query, tokens: [] });
      vi.advanceTimersByTime(100);
    }
    expect(published).toEqual([]);
    vi.advanceTimersByTime(150);
    expect(published).toEqual([{ query: 'foxe', coalesced: true }]);
    expect(projection.pending()).toBe(false);
  });

  it('publishes a lone first character at the pause, no later than its search used to start', () => {
    const { projection, published } = harness();
    projection.update({ query: 'f', tokens: [] });
    vi.advanceTimersByTime(149);
    expect(published).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(published).toEqual([{ query: 'f', coalesced: true }]);
  });

  it('clears at once, drops typing the clear supersedes, and coalesces the next first character again', () => {
    const { projection, published } = harness();
    projection.update({ query: 'a', tokens: [] });
    projection.flush();
    projection.update({ query: 'ab', tokens: [] });
    projection.update({ query: '', tokens: [] });
    expect(published).toEqual([
      { query: 'a', coalesced: true },
      { query: '', coalesced: false },
    ]);
    expect(projection.pending()).toBe(false);
    vi.advanceTimersByTime(500);
    expect(published).toHaveLength(2);
    // Typing again after the clear is plain typing once more, repeatedly.
    for (const round of ['x', 'y']) {
      const before = published.length;
      projection.update({ query: round, tokens: [] });
      expect(published).toHaveLength(before);
      expect(projection.pending()).toBe(true);
      vi.advanceTimersByTime(150);
      expect(published.at(-1)).toEqual({ query: round, coalesced: true });
      projection.update({ query: '', tokens: [] });
      expect(published.at(-1)).toEqual({ query: '', coalesced: false });
    }
  });

  it('cancels a first character erased inside the pause without publishing anything', () => {
    const { projection, published } = harness();
    projection.update({ query: 'a', tokens: [] });
    // The model is back at the published empty search, so the controller cancels the pending text.
    projection.cancel();
    vi.advanceTimersByTime(500);
    expect(published).toEqual([]);
  });

  it('lets a chip commit or a clear replace pending typing immediately', () => {
    const { projection, published, current } = harness();
    projection.update({ query: 'a', tokens: [] });
    projection.update({ query: 'ab', tokens: [] });
    expect(published).toEqual([]);
    projection.update({ query: 'ab', tokens: [tag('x')] });
    expect(published).toEqual([{ query: 'ab', coalesced: false }]);
    expect(current().tokens).toHaveLength(1);
    projection.update({ query: 'abc', tokens: [tag('x')] });
    projection.update({ query: '', tokens: [tag('x')] });
    expect(published.at(-1)).toEqual({ query: '', coalesced: false });
    // The cancelled typing never publishes stale text afterwards.
    vi.advanceTimersByTime(500);
    expect(published.at(-1)).toEqual({ query: '', coalesced: false });
  });

  it('publishes pending typing on flush and through flushDraftInputs, then refills cleanly', () => {
    const { projection, published } = harness();
    projection.update({ query: 'a', tokens: [] });
    projection.update({ query: 'ab', tokens: [] });
    projection.flush();
    expect(published.at(-1)).toEqual({ query: 'ab', coalesced: true });
    projection.update({ query: 'abc', tokens: [] });
    flushDraftInputs();
    expect(published.at(-1)).toEqual({ query: 'abc', coalesced: true });
    // Repeated flushes with nothing pending publish nothing.
    projection.flush();
    flushDraftInputs();
    // The first character waited too, so 'a' never published on its own.
    expect(published).toHaveLength(2);
    projection.update({ query: '', tokens: [] });
    projection.update({ query: 'z', tokens: [] });
    expect(published.at(-1)).toEqual({ query: '', coalesced: false });
    flushDraftInputs();
    expect(published.at(-1)).toEqual({ query: 'z', coalesced: true });
  });

  it('publishes a programmatic replacement immediately and drops typing it supersedes', () => {
    const { projection, published } = harness();
    projection.update({ query: 'a', tokens: [] });
    projection.update({ query: 'ab', tokens: [] });
    projection.update({ query: 'abc', tokens: [] }, { immediate: true });
    expect(published).toEqual([{ query: 'abc', coalesced: false }]);
    expect(projection.pending()).toBe(false);
    vi.advanceTimersByTime(500);
    expect(published).toHaveLength(1);
  });

  it('drops pending typing on cancel, as when the text returns to the published value', () => {
    const { projection, published } = harness();
    projection.update({ query: 'a', tokens: [] });
    projection.update({ query: 'ab', tokens: [] });
    projection.cancel();
    vi.advanceTimersByTime(500);
    expect(published).toEqual([]);
    expect(projection.pending()).toBe(false);
  });
});

describe('issuedSearchCovers (HS2-BK1A5F)', () => {
  const state = (query: string, tokens: InlineSearchToken[] = []): SearchProjectionState => ({ query, tokens });
  const issued = (query: string, generation: number, tokens: InlineSearchToken[] = []) => ({
    signature: searchProjectionSignature(state(query, tokens)),
    generation,
  });

  it('keeps the sent search when only surrounding whitespace changed', () => {
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY00 '), 4, false)).toBe(true);
    expect(issuedSearchCovers(issued('QQRY00', 4), state('  QQRY00'), 4, false)).toBe(true);
    expect(issuedSearchCovers(issued('QQRY00 ', 4), state('QQRY00'), 4, false)).toBe(true);
    expect(issuedSearchCovers(issued('QQRY00', 4, [tag('x', 7)]), state('QQRY00 ', [tag('x', 7)]), 4, false)).toBe(
      true,
    );
  });

  it('sends a changed search: other text, chips, or a chip that moved', () => {
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY0'), 4, false)).toBe(false);
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY00 x'), 4, false)).toBe(false);
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY00', [tag('x')]), 4, false)).toBe(false);
    expect(issuedSearchCovers(issued('a', 4, [tag('x', 1)]), state('a', [tag('x', 0)]), 4, false)).toBe(false);
    expect(issuedSearchCovers(issued('a', 4, [tag('x')]), state('a', [tag('y')]), 4, false)).toBe(false);
  });

  it('sends again once anything superseded the sent search, or with nothing sent yet', () => {
    // A sort, scope switch, or an edit armed and then held off by typing moved the generation on.
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY00 '), 5, false)).toBe(false);
    expect(issuedSearchCovers(issued('QQRY00', 4), state('QQRY00 '), 4, true)).toBe(false);
    expect(issuedSearchCovers(undefined, state('QQRY00'), 0, false)).toBe(false);
  });

  it('follows a repeated, reversed, and cleared sequence the way the workspace search runs it', () => {
    let generation = 0,
      sent: ReturnType<typeof issued> | undefined;
    const requests: string[] = [];
    // The workspace search's publish path: skip a covered state, else arm and send a new search.
    const publish = (next: SearchProjectionState) => {
      if (issuedSearchCovers(sent, next, generation, false)) return;
      generation += 2; // scheduleTicketSearch, then refreshTicketSearch
      sent = { signature: searchProjectionSignature(next), generation };
      requests.push(next.query.trim());
    };
    publish(state('QQRY00'));
    publish(state('QQRY00 '));
    publish(state('QQRY00'));
    publish(state('QQRY00  '));
    expect(requests).toEqual(['QQRY00']);
    publish(state('QQRY00 a'));
    publish(state('QQRY00'));
    expect(requests).toEqual(['QQRY00', 'QQRY00 a', 'QQRY00']);
    publish(state(''));
    publish(state('  '));
    publish(state('QQRY00'));
    expect(requests).toEqual(['QQRY00', 'QQRY00 a', 'QQRY00', '', 'QQRY00']);
  });
});
