import { describe, expect, it } from 'vitest';

import {
  loadProjectTabOrder,
  PENDING_PROJECT_TAB_PREFIX,
  pendingRestoreRoots,
  PROJECT_TAB_ORDER_KEY,
  projectStripOrderKey,
  projectTabRanks,
  reorderProjectStrip,
  saveProjectTabOrder,
} from './project-tab-order';
import { remoteProjectId } from './remote-projects/identity';
import { REMOTE_TAB_RANK_BASE, remotePlaceholderTabId } from './remote-projects/reconnect';

const memory = (initial?: string) => {
  const values = new Map<string, string>(initial === undefined ? [] : [[PROJECT_TAB_ORDER_KEY, initial]]);
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
  };
};

describe('remembered project tab order (HS2-NRBWGF)', () => {
  it('reads nothing, malformed, or non-string entries as an empty or cleaned order', () => {
    expect(loadProjectTabOrder(memory())).toEqual([]);
    expect(loadProjectTabOrder(memory('{bad'))).toEqual([]);
    expect(loadProjectTabOrder(memory('{"a":1}'))).toEqual([]);
    expect(loadProjectTabOrder(memory('["/a", 3, "", "remote:b", "/a"]'))).toEqual(['/a', 'remote:b']);
  });

  it('saves a de-duplicated order and survives a storage that throws', () => {
    const storage = memory();
    saveProjectTabOrder(storage, ['/a', 'remote:b', '/a']);
    expect(loadProjectTabOrder(storage)).toEqual(['/a', 'remote:b']);
    expect(() => {
      saveProjectTabOrder(
        {
          setItem: () => {
            throw new Error('quota');
          },
        },
        ['/a'],
      );
    }).not.toThrow();
  });

  it('ranks a mixed order exactly, and unnamed tabs after it in their old relative order', () => {
    const rank = projectTabRanks(['/local-b', 'remote:x', '/local-a']);
    // A remote tab dragged between two local tabs keeps that place on reload.
    const tabs = [
      { key: '/local-a', fallback: 0 },
      { key: '/local-b', fallback: 1 },
      { key: '/local-new', fallback: 2 },
      { key: 'remote:x', fallback: REMOTE_TAB_RANK_BASE },
      { key: 'remote:new', fallback: REMOTE_TAB_RANK_BASE + 1 },
    ];
    const ordered = [...tabs].sort((left, right) => rank(left.key, left.fallback) - rank(right.key, right.fallback));
    expect(ordered.map((tab) => tab.key)).toEqual(['/local-b', 'remote:x', '/local-a', '/local-new', 'remote:new']);
  });

  it('keeps the old ranks when nothing was saved, so remote tabs still follow local ones', () => {
    const rank = projectTabRanks([]);
    expect(rank('/a', 0)).toBe(0);
    expect(rank('/b', 1)).toBe(1);
    expect(rank('remote:x', REMOTE_TAB_RANK_BASE)).toBe(REMOTE_TAB_RANK_BASE);
  });
});

describe('HS2-YK0PAN pending restore tabs', () => {
  it('drops a remembered root once its project has registered, keeping the others in order', () => {
    expect(pendingRestoreRoots(['/work/alpha', '/work/beta', '/work/gamma'], ['/work/beta'])).toEqual([
      '/work/alpha',
      '/work/gamma',
    ]);
    expect(pendingRestoreRoots(['/work/alpha'], ['/work/alpha'])).toEqual([]);
    expect(pendingRestoreRoots([], ['/work/alpha'])).toEqual([]);
    expect(pendingRestoreRoots(['/work/alpha'], [])).toEqual(['/work/alpha']);
  });
});

describe('HS2-76EZFJ project strip drags over placeholders', () => {
  const remote = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'one'),
    waiting = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAW', 'two'),
    projects = [
      { id: 'alpha', root: '/work/alpha' },
      { id: remote, root: remote },
    ];

  it('keys every kind of strip tab the way the saved order does', () => {
    expect(projectStripOrderKey('alpha', projects)).toBe('/work/alpha');
    expect(projectStripOrderKey(remote, projects)).toBe(remote);
    expect(projectStripOrderKey(remotePlaceholderTabId(waiting), projects)).toBe(waiting);
    expect(projectStripOrderKey(`${PENDING_PROJECT_TAB_PREFIX}/work/beta`, projects)).toBe('/work/beta');
    // A restore failure tab, an unknown id, or an empty prefixed id has no strip key.
    expect(projectStripOrderKey('restore-failure:/work/gone', projects)).toBeUndefined();
    expect(projectStripOrderKey(remotePlaceholderTabId(''), projects)).toBeUndefined();
    expect(projectStripOrderKey(PENDING_PROJECT_TAB_PREFIX, projects)).toBeUndefined();
  });

  it('moves a placeholder, a pending root, or an opened tab across the mixed order', () => {
    const order = ['/work/alpha', waiting, '/work/beta', remote];
    expect(reorderProjectStrip(order, waiting, '/work/alpha', 'before')).toEqual([
      waiting,
      '/work/alpha',
      '/work/beta',
      remote,
    ]);
    expect(reorderProjectStrip(order, waiting, remote, 'after')).toEqual([
      '/work/alpha',
      '/work/beta',
      remote,
      waiting,
    ]);
    expect(reorderProjectStrip(order, '/work/beta', '/work/alpha', 'before')).toEqual([
      '/work/beta',
      '/work/alpha',
      waiting,
      remote,
    ]);
    // An opened tab dropped past a placeholder lands beyond it, not back behind it.
    expect(reorderProjectStrip(order, '/work/alpha', '/work/beta', 'after')).toEqual([
      waiting,
      '/work/beta',
      '/work/alpha',
      remote,
    ]);
  });

  it('reports no move for unknown, identical, or position-preserving drops', () => {
    const order = ['/work/alpha', waiting, remote];
    expect(reorderProjectStrip(order, undefined, waiting, 'before')).toBeUndefined();
    expect(reorderProjectStrip(order, waiting, undefined, 'before')).toBeUndefined();
    expect(reorderProjectStrip(order, waiting, waiting, 'after')).toBeUndefined();
    expect(reorderProjectStrip(order, '/work/gone', waiting, 'after')).toBeUndefined();
    expect(reorderProjectStrip(order, waiting, '/work/alpha', 'after')).toBeUndefined();
    expect(reorderProjectStrip(order, waiting, remote, 'before')).toBeUndefined();
  });

  it('ranks the whole new order so a later reload or registration keeps it', () => {
    const next = reorderProjectStrip(['/work/alpha', waiting, remote], remote, '/work/alpha', 'before')!,
      rank = projectTabRanks(next);
    expect([remote, '/work/alpha', waiting].map((key) => rank(key, 99))).toEqual([0, 1, 2]);
  });
});
