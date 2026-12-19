// HS2-49RW6Q: row items keep their object while a ticket's final row props are unchanged.
import { afterEach, describe, expect, it } from 'vitest';

import type { TicketRowProps } from './components/ticket-row';
import { defined } from './test-defined';
import {
  eachKeyPart,
  internSegmentRows,
  resetTicketRowItemInterners,
  RowItemInterner,
  RowItemInterners,
  samePlainValue,
  segmentEachKey,
  ticketRowItemInterners,
  ticketRowItemKey,
} from './ticket-row-items';

const row = (slug: string, extra: Partial<TicketRowProps> = {}): TicketRowProps => ({
  slug,
  title: `Synthetic ticket ${slug}`,
  status: 'not_started',
  priority: 'default',
  category: 'task',
  tags: [],
  ...extra,
});

afterEach(() => {
  resetTicketRowItemInterners();
});

describe('samePlainValue', () => {
  it('compares primitives, arrays and nested plain objects structurally', () => {
    expect(samePlainValue(1, 1)).toBe(true);
    expect(samePlainValue(Number.NaN, Number.NaN)).toBe(true);
    expect(samePlainValue('a', 'b')).toBe(false);
    expect(samePlainValue(null, {})).toBe(false);
    expect(samePlainValue([1, [2]], [1, [2]])).toBe(true);
    expect(samePlainValue([1, 2], [1, 2, 3])).toBe(false);
    expect(samePlainValue([1], { 0: 1 })).toBe(false);
    expect(samePlainValue({ a: { b: ['x'] } }, { a: { b: ['x'] } })).toBe(true);
    expect(samePlainValue({ a: { b: ['x'] } }, { a: { b: ['y'] } })).toBe(false);
    expect(samePlainValue({ a: 1 }, { b: 1 })).toBe(false);
  });

  it('treats an undefined field as a missing one', () => {
    expect(samePlainValue({ a: 1, b: undefined }, { a: 1 })).toBe(true);
    expect(samePlainValue({ a: 1 }, { a: 1, b: undefined })).toBe(true);
    expect(samePlainValue({ a: undefined }, { a: null })).toBe(false);
  });

  it('compares functions and class instances by identity', () => {
    const fn = () => 1;
    expect(samePlainValue({ fn }, { fn })).toBe(true);
    expect(samePlainValue({ fn }, { fn: () => 1 })).toBe(false);
    expect(samePlainValue(new Date(0), {})).toBe(false);
  });
});

describe('RowItemInterner', () => {
  it('keeps an unchanged row object across passes of fresh props', () => {
    const interner = new RowItemInterner<TicketRowProps>();
    const first = interner.intern([row('A-1'), row('A-2')], ticketRowItemKey);
    const second = interner.intern([row('A-1'), row('A-2')], ticketRowItemKey);
    expect(second[0]).toBe(first[0]);
    expect(second[1]).toBe(first[1]);
  });

  it('hands back a new object for a changed row only', () => {
    const interner = new RowItemInterner<TicketRowProps>();
    const first = interner.intern([row('A-1'), row('A-2')], ticketRowItemKey);
    const changed = row('A-2', { title: 'Renamed' });
    const second = interner.intern([row('A-1'), changed], ticketRowItemKey);
    expect(second[0]).toBe(first[0]);
    expect(second[1]).toBe(changed);
    // The changed object is what the next unchanged pass keeps.
    expect(interner.intern([row('A-1'), row('A-2', { title: 'Renamed' })], ticketRowItemKey)[1]).toBe(changed);
  });

  it('follows rows through reorder, removal and re-adding', () => {
    const interner = new RowItemInterner<TicketRowProps>();
    const [a, b] = interner.intern([row('A-1'), row('A-2')], ticketRowItemKey);
    const reordered = interner.intern([row('A-2'), row('A-1')], ticketRowItemKey);
    expect(reordered).toEqual([b, a]);
    expect(reordered[0]).toBe(b);
    interner.intern([row('A-2')], ticketRowItemKey);
    expect(interner.size).toBe(1);
    // A row that left the collection comes back as a fresh object.
    const readded = interner.intern([row('A-2'), row('A-1')], ticketRowItemKey);
    expect(readded[0]).toBe(b);
    expect(readded[1]).not.toBe(a);
    expect(interner.intern([], ticketRowItemKey)).toEqual([]);
    expect(interner.size).toBe(0);
  });

  it('never returns one object at two indices for a repeated key', () => {
    const interner = new RowItemInterner<TicketRowProps>();
    interner.intern([row('A-1')], ticketRowItemKey);
    const twice = interner.intern([row('A-1'), row('A-1')], ticketRowItemKey);
    expect(twice[0]).not.toBe(twice[1]);
  });

  it('keys by the source-qualified id before the slug', () => {
    expect(ticketRowItemKey({ slug: 'A-1', qualifiedId: 'c1:01X' })).toBe('c1:01X');
    expect(ticketRowItemKey({ slug: 'A-1' })).toBe('A-1');
    const interner = new RowItemInterner<TicketRowProps>();
    const [jira, git] = interner.intern(
      [row('A-1', { qualifiedId: 'jira:1' }), row('A-1', { qualifiedId: 'git:1' })],
      ticketRowItemKey,
    );
    expect(jira).not.toBe(git);
  });
});

describe('RowItemInterners', () => {
  it('keeps one interner per collection and forgets them on reset', () => {
    const interners = new RowItemInterners<TicketRowProps>();
    expect(interners.for('workspace')).toBe(interners.for('workspace'));
    expect(interners.for('workspace')).not.toBe(interners.for('terminal-rail'));
    const kept = interners.for('workspace');
    interners.reset();
    expect(interners.for('workspace')).not.toBe(kept);
  });

  it('resets the shared ticket interners', () => {
    const kept = ticketRowItemInterners.for('workspace');
    resetTicketRowItemInterners();
    expect(ticketRowItemInterners.for('workspace')).not.toBe(kept);
  });
});

describe('eachKeyPart', () => {
  it('produces valid, distinct Kerf list keys from any text', () => {
    const valid = /^[A-Za-z0-9_.:/-]+$/u;
    const inputs = ['Release 2.0', 'a-b', 'a--b', 'a_b', 'a_2d_b', 'Émoji ✓', '', 'c5:01M9/x'];
    const parts = inputs.map(eachKeyPart);
    for (const part of parts) {
      expect(part).toMatch(valid);
      expect(part).not.toContain('--');
    }
    expect(new Set(parts).size).toBe(inputs.length);
    expect(eachKeyPart('c5:01M9/x')).toBe('c5:01M9/x');
  });
});

describe('internSegmentRows', () => {
  it('passes an unkeyed collection through and keeps keyed rows across segments', () => {
    const plain = [[row('A-1')], [row('A-2')]];
    expect(internSegmentRows(undefined, plain)).toEqual(plain);
    expect(internSegmentRows(undefined, plain)[0]).toBe(plain[0]);
    const interned = internSegmentRows('workspace', [[row('A-1')], [row('A-2')]]);
    const a = defined(interned[0]?.[0]),
      b = defined(interned[1]?.[0]);
    // A row that moves to another segment keeps its object.
    const moved = internSegmentRows('workspace', [[row('A-2'), row('A-1')], []]);
    expect(defined(moved[0])[0]).toBe(b);
    expect(defined(moved[0])[1]).toBe(a);
    expect(moved[1]).toEqual([]);
    // Collections intern independently.
    expect(defined(internSegmentRows('terminal-rail', [[row('A-1')]])[0])[0]).not.toBe(a);
  });

  it('builds each() keys only for a keyed collection', () => {
    expect(segmentEachKey(undefined, 'rows')).toBeUndefined();
    expect(segmentEachKey('workspace:column:not-started', 'rows')).toBe('workspace:column:not_2d_started/rows');
  });
});
