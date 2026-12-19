import { expect, it } from 'vitest';

import type { TerminalDashboardGroup } from './components/terminal-dashboard';
import { sameTerminalDashboardSnapshot, TerminalSnapshotRefresh } from './terminal-snapshot-refresh';
import { defined } from './test-defined';

const group = (projectId: string, id: string): TerminalDashboardGroup => ({
  projectId,
  projectName: projectId,
  sessions: [{ id, projectId, projectName: projectId, alive: true, busy: false, scrollback: '' }],
});

it('merges independent project resyncs and retains failed snapshots without resolving halts', () => {
  const refresh = new TerminalSnapshotRefresh(),
    a = refresh.begin('a'),
    b = refresh.begin('b'),
    before = [group('a', 'old'), group('b', 'old')],
    updated = refresh.merge(before, [{ projectId: 'b', version: b, group: group('b', 'new') }], ['a', 'b']);
  expect(updated.map((g) => defined(g.sessions[0]).id)).toEqual(['old', 'new']);
  expect(refresh.merge(updated, [{ projectId: 'a', version: a }], ['a', 'b'])).toEqual(updated);
  expect(
    refresh
      .merge(updated, [{ projectId: 'a', version: a, group: group('a', 'new') }], ['a', 'b'])
      .map((g) => defined(g.sessions[0]).id),
  ).toEqual(['new', 'new']);
});

it('rejects stale same-project snapshots, accepts authoritative empty state and discards closed projects', () => {
  const refresh = new TerminalSnapshotRefresh(),
    stale = refresh.begin('a'),
    latest = refresh.begin('a'),
    updated = refresh.merge(
      [group('a', 'old')],
      [{ projectId: 'a', version: latest, group: { ...group('a', 'new'), sessions: [] } }],
      ['a'],
    );
  expect(updated[0]?.sessions).toEqual([]);
  expect(refresh.merge(updated, [{ projectId: 'a', version: stale, group: group('a', 'stale') }], ['a'])).toEqual(
    updated,
  );
  expect(refresh.merge(updated, [{ projectId: 'a', version: latest, group: group('a', 'new') }], [])).toEqual([]);
});

it('HS2-FCNE7D tracks in-flight snapshots per project until each request settles', () => {
  const refresh = new TerminalSnapshotRefresh();
  expect(refresh.inFlight('a')).toBe(false);
  const first = refresh.begin('a'),
    second = refresh.begin('a'),
    other = refresh.begin('b');
  expect(refresh.inFlight('a')).toBe(true);
  refresh.settle('a', second);
  expect(refresh.inFlight('a')).toBe(true);
  refresh.settle('a', first);
  expect(refresh.inFlight('a')).toBe(false);
  expect(refresh.inFlight('b')).toBe(true);
  // Settling twice, or a version never begun, changes nothing.
  refresh.settle('b', other);
  refresh.settle('b', other);
  refresh.settle('c', 1);
  expect(refresh.inFlight('b')).toBe(false);
  expect(refresh.inFlight('c')).toBe(false);
  // Empty, then refilled.
  refresh.begin('a');
  expect(refresh.inFlight('a')).toBe(true);
});

it('publishes only changed terminal snapshots across empty, refill, and connection transitions', () => {
  const empty = { ...group('a', 'session'), sessions: [] },
    session = group('a', 'session');
  expect(sameTerminalDashboardSnapshot([empty], [{ ...empty, sessions: [] }])).toBe(true);
  expect(sameTerminalDashboardSnapshot([empty], [session])).toBe(false);
  expect(sameTerminalDashboardSnapshot([session], [structuredClone(session)])).toBe(true);
  expect(
    sameTerminalDashboardSnapshot(
      [session],
      [{ ...session, sessions: [{ ...defined(session.sessions[0]), scrollback: 'new' }] }],
    ),
  ).toBe(false);
  expect(
    sameTerminalDashboardSnapshot(
      [session],
      [{ ...session, sessions: [{ ...defined(session.sessions[0]), aiConnection: 'connected' }] }],
    ),
  ).toBe(false);
  expect(sameTerminalDashboardSnapshot([session], [empty])).toBe(false);
  expect(sameTerminalDashboardSnapshot([session], [])).toBe(false);
});
