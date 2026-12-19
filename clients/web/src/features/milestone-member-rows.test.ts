import { describe, expect, it } from 'vitest';

import type { MilestoneSummary, TicketRow } from '../api';
import { defined } from '../test-defined';
import {
  createMilestoneMemberRows,
  MILESTONE_MEMBER_ROWS_CACHE_LIMIT,
  milestoneMemberKey,
  withContextRows,
} from './milestone-member-rows';

const summary = (id: string) => ({ id }) as MilestoneSummary;
const row = (id: string, title = id) => ({ connection_id: 'git', id, qualified_id: `git:${id}`, title }) as TicketRow;

function deferred() {
  let resolve!: (rows: readonly TicketRow[]) => void, reject!: (error: unknown) => void;
  const promise = new Promise<readonly TicketRow[]>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  // The controller subscribed before the fixture completes the answer.
  return {
    promise,
    resolve(rows: readonly TicketRow[]) {
      resolve(rows);
      return promise;
    },
    reject(error: unknown) {
      reject(error);
      return promise.catch(() => undefined);
    },
  };
}

function harness() {
  const calls: { projectId: string; milestoneId: string; answer: ReturnType<typeof deferred> }[] = [];
  const rows = createMilestoneMemberRows<{ id: string }>((project, milestoneId) => {
    const answer = deferred();
    calls.push({ projectId: project.id, milestoneId, answer });
    return answer.promise;
  });
  return { rows, calls };
}

describe('milestone member rows (HS2-TB9YAR)', () => {
  it('keys rows by connection and id', () => {
    expect(milestoneMemberKey({ connection_id: 'github:1', id: '42' })).toBe('github:1:42');
  });

  it('loads once per summary and exposes rows only for the inspected milestone', async () => {
    const { rows, calls } = harness(),
      first = summary('m1');
    rows.sync({ id: 'p1' }, first);
    rows.sync({ id: 'p1' }, first);
    expect(calls).toHaveLength(1);
    expect(rows.rowsFor('p1', 'm1')).toBeUndefined();
    await defined(calls[0]).answer.resolve([row('a'), row('b')]);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:a', 'git:b']);
    expect(rows.rowsFor('p1', 'm2')).toBeUndefined();
    expect(rows.rowsFor('p2', 'm1')).toBeUndefined();
  });

  it('reloads on a refreshed summary, keeping the shown rows until the answer arrives', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[0]).answer.resolve([row('a', 'Old')]);
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(calls).toHaveLength(2);
    expect(rows.rowsFor('p1', 'm1')?.['git:a']?.title).toBe('Old');
    await defined(calls[1]).answer.resolve([row('a', 'New')]);
    expect(rows.rowsFor('p1', 'm1')?.['git:a']?.title).toBe('New');
  });

  it('drops a superseded answer, out of order', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    rows.sync({ id: 'p1' }, summary('m2'));
    await Promise.all([defined(calls[1]).answer.resolve([row('two')]), defined(calls[0]).answer.resolve([row('one')])]);
    expect(rows.rowsFor('p1', 'm1')).toBeUndefined();
    expect(Object.keys(rows.rowsFor('p1', 'm2') ?? {})).toEqual(['git:two']);
  });

  it('clears rows when switching milestones and when nothing is inspected', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[0]).answer.resolve([row('a')]);
    rows.sync({ id: 'p1' }, summary('m2'));
    expect(rows.state.value).toBeUndefined();
    expect(rows.settledFor('p1', 'm2')).toBe(false);
    rows.reset();
    await defined(calls[1]).answer.resolve([row('b')]);
    expect(rows.state.value).toBeUndefined();
    // Re-inspecting the same summary object after a reset loads again (empty-then-refill).
    const again = summary('m1');
    rows.sync({ id: 'p1' }, again);
    await defined(calls[2]).answer.resolve([row('c')]);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:c']);
  });

  it('keeps shown rows on a failed refresh and reports empty rows on a failed first read', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[0]).answer.resolve([row('a')]);
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[1]).answer.reject(new Error('offline'));
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:a']);
    rows.sync({ id: 'p1' }, summary('m3'));
    await defined(calls[2]).answer.reject(new Error('offline'));
    expect(rows.rowsFor('p1', 'm3')).toEqual({});
  });
});

describe('milestone member rows settle and cache (HS2-F4GWJY)', () => {
  it('is unsettled while a read is in flight, before any sync, and settled once it answers or fails', async () => {
    const { rows, calls } = harness();
    // A render that lands before sync follows the selection counts as loading.
    expect(rows.settledFor('p1', 'm1')).toBe(false);
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(rows.settledFor('p1', 'm1')).toBe(false);
    await defined(calls[0]).answer.resolve([row('a')]);
    expect(rows.settledFor('p1', 'm1')).toBe(true);
    expect(rows.settledFor('p1', 'm2')).toBe(false);
    expect(rows.settledFor('p2', 'm1')).toBe(false);
    // A refresh keeps the rows and is unsettled until it answers, then a failure settles it again.
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(rows.settledFor('p1', 'm1')).toBe(false);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:a']);
    await defined(calls[1]).answer.reject(new Error('offline'));
    expect(rows.settledFor('p1', 'm1')).toBe(true);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:a']);
    // A failed first read settles with no rows, so the identity fallback shows.
    rows.sync({ id: 'p1' }, summary('m9'));
    await defined(calls[2]).answer.reject(new Error('offline'));
    expect(rows.settledFor('p1', 'm9')).toBe(true);
    expect(rows.rowsFor('p1', 'm9')).toEqual({});
  });

  it('shows cached rows at once when switching back, then reconciles with the fresh read', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[0]).answer.resolve([row('a', 'Old')]);
    rows.sync({ id: 'p1' }, summary('m2'));
    await defined(calls[1]).answer.resolve([row('b')]);
    // Back to m1, repeatedly: its cached rows show immediately while its read is in flight.
    for (const [index, title, next] of [
      [2, 'New', 'm2'],
      [4, 'Newer', 'm2'],
    ] as const) {
      rows.sync({ id: 'p1' }, summary('m1'));
      expect(rows.rowsFor('p1', 'm1')?.['git:a']).toBeDefined();
      expect(rows.settledFor('p1', 'm1')).toBe(false);
      await defined(calls[index]).answer.resolve([row('a', title)]);
      expect(rows.rowsFor('p1', 'm1')?.['git:a']?.title).toBe(title);
      expect(rows.settledFor('p1', 'm1')).toBe(true);
      rows.sync({ id: 'p1' }, summary(next));
      expect(Object.keys(rows.rowsFor('p1', next) ?? {})).toEqual(['git:b']);
      await defined(calls[index + 1]).answer.resolve([row('b')]);
    }
    // Another project's milestone with the same id never borrows the cache.
    rows.sync({ id: 'p2' }, summary('m1'));
    expect(rows.rowsFor('p2', 'm1')).toBeUndefined();
  });

  it('caches a superseded answer for a rapid switch back, never over a newer answer', async () => {
    const { rows, calls } = harness();
    // Rapid m1 -> m2 -> m1: m1's first read is superseded but still fills the cache.
    rows.sync({ id: 'p1' }, summary('m1'));
    rows.sync({ id: 'p1' }, summary('m2'));
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(rows.state.value).toBeUndefined();
    await defined(calls[2]).answer.resolve([row('fresh')]);
    await Promise.all([
      defined(calls[0]).answer.resolve([row('stale')]),
      defined(calls[1]).answer.resolve([row('two')]),
    ]);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:fresh']);
    // The late stale answer did not replace the newer cached m1 rows; m2's superseded read is cached.
    rows.sync({ id: 'p1' }, summary('m2'));
    expect(Object.keys(rows.rowsFor('p1', 'm2') ?? {})).toEqual(['git:two']);
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:fresh']);
  });

  it('keeps only the most recent milestones and forgets them all on reset', async () => {
    const { rows, calls } = harness();
    const total = MILESTONE_MEMBER_ROWS_CACHE_LIMIT + 1;
    for (let index = 0; index < total; index += 1) {
      rows.sync({ id: 'p1' }, summary(`m${index}`));
      await defined(calls[index]).answer.resolve([row(`r${index}`)]);
    }
    // The oldest fell out; the newest older one is still cached.
    rows.sync({ id: 'p1' }, summary('m0'));
    expect(rows.rowsFor('p1', 'm0')).toBeUndefined();
    rows.sync({ id: 'p1' }, summary('m1'));
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:r1']);
    rows.reset();
    rows.sync({ id: 'p1' }, summary('m2'));
    expect(rows.rowsFor('p1', 'm2')).toBeUndefined();
    expect(rows.settledFor('p1', 'm2')).toBe(false);
  });
});

describe('milestone member rows reload (HS2-9WXBGF)', () => {
  it('rereads the same summary, keeping shown rows until the answer, again after another reload', async () => {
    const { rows, calls } = harness(),
      inspected = summary('m1');
    rows.sync({ id: 'p1' }, inspected);
    await defined(calls[0]).answer.resolve([row('a', 'Old')]);
    for (const [index, title] of [
      [1, 'New'],
      [2, 'Newer'],
    ] as const) {
      rows.reload({ id: 'p1' });
      expect(calls).toHaveLength(index + 1);
      expect(calls[index]?.milestoneId).toBe('m1');
      expect(rows.rowsFor('p1', 'm1')?.['git:a']).toBeDefined();
      await defined(calls[index]).answer.resolve([row('a', title)]);
      expect(rows.rowsFor('p1', 'm1')?.['git:a']?.title).toBe(title);
    }
    // The same summary still loads nothing new after the reloads.
    rows.sync({ id: 'p1' }, inspected);
    expect(calls).toHaveLength(3);
  });

  it('ignores a reload with nothing inspected, before the first answer, or for another project', async () => {
    const { rows, calls } = harness();
    rows.reload({ id: 'p1' });
    rows.sync({ id: 'p1' }, summary('m1'));
    rows.reload({ id: 'p1' });
    expect(calls).toHaveLength(1);
    await defined(calls[0]).answer.resolve([row('a')]);
    rows.reload({ id: 'p2' });
    rows.reload(undefined);
    expect(calls).toHaveLength(1);
    rows.reset();
    rows.reload({ id: 'p1' });
    expect(calls).toHaveLength(1);
  });

  it('keeps shown rows when a reload fails, and a newer summary supersedes a pending reload', async () => {
    const { rows, calls } = harness();
    rows.sync({ id: 'p1' }, summary('m1'));
    await defined(calls[0]).answer.resolve([row('a')]);
    rows.reload({ id: 'p1' });
    await defined(calls[1]).answer.reject(new Error('offline'));
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:a']);
    rows.reload({ id: 'p1' });
    rows.sync({ id: 'p1' }, summary('m1'));
    await Promise.all([
      defined(calls[3]).answer.resolve([row('fresh')]),
      defined(calls[2]).answer.resolve([row('stale')]),
    ]);
    expect(Object.keys(rows.rowsFor('p1', 'm1') ?? {})).toEqual(['git:fresh']);
  });
});

describe('withContextRows (HS2-9WXBGF)', () => {
  const ticket = (slug: string, title = slug, connection = 'git') => ({
    slug,
    qualified_id: `${connection}:${slug}`,
    title,
  });
  it('adds context rows the list has not loaded, after the listed rows', () => {
    expect(withContextRows([ticket('A-1')], [ticket('B-2'), ticket('C-3')]).map((row) => row.slug)).toEqual([
      'A-1',
      'B-2',
      'C-3',
    ]);
  });
  it('keeps the listed row when both are the same ticket', () => {
    expect(withContextRows([ticket('A-1', 'listed')], [ticket('A-1', 'context')])).toEqual([ticket('A-1', 'listed')]);
  });
  it('HS2-0SB96H keeps a context row from another source that shares the slug', () => {
    expect(withContextRows([ticket('A-1', 'listed')], [ticket('A-1', 'other', 'github')])).toEqual([
      ticket('A-1', 'listed'),
      ticket('A-1', 'other', 'github'),
    ]);
  });
  it('answers a copy of the list when there is no context, and the context alone when the list is empty', () => {
    const listed = [ticket('A-1')];
    const known = withContextRows(listed, []);
    expect(known).toEqual(listed);
    expect(known).not.toBe(listed);
    expect(withContextRows([], [ticket('B-2')])).toEqual([ticket('B-2')]);
  });
});
