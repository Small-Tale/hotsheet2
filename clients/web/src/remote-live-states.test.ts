import { effect } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { LiveStoreState } from './api';
import { createLiveStateStore } from './live-state';
import { allProjectLiveStates, createRemoteLiveStates, projectLiveStates, projectStoreId } from './remote-live-states';
import { remoteProjectId } from './remote-projects/identity';
import { defined } from './test-defined';
import { trackReactiveRead } from './track-reactive-read';

const BINDING = '01M7S5JGSGWFWB3A2WHJ0P2NTC';
const OTHER_BINDING = '01M7S5JH74D4GDMHHFPTRD300Q';
const REMOTE = remoteProjectId(BINDING, 'hotsheet2-ab12cd');

/** A snapshot with only the fields the store keys on; the shape is covered by live-state.test.ts. */
function snapshot(overrides: Partial<LiveStoreState>): LiveStoreState {
  return { store: 's1', checkouts: ['hotsheet2-ab12cd'], epoch_ms: 1, revision: 1, ...overrides } as LiveStoreState;
}

describe('remote project live states (HS2-4R99XY)', () => {
  it('reads a remote project by the remote checkout id, which the browser id never equals', () => {
    const remote = createRemoteLiveStates();
    remote.storeFor(REMOTE).apply(snapshot({ store: 'remote-store' }));
    // The local store matches `checkouts.includes(projectId)`, so the browser id finds nothing there.
    const local = createLiveStateStore();
    local.apply(snapshot({ store: 'remote-store' }));
    expect(local.forProject(REMOTE)).toEqual([]);
    expect(remote.forProject(REMOTE).map((state) => state.store)).toEqual(['remote-store']);
  });

  it('keeps a remote store apart from a local store with the same store id', () => {
    const local = createLiveStateStore();
    const remote = createRemoteLiveStates();
    local.apply(snapshot({ epoch_ms: 5, revision: 9, state: 'stopped', checkouts: ['demo-ab12'] }));
    remote.storeFor(REMOTE).apply(snapshot({ epoch_ms: 2, revision: 1, state: 'active' }));
    const states = projectLiveStates(local, remote);
    expect(states.forProject('demo-ab12').map((state) => state.state)).toEqual(['stopped']);
    expect(states.forProject(REMOTE).map((state) => state.state)).toEqual(['active']);
  });

  it('keeps two remote projects on different servers apart', () => {
    const remote = createRemoteLiveStates();
    const other = remoteProjectId(OTHER_BINDING, 'hotsheet2-ab12cd');
    remote.storeFor(REMOTE).apply(snapshot({ state: 'active' }));
    remote.storeFor(other).apply(snapshot({ state: 'halted' }));
    expect(remote.forProject(REMOTE).map((state) => state.state)).toEqual(['active']);
    expect(remote.forProject(other).map((state) => state.state)).toEqual(['halted']);
  });

  it('answers only the checkout the remote project names, not the remote server’s other stores', () => {
    const remote = createRemoteLiveStates();
    const store = remote.storeFor(REMOTE);
    store.apply(snapshot({ store: 'mine' }));
    store.apply(snapshot({ store: 'theirs', checkouts: ['other-ff00ff'] }));
    expect(remote.forProject(REMOTE).map((state) => state.store)).toEqual(['mine']);
  });

  it('is empty for a local id, an unopened remote project, and a dropped one', () => {
    const remote = createRemoteLiveStates();
    expect(remote.forProject('demo-ab12')).toEqual([]);
    expect(remote.forProject(REMOTE)).toEqual([]);
    remote.storeFor(REMOTE).apply(snapshot({}));
    remote.drop(REMOTE);
    expect(remote.forProject(REMOTE)).toEqual([]);
    expect(() => {
      remote.drop(REMOTE);
    }).not.toThrow();
  });

  it('HS2-CPKPA2 clears reactive remote readings on disposal and refills independently', () => {
    const remote = createRemoteLiveStates();
    const other = remoteProjectId(OTHER_BINDING, 'hotsheet2-ab12cd');
    const previousFirst = remote.storeFor(REMOTE);
    const previousSecond = remote.storeFor(other);
    previousFirst.apply(snapshot({ revision: 3 }));
    previousSecond.apply(snapshot({ revision: 4 }));

    const seen: Array<{ first: number[]; second: number[] }> = [];
    const stop = effect(() => {
      seen.push({
        first: remote.forProject(REMOTE).map(({ revision }) => revision),
        second: remote.forProject(other).map(({ revision }) => revision),
      });
    });

    try {
      expect(seen).toEqual([{ first: [3], second: [4] }]);
      remote.reset();
      expect(seen.at(-1)).toEqual({ first: [], second: [] });
      const afterReset = seen.length;
      previousFirst.apply(snapshot({ revision: 5 }));
      previousSecond.apply(snapshot({ revision: 6 }));
      expect(seen).toHaveLength(afterReset);

      const first = remote.storeFor(REMOTE);
      const second = remote.storeFor(other);
      expect(first).not.toBe(previousFirst);
      expect(second).not.toBe(previousSecond);
      first.apply(snapshot({ revision: 1 }));
      second.apply(snapshot({ revision: 2 }));
      expect(seen.at(-1)).toEqual({ first: [1], second: [2] });

      const afterReopen = seen.length;
      previousFirst.apply(snapshot({ revision: 7 }));
      previousSecond.apply(snapshot({ revision: 8 }));
      expect(seen).toHaveLength(afterReopen);
      expect(seen.at(-1)).toEqual({ first: [1], second: [2] });
    } finally {
      stop();
    }
  });

  it('re-renders a reader that looked before the stream created the store', () => {
    const remote = createRemoteLiveStates();
    const seen: number[] = [];
    const stop = effect(() => {
      seen.push(remote.forProject(REMOTE).length);
    });
    remote.storeFor(REMOTE).apply(snapshot({}));
    stop();
    expect(seen).toEqual([0, 0, 1]);
  });

  it('reuses one store per remote project', () => {
    const remote = createRemoteLiveStates();
    expect(remote.storeFor(REMOTE)).toBe(remote.storeFor(REMOTE));
  });
});

describe('all open projects, local and remote (HS2-RVQ2J5)', () => {
  const host = (projectId: string) =>
    projectId === REMOTE ? 'build-box' : projectId.startsWith('remote:') ? 'laptop' : undefined;

  it('includes open remote tabs beside local ones, qualified by binding and labelled with the host', () => {
    const local = createLiveStateStore();
    const remote = createRemoteLiveStates();
    local.apply(snapshot({ store: 's1', name: 'Demo', checkouts: ['demo-ab12'] }));
    remote.storeFor(REMOTE).apply(snapshot({ store: 's1', name: 'Demo', state: 'stalled' }));
    const states = allProjectLiveStates(local, remote, host).forProjects(['demo-ab12', REMOTE]);
    expect(states.map((state) => [state.store, state.name, state.checkouts])).toEqual([
      ['s1', 'Demo', ['demo-ab12']],
      [`remote:${BINDING}:s1`, 'build-box · Demo', [REMOTE]],
    ]);
    expect(states[1]?.state).toBe('stalled');
  });

  it('keeps equal store ids on two machines apart and leaves out closed tabs', () => {
    const local = createLiveStateStore();
    const remote = createRemoteLiveStates();
    const other = remoteProjectId(OTHER_BINDING, 'hotsheet2-ab12cd');
    remote.storeFor(REMOTE).apply(snapshot({ name: 'Demo' }));
    remote.storeFor(other).apply(snapshot({ name: 'Demo' }));
    const all = allProjectLiveStates(local, remote, host);
    expect(all.forProjects([REMOTE, other]).map((state) => state.name)).toEqual(['build-box · Demo', 'laptop · Demo']);
    expect(all.forProjects([other]).map((state) => state.store)).toEqual([`remote:${OTHER_BINDING}:s1`]);
    expect(all.forProjects([])).toEqual([]);
  });

  it('lists a store two remote tabs on one server share once, naming both tabs', () => {
    const remote = createRemoteLiveStates();
    const sibling = remoteProjectId(BINDING, 'hotsheet2-ef34gh');
    remote.storeFor(REMOTE).apply(snapshot({ checkouts: ['hotsheet2-ab12cd', 'hotsheet2-ef34gh'] }));
    remote.storeFor(sibling).apply(snapshot({ checkouts: ['hotsheet2-ab12cd', 'hotsheet2-ef34gh'] }));
    const states = allProjectLiveStates(createLiveStateStore(), remote, host).forProjects([REMOTE, sibling]);
    expect(states.map((state) => state.checkouts)).toEqual([[REMOTE, sibling]]);
  });

  it('keeps the name when the host is unknown', () => {
    const remote = createRemoteLiveStates();
    remote.storeFor(REMOTE).apply(snapshot({ name: 'Demo' }));
    expect(allProjectLiveStates(createLiveStateStore(), remote, () => undefined).forProjects([REMOTE])[0]?.name).toBe(
      'Demo',
    );
  });

  it('notifies on local and remote snapshots, a new remote tab, and a dropped one', () => {
    const local = createLiveStateStore();
    const remote = createRemoteLiveStates();
    const all = allProjectLiveStates(local, remote, host);
    let runs = 0;
    const dispose = effect(() => {
      trackReactiveRead(all.states.value);
      runs += 1;
    });
    local.apply(snapshot({ checkouts: ['demo-ab12'] }));
    expect(runs).toBe(2);
    remote.storeFor(REMOTE);
    expect(runs).toBe(3);
    remote.storeFor(REMOTE).apply(snapshot({}));
    expect(runs).toBe(4);
    remote.drop(REMOTE);
    expect(runs).toBe(5);
    expect(all.forProjects([REMOTE])).toEqual([]);
    dispose();
  });
});

describe('the store id each server knows (HS2-C5XSRH)', () => {
  it('keeps a local id, unqualifies a remote store for its own binding, and refuses another binding', () => {
    const remote = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'demo-ab12cd');
    expect(projectStoreId('demo-ab12', 'stw')).toBe('stw');
    expect(projectStoreId(remote, 'remote:01M7S5JGSGWFWB3A2WHJ0P2NTC:stw')).toBe('stw');
    expect(projectStoreId(remote, 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:stw')).toBeUndefined();
    expect(projectStoreId(remote, 'stw')).toBeUndefined();
    expect(projectStoreId(remote, 'remote:01M7S5JGSGWFWB3A2WHJ0P2NTC:')).toBeUndefined();
  });

  it('round-trips every store key all open projects show', () => {
    const local = createLiveStateStore(),
      remote = createRemoteLiveStates(),
      remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'demo-ab12cd');
    remote.storeFor(remoteId).apply(snapshot({ store: 'native-store', checkouts: ['demo-ab12cd'] }));
    const [state] = allProjectLiveStates(local, remote, () => 'build-box').forProjects([remoteId]);
    expect(state?.store).not.toBe('native-store');
    expect(projectStoreId(remoteId, defined(state).store)).toBe('native-store');
  });
});
