import { describe, expect, it } from 'vitest';

import {
  DRAFT_FILE_SWEEP_DELAY_MS,
  DRAFT_HOLDER_SCHEMA,
  type DraftCollectionInput,
  draftReferenceCensus,
  draftReferenceCensusOf,
  parseDraftFileKey,
  parseDraftHolder,
  parseDraftMark,
  planDraftFileCollection,
  PROJECT_SESSION_PREFIX,
  sessionDraftReferences,
} from './draft-file-collection';

// Synthetic sessions and keys only; no customer content (HS2-9J99CX).
const DAY = DRAFT_FILE_SWEEP_DELAY_MS;
function memoryStorage(entries: Record<string, string>): Pick<Storage, 'length' | 'key' | 'getItem'> {
  const keys = Object.keys(entries);
  return {
    get length() {
      return keys.length;
    },
    key: (index) => keys[index] ?? null,
    getItem: (key) => entries[key] ?? null,
  };
}
const session = (composer: unknown[] = [], notWorking?: unknown[]) =>
  JSON.stringify({
    selectedView: 'all',
    composer: { open: true, title: '', attachments: composer },
    ...(notWorking ? { notWorking: { ticketId: 't', note: '', attachments: notWorking } } : {}),
  });
const holder = (id: string, keys: string[], proof: 'web-lock' | 'none' = 'web-lock') => ({
  key: id,
  value: { schema: DRAFT_HOLDER_SCHEMA, version: 1, id, proof, keys },
});
const mark = (key: string, since: number) => ({ key, value: { version: 1, since } });
function input(overrides: Partial<DraftCollectionInput> = {}): DraftCollectionInput {
  return {
    fileKeys: [],
    holders: [],
    marks: [],
    holdersBeforeQuery: new Set(),
    liveHolders: new Set(),
    census: { ok: true, ids: new Set() },
    now: 10 * DAY,
    ...overrides,
  };
}
function plan(overrides: Partial<DraftCollectionInput> = {}) {
  const result = planDraftFileCollection(input(overrides));
  if (!result.ok) throw new Error(result.reason);
  return result;
}
/** Apply a plan to an in-memory store, as one engine transaction would. */
function apply(
  state: { files: Set<string>; marks: Map<string, unknown>; holders: Map<string, unknown> },
  result: ReturnType<typeof plan>,
) {
  for (const key of result.deleteFiles) state.files.delete(key);
  for (const key of result.deleteMarks) state.marks.delete(key);
  for (const item of result.putMarks) state.marks.set(item.key, item.value);
  for (const id of result.deleteHolders) state.holders.delete(id);
}

describe('draft file keys and records (HS2-9J99CX)', () => {
  it('collects only composer and reopen keys, keeping the attachment id last', () => {
    expect(parseDraftFileKey('composer:project-a1:file-1')).toEqual({
      kind: 'composer',
      project: 'project-a1',
      id: 'file-1',
    });
    expect(parseDraftFileKey('not-working:p:q:file-2')).toEqual({ kind: 'not-working', project: 'p:q', id: 'file-2' });
    for (const key of ['composer:file-1', 'note:p:file', 'composer::', 7, ['composer', 'p', 'f'], 'composer:p:'])
      expect(parseDraftFileKey(key)).toBeUndefined();
  });

  it('accepts only current-version owner records and well-formed marks', () => {
    expect(parseDraftHolder(holder('a', ['composer:p:f']).value)).toEqual(holder('a', ['composer:p:f']).value);
    expect(parseDraftHolder(holder('a', [], 'none').value)?.proof).toBe('none');
    for (const value of [
      null,
      { ...holder('a', []).value, version: 2 },
      { ...holder('a', []).value, schema: 'other' },
      { ...holder('a', []).value, id: '' },
      { ...holder('a', []).value, proof: 'timeout' },
      { ...holder('a', []).value, keys: 'composer:p:f' },
      { ...holder('a', []).value, keys: [1] },
    ])
      expect(parseDraftHolder(value)).toBeUndefined();
    expect(parseDraftMark({ version: 1, since: 5 })).toEqual({ version: 1, since: 5 });
    for (const value of [{ version: 2, since: 5 }, { version: 1, since: Number.NaN }, { version: 1 }, 'x'])
      expect(parseDraftMark(value)).toBeUndefined();
  });
});

describe('strict saved-session census (HS2-9J99CX)', () => {
  it('reads every project session and both draft kinds', () => {
    const census = draftReferenceCensus(
      memoryStorage({
        [`${PROJECT_SESSION_PREFIX}p1`]: session([{ id: 'a', name: 'a.txt' }], [{ id: 'b', name: 'b.txt' }]),
        [`${PROJECT_SESSION_PREFIX}p2`]: session([{ id: 'c', name: '' }]),
        'hotsheet.workspace.active-project-root.v1': '/synthetic',
        unrelated: 'not json',
      }),
    );
    expect(census).toEqual({ ok: true, ids: new Set(['a', 'b', 'c']) });
  });

  it('treats an empty origin and sessions saved before staged files as no references', () => {
    expect(draftReferenceCensus(memoryStorage({}))).toEqual({ ok: true, ids: new Set() });
    expect(sessionDraftReferences(JSON.stringify({ composer: { title: 'older session' }, notWorking: null }))).toEqual(
      [],
    );
  });

  it.each([
    ['invalid JSON', '{', 'not valid JSON'],
    ['no composer', JSON.stringify({ selectedView: 'all' }), 'no composer'],
    ['composer not an object', JSON.stringify({ composer: [] }), 'no composer'],
    ['attachments not a list', JSON.stringify({ composer: { attachments: {} } }), 'not a list'],
    ['reference without a name', session([{ id: 'a' }]), 'malformed attachment'],
    ['reference with an empty id', session([{ id: '', name: 'x' }]), 'malformed attachment'],
    ['reference not an object', session(['a']), 'malformed attachment'],
    ['malformed reopen draft', JSON.stringify({ composer: { attachments: [] }, notWorking: 'x' }), 'reopen draft'],
    ['partial reopen reference', session([], [{ name: 'b.txt' }]), 'malformed attachment'],
  ])('fails closed on %s', (_name, text, reason) => {
    const census = draftReferenceCensus(memoryStorage({ [`${PROJECT_SESSION_PREFIX}p`]: text }));
    expect(census.ok).toBe(false);
    expect(census.ok ? '' : census.reason).toContain(reason);
  });

  it('fails closed on an unknown session version, unreadable storage, and a list changing mid-read', () => {
    expect(draftReferenceCensus(memoryStorage({ 'hotsheet.workspace.project-session.v2.p': session() }))).toEqual({
      ok: false,
      reason: 'a project session has an unknown version',
    });
    const throwing = {
      length: 1,
      key: () => PROJECT_SESSION_PREFIX + 'p',
      getItem: () => {
        throw new Error('blocked');
      },
    };
    expect(draftReferenceCensus(throwing).ok).toBe(false);
    expect(draftReferenceCensus({ length: 1, key: () => null, getItem: () => null }).ok).toBe(false);
    expect(draftReferenceCensus({ length: 1, key: () => PROJECT_SESSION_PREFIX + 'p', getItem: () => null }).ok).toBe(
      false,
    );
  });
});

describe('collection lifecycle matrix (HS2-9J99CX)', () => {
  const key = 'composer:p:f1';

  it('keeps a record a saved session references, under any project or kind', () => {
    const result = plan({
      fileKeys: [key, 'not-working:other:f1'],
      marks: [mark(key, 0)],
      census: { ok: true, ids: new Set(['f1']) },
    });
    expect(result.deleteFiles).toEqual([]);
    expect(result.putMarks).toEqual([]);
    expect(result.referenced).toEqual([key, 'not-working:other:f1']);
    // A record referenced again loses its old mark, so the wait restarts if it is dropped later.
    expect(result.deleteMarks).toEqual([key]);
  });

  it('marks an unreferenced record first and deletes it only after a later proof past the delay', () => {
    const first = plan({ fileKeys: [key], now: 100 });
    expect(first.deleteFiles).toEqual([]);
    expect(first.putMarks).toEqual([{ key, value: { version: 1, since: 100 } }]);
    const early = plan({ fileKeys: [key], marks: [mark(key, 100)], now: 100 + DAY - 1 });
    expect(early.deleteFiles).toEqual([]);
    expect(early.putMarks).toEqual([]);
    const due = plan({ fileKeys: [key], marks: [mark(key, 100)], now: 100 + DAY });
    expect(due.deleteFiles).toEqual([key]);
    expect(due.deleteMarks).toEqual([key]);
  });

  it('never deletes on the delay alone: a reference at deletion time wins over an old mark', () => {
    const live = plan({
      fileKeys: [key],
      marks: [mark(key, 0)],
      holders: [holder('tab-a', [key])],
      holdersBeforeQuery: new Set(['tab-a']),
      liveHolders: new Set(['tab-a']),
    });
    expect(live.deleteFiles).toEqual([]);
    expect(live.deleteMarks).toEqual([key]);
  });

  it('keeps a key staged in flight by a live tab even with no saved session', () => {
    const staging = plan({
      fileKeys: [key],
      holders: [holder('tab-a', [key])],
      holdersBeforeQuery: new Set(['tab-a']),
      liveHolders: new Set(['tab-a']),
      now: 50 * DAY,
    });
    expect(staging.deleteFiles).toEqual([]);
    expect(staging.putMarks).toEqual([]);
  });

  it('treats an owner that registered after the lock query as live (concurrent tab)', () => {
    const result = plan({
      fileKeys: [key],
      marks: [mark(key, 0)],
      holders: [holder('tab-new', [key])],
      holdersBeforeQuery: new Set(),
      liveHolders: new Set(),
    });
    expect(result.deleteFiles).toEqual([]);
    expect(result.deleteHolders).toEqual([]);
  });

  it('keeps a pending-lock owner and a lockless owner live forever', () => {
    const result = plan({
      fileKeys: [key, 'composer:p:f2'],
      marks: [mark(key, 0), mark('composer:p:f2', 0)],
      holders: [holder('pending', [key]), holder('lockless', ['composer:p:f2'], 'none')],
      holdersBeforeQuery: new Set(['pending', 'lockless']),
      liveHolders: new Set(['pending']),
    });
    expect(result.deleteFiles).toEqual([]);
    expect(result.deleteHolders).toEqual([]);
  });

  it('recovers a crashed tab: its released owner is removed and its keys start the wait', () => {
    const result = plan({
      fileKeys: [key],
      holders: [holder('crashed', [key])],
      holdersBeforeQuery: new Set(['crashed']),
      liveHolders: new Set(),
      now: 7,
    });
    expect(result.deleteHolders).toEqual(['crashed']);
    expect(result.deleteFiles).toEqual([]);
    expect(result.putMarks).toEqual([{ key, value: { version: 1, since: 7 } }]);
  });

  it('restarts the wait for a malformed mark or one from the future (clock moved back)', () => {
    for (const value of [{ version: 1, since: 20 * DAY }, { version: 9 }, null])
      expect(plan({ fileKeys: [key], marks: [{ key, value }], now: 10 * DAY }).putMarks).toEqual([
        { key, value: { version: 1, since: 10 * DAY } },
      ]);
  });

  it('keeps unknown keys and drops marks whose record is gone', () => {
    const result = plan({
      fileKeys: ['legacy-shape', 42, key],
      marks: [mark('composer:p:gone', 0), mark(key, 10 * DAY)],
    });
    expect(result.unknown).toEqual(['legacy-shape', '42']);
    expect(result.deleteFiles).toEqual([]);
    expect(result.deleteMarks).toEqual(['composer:p:gone']);
  });

  it.each([
    ['a failed census', { census: { ok: false as const, reason: 'a project session is not valid JSON' } }],
    ['a malformed owner', { holders: [{ key: 'a', value: { schema: DRAFT_HOLDER_SCHEMA, version: 1 } }] }],
    ['an unknown owner version', { holders: [{ key: 'a', value: { ...holder('a', []).value, version: 2 } }] }],
    ['an owner stored under another id', { holders: [{ key: 'b', value: holder('a', []).value }] }],
    ['a mark with a non-string key', { marks: [{ key: 3, value: { version: 1, since: 0 } }] }],
    ['an unavailable clock', { now: Number.NaN }],
  ])('aborts and deletes nothing on %s', (_name, overrides) => {
    const result = planDraftFileCollection(input({ fileKeys: [key], marks: [mark(key, 0)], ...overrides }));
    expect(result.ok).toBe(false);
  });

  it('is idempotent over repeated collections and handles empty-then-refill', () => {
    const state = { files: new Set<string>(), marks: new Map<string, unknown>(), holders: new Map<string, unknown>() };
    const run = (now: number, live: string[] = []) => {
      const result = plan({
        fileKeys: [...state.files],
        marks: [...state.marks].map(([k, value]) => ({ key: k, value })),
        holders: [...state.holders].map(([k, value]) => ({ key: k, value })),
        holdersBeforeQuery: new Set(state.holders.keys()),
        liveHolders: new Set(live),
        now,
      });
      apply(state, result);
      return result;
    };
    // Empty origin: nothing to do, repeatedly.
    expect(run(0).deleteFiles).toEqual([]);
    expect(run(1).putMarks).toEqual([]);
    // Refill: a live tab stages two files, then drops one reference by closing.
    state.files.add(key).add('composer:p:f2');
    state.holders.set('tab-a', holder('tab-a', [key, 'composer:p:f2']).value);
    expect(run(2, ['tab-a']).putMarks).toEqual([]);
    expect(run(3, ['tab-a']).putMarks).toEqual([]);
    // The tab closes: its owner goes, both files are marked, repeating before the delay is a no-op.
    expect(run(4).deleteHolders).toEqual(['tab-a']);
    expect(state.marks.size).toBe(2);
    expect(run(5).putMarks).toEqual([]);
    expect(run(4 + DAY - 1).deleteFiles).toEqual([]);
    expect(run(4 + DAY).deleteFiles.sort()).toEqual([key, 'composer:p:f2']);
    expect(state.files.size).toBe(0);
    expect(state.marks.size).toBe(0);
    // Collecting the emptied store again changes nothing.
    const again = run(5 + DAY);
    expect([again.deleteFiles, again.putMarks, again.deleteMarks, again.deleteHolders]).toEqual([[], [], [], []]);
  });
});

describe('process owners and preference census (HS2-K17CD0)', () => {
  const owner = (id: string, keys: string[], pids: unknown = [10, 11]) => ({
    key: id,
    value: { schema: DRAFT_HOLDER_SCHEMA, version: 1, id, proof: 'process', pids, keys },
  });
  const key = 'composer:p:f';

  it('accepts process owners only with usable pids, and pids only on process owners', () => {
    expect(parseDraftHolder(owner('b', [key]).value)?.pids).toEqual([10, 11]);
    for (const pids of [null, [], [0], [-1], [1.5], ['10'], 'x'])
      expect(parseDraftHolder(owner('b', [key], pids).value)).toBeUndefined();
    expect(parseDraftHolder({ ...owner('b', [key]).value, pids: undefined })).toBeUndefined();
    expect(parseDraftHolder({ ...holder('a', []).value, pids: [1] })).toBeUndefined();
  });

  it('proves a bridge owner gone only by its own proof and aborts on another engine owner', () => {
    const base = { fileKeys: [key], holderProof: 'process' as const, holdersBeforeQuery: new Set(['b']) };
    expect(plan({ ...base, holders: [owner('b', [key])], liveHolders: new Set(['b']) }).referenced).toEqual([key]);
    const gone = plan({ ...base, holders: [owner('b', [key])] });
    expect([gone.deleteHolders, gone.putMarks.map((item) => item.key)]).toEqual([['b'], [key]]);
    // A browser owner in a desktop index (or the reverse) is not understood: never collect.
    expect(planDraftFileCollection(input({ ...base, holders: [holder('b', [key])] }))).toEqual({
      ok: false,
      reason: 'an owner record is malformed or of an unknown version',
    });
    expect(planDraftFileCollection(input({ fileKeys: [key], holders: [owner('b', [key])] })).ok).toBe(false);
    // A proofless owner stays live under either engine.
    expect(plan({ ...base, holders: [holder('b', [key], 'none')] }).referenced).toEqual([key]);
  });

  it('builds the census from saved preference entries, tombstones included', () => {
    expect(
      draftReferenceCensusOf([
        { key: `${PROJECT_SESSION_PREFIX}a`, value: session([{ id: 'one', name: 'x' }]) },
        { key: `${PROJECT_SESSION_PREFIX}b`, value: null },
        { key: 'hotsheet.layout', value: 'not json' },
      ]),
    ).toEqual({ ok: true, ids: new Set(['one']) });
    expect(draftReferenceCensusOf([{ key: 'hotsheet.workspace.project-session.v2.a', value: null }])).toEqual({
      ok: false,
      reason: 'a project session has an unknown version',
    });
    expect(draftReferenceCensusOf([{ key: `${PROJECT_SESSION_PREFIX}a`, value: '{' }]).ok).toBe(false);
  });
});
