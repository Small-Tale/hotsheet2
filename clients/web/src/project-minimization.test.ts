import { describe, expect, it } from 'vitest';

import {
  loadMinimizedProjects,
  minimizedProjectDescription,
  minimizeProject,
  partitionMinimizedProjects,
  restoreProject,
  saveMinimizedProjects,
  visibleProjectIds,
} from './project-minimization';
import { defined } from './test-defined';

describe('HS2-4Q9DVS project minimization', () => {
  const order = ['studio', 'docs', 'analytics', 'design'];

  it('keeps the selected workspace when a background tab is minimized', () => {
    const result = minimizeProject(order, [], 'studio', 'analytics');
    expect(result).toEqual({ minimized: ['analytics'] });
    expect(visibleProjectIds(order, result.minimized)).toEqual(['studio', 'docs', 'design']);
  });

  it('chooses the next visible tab, then the previous tab, then no tab', () => {
    expect(minimizeProject(order, ['analytics'], 'docs', 'docs')).toEqual({
      minimized: ['analytics', 'docs'],
      nextSelected: 'design',
    });
    expect(minimizeProject(order, ['analytics', 'design'], 'docs', 'docs')).toEqual({
      minimized: ['analytics', 'design', 'docs'],
      nextSelected: 'studio',
    });
    expect(minimizeProject(order, ['studio', 'analytics', 'design'], 'docs', 'docs')).toEqual({
      minimized: ['studio', 'analytics', 'design', 'docs'],
      nextSelected: undefined,
    });
  });

  it('restores a project in its original order and ignores stale or repeated actions', () => {
    const hidden = ['docs', 'design'];
    expect(minimizeProject(order, hidden, 'studio', 'missing')).toEqual({ minimized: hidden });
    expect(minimizeProject(order, hidden, 'studio', 'docs')).toEqual({ minimized: hidden });
    expect(visibleProjectIds(order, restoreProject(hidden, 'docs'))).toEqual(['studio', 'docs', 'analytics']);
  });

  it('loads only distinct nonblank identities and persists them across reload', () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => {
        values.set(key, value);
      },
    };
    saveMinimizedProjects(storage, ['docs', 'analytics']);
    expect(loadMinimizedProjects(storage)).toEqual(['docs', 'analytics']);
    values.set('hotsheet.layout.minimized-projects.v1', '["docs","docs","",42,"analytics"]');
    expect(loadMinimizedProjects(storage)).toEqual(['docs', 'analytics']);
    values.set('hotsheet.layout.minimized-projects.v1', '{broken');
    expect(loadMinimizedProjects(storage)).toEqual([]);
  });

  it('disambiguates duplicate names with a unique host or path', () => {
    const projects = [
      { id: 'one', name: 'Shared', root: '/one', remoteHost: 'Host A' },
      { id: 'two', name: 'Shared', root: '/two', remoteHost: 'Host B' },
      { id: 'three', name: 'Unique', root: '/three' },
    ];
    expect(minimizedProjectDescription(defined(projects[0]), projects)).toBe('Host A');
    expect(minimizedProjectDescription(defined(projects[2]), projects)).toBeUndefined();
    expect(
      minimizedProjectDescription({ ...defined(projects[1]), remoteHost: 'Host A' }, [
        defined(projects[0]),
        { ...defined(projects[1]), remoteHost: 'Host A' },
      ]),
    ).toBe('/two');
  });
});

describe('HS2-RNW1YT minimized-project grouping', () => {
  const items = [{ id: 'a' }, { id: 'b' }, { id: 'c' }, { id: 'd' }];
  const id = (item: { id: string }) => item.id;

  it('lists open projects first and minimized ones after, each in tab order', () => {
    expect(partitionMinimizedProjects(items, id, ['d', 'b'])).toEqual({
      open: [{ id: 'a' }, { id: 'c' }],
      minimized: [{ id: 'b' }, { id: 'd' }],
    });
  });

  it('keeps every project open when none is minimized, and ignores ids that are not listed', () => {
    expect(partitionMinimizedProjects(items, id, [])).toEqual({ open: items, minimized: [] });
    expect(partitionMinimizedProjects(items, id, ['gone'])).toEqual({ open: items, minimized: [] });
  });

  it('moves a project back when it is restored, and handles every project minimized', () => {
    const all = items.map(id);
    expect(partitionMinimizedProjects(items, id, all)).toEqual({ open: [], minimized: items });
    expect(partitionMinimizedProjects(items, id, restoreProject(all, 'c')).open).toEqual([{ id: 'c' }]);
    expect(partitionMinimizedProjects([], id, all)).toEqual({ open: [], minimized: [] });
  });
});
