import { describe, expect, it } from 'vitest';

import {
  announcerDigest,
  announcerItem,
  isAfterCleared,
  latestReelTimestamp,
  mergeAnnouncerReel,
  retainedAnnouncerReel,
} from './announcer-reel';
import type { ActivityEvent } from './api';

const event = (id: string, ts: string, importance: ActivityEvent['importance'] = 'normal'): ActivityEvent => ({
  id,
  ts,
  tool: 'codex',
  kind: 'edit',
  summary: `Changed synthetic ${id}`,
  importance,
});

describe('HS2-5PSQJQ Announcer reel', () => {
  it('merges linked project windows in time order without narrating a shared store twice', () => {
    const first = event('A', '2026-10-01T10:00:00Z');
    const second = event('B', '2026-10-01T10:01:00Z', 'high');
    const reel = retainedAnnouncerReel([
      { id: 'one', name: 'One', events: [{ store_id: 'shared', event: first }] },
      {
        id: 'two',
        name: 'Two',
        events: [
          { store_id: 'second', event: second },
          { store_id: 'shared', event: first },
        ],
      },
    ]);
    expect(reel.map((item) => item.key)).toEqual(['shared:A', 'second:B']);
    expect(announcerDigest(reel).map((item) => item.key)).toEqual(['shared:A', 'second:B']);
  });

  it('deduplicates a replay, caps the reel, and discards retained content fields', () => {
    const before = announcerItem('one', 'One', 'store', event('A', '2026-10-01T10:00:00Z', 'low'));
    const changed = announcerItem('one', 'One', 'store', {
      ...event('B', '2026-10-01T10:01:00Z'),
      detail: {
        path: 'src/example.ts',
        operation: 'edit',
        file_count: 2,
        before: 'one',
        after: 'two',
        diff: 'private',
      },
    });
    expect(before.change).toBeUndefined();
    expect(changed.change).toEqual({ path: 'src/example.ts', operation: 'edit', fileCount: 2 });
    const replayed = mergeAnnouncerReel([before, changed], [changed], 1);
    expect(replayed.map((item) => item.key)).toEqual(['store:B']);
    expect(announcerDigest([before, changed])).toEqual([changed]);
  });
});

describe('HS2-QYCATJ Announcer reel orders trimmed fractions by instant', () => {
  const earlier = announcerItem('one', 'One', 'store', event('Z', '2026-10-01T10:00:14.39Z'));
  const later = announcerItem('one', 'One', 'store', event('A', '2026-10-01T10:00:14.39331Z'));

  it('merges by instant, not text', () => {
    expect(mergeAnnouncerReel([later], [earlier]).map((item) => item.key)).toEqual(['store:Z', 'store:A']);
  });

  it('keeps only items after the cleared mark by instant, and an empty mark clears nothing', () => {
    expect(isAfterCleared(later, '2026-10-01T10:00:14.39Z')).toBe(true);
    expect(isAfterCleared(earlier, '2026-10-01T10:00:14.39331Z')).toBe(false);
    expect(isAfterCleared(earlier, '2026-10-01T10:00:14.390Z')).toBe(false);
    expect(isAfterCleared(earlier, '')).toBe(true);
  });

  it('advances the cleared mark to the newest instant, never backward', () => {
    expect(latestReelTimestamp([later, earlier], '')).toBe('2026-10-01T10:00:14.39331Z');
    expect(latestReelTimestamp([earlier], '2026-10-01T10:00:14.3933Z')).toBe('2026-10-01T10:00:14.3933Z');
    expect(latestReelTimestamp([], '2026-10-01T10:00:14Z')).toBe('2026-10-01T10:00:14Z');
  });
});
