import { describe, expect, it } from 'vitest';

import { entryOf } from './record-entry';

describe('entryOf (HS2-CPM8A5)', () => {
  it('returns present entries, including falsy ones, and undefined for absent keys', () => {
    const record: Record<string, number | null> = { alpha: 1, zero: 0, none: null };
    expect(entryOf(record, 'alpha')).toBe(1);
    expect(entryOf(record, 'zero')).toBe(0);
    expect(entryOf(record, 'none')).toBeNull();
    expect(entryOf(record, 'missing')).toBeUndefined();
  });

  it('ignores inherited names', () => {
    const record: Record<string, string> = {};
    expect(entryOf(record, 'constructor')).toBeUndefined();
    expect(entryOf(record, 'toString')).toBeUndefined();
    expect(entryOf(Object.create({ inherited: 'x' }) as Record<string, string>, 'inherited')).toBeUndefined();
  });
});
