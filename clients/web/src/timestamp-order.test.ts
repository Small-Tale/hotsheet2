import { describe, expect, it } from 'vitest';

import { compareTimestamps, laterTimestamp } from './timestamp-order';

describe('compareTimestamps (HS2-EH1Y35, HS2-QYCATJ)', () => {
  it('orders trimmed fractions by instant, not text', () => {
    // Text order puts '.39Z' after '.39331Z' because 'Z' sorts above a digit.
    expect(['2026-12-01T10:00:14.39Z', '2026-12-01T10:00:14.39331Z'].sort()[0]).toBe('2026-12-01T10:00:14.39331Z');
    expect(compareTimestamps('2026-12-01T10:00:14.39Z', '2026-12-01T10:00:14.39331Z')).toBe(-1);
    expect(compareTimestamps('2026-12-01T10:00:14.39331Z', '2026-12-01T10:00:14.39Z')).toBe(1);
    expect(compareTimestamps('2026-12-01T10:00:14Z', '2026-12-01T10:00:14.000000001Z')).toBe(-1);
    expect(compareTimestamps('2026-12-01T10:00:13.999999999Z', '2026-12-01T10:00:14Z')).toBe(-1);
  });

  it('treats equivalent spellings and offsets as the same instant', () => {
    expect(compareTimestamps('2026-12-01T10:00:14.5Z', '2026-12-01T10:00:14.500000Z')).toBe(0);
    expect(compareTimestamps('2026-12-01T12:00:14.5+02:00', '2026-12-01T10:00:14.5z')).toBe(0);
    expect(compareTimestamps('2026-12-01T02:00:00-0800', '2026-12-01T10:00:00Z')).toBe(0);
    expect(compareTimestamps('2026-12-01T09:59:59Z', '2026-12-01T10:00:00+00:00')).toBe(-1);
  });

  it('sorts unparseable and missing values first and compares them as text', () => {
    expect(compareTimestamps('not a time', '2026-12-01T10:00:00Z')).toBe(-1);
    expect(compareTimestamps('2026-12-01T10:00:00Z', undefined)).toBe(1);
    expect(compareTimestamps('', null)).toBe(0);
    expect(compareTimestamps('alpha', 'beta')).toBe(-1);
    expect(compareTimestamps('beta', 'alpha')).toBe(1);
    expect(compareTimestamps('2026-13-45T10:00:00Z', 'zz')).toBe(-1);
  });

  it('picks the later instant and keeps the left value on a tie', () => {
    expect(laterTimestamp('2026-12-01T10:00:14.39331Z', '2026-12-01T10:00:14.39Z')).toBe('2026-12-01T10:00:14.39331Z');
    expect(laterTimestamp('2026-12-01T10:00:14.39Z', '2026-12-01T10:00:14.39331Z')).toBe('2026-12-01T10:00:14.39331Z');
    expect(laterTimestamp('2026-12-01T10:00:14.5Z', '2026-12-01T10:00:14.50Z')).toBe('2026-12-01T10:00:14.5Z');
    expect(laterTimestamp('', '2026-12-01T10:00:14Z')).toBe('2026-12-01T10:00:14Z');
  });
});
