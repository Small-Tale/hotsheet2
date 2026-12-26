import { Plus, Sparkles } from 'lucide';
import { describe, expect, it } from 'vitest';

import {
  closeAllConfirmation,
  loadMinimizedRecords,
  type MinimizedDialogItem,
  type MinimizedDialogKind,
  minimizedItemAccessibleDescription,
  minimizedItemName,
  minimizedItemsAcrossProjects,
  minimizedItemsForTab,
  minimizedProjectHeadings,
  restoreAllPlan,
  saveMinimizedRecords,
} from './minimized-dialogs';

const item = (id: string, kind: string, minimizedAt: number, draft?: string): MinimizedDialogItem => ({
  id,
  kind,
  label: id,
  shortLabel: id,
  icon: kind === 'new-ticket' ? { icon: Plus, name: 'plus' } : { icon: Sparkles, name: 'sparkles' },
  draft,
  minimizedAt,
});

function fakeKind(kind: string, byTab: Record<string, MinimizedDialogItem[]>): MinimizedDialogKind {
  return {
    kind,
    items: (tab) => byTab[tab] ?? [],
    restore: () => Promise.resolve(true),
    discard: () => undefined,
    dispose: () => undefined,
  };
}

describe('minimized dialog items (HS2-3JR0ZH)', () => {
  it('merges every kind of one tab oldest first, keeping kind order on equal timestamps', () => {
    const readers = fakeKind('ticket-reader', {
        a: [item('r1', 'ticket-reader', 10), item('r2', 'ticket-reader', 30)],
        b: [item('rb', 'ticket-reader', 1)],
      }),
      composer = fakeKind('new-ticket', { a: [item('n', 'new-ticket', 20)] }),
      tie = fakeKind('other', { a: [item('t', 'other', 10)] });
    expect(minimizedItemsForTab([readers, composer, tie], 'a').map((entry) => entry.id)).toEqual([
      'r1',
      't',
      'n',
      'r2',
    ]);
    expect(minimizedItemsForTab([readers, composer], 'b').map((entry) => entry.id)).toEqual(['rb']);
    expect(minimizedItemsForTab([readers, composer], 'missing')).toEqual([]);
    expect(minimizedItemsForTab([], 'a')).toEqual([]);
  });

  it('restores each kind in one batch, the kind with the newest item last so it ends on top', () => {
    expect(
      restoreAllPlan([item('r1', 'ticket-reader', 10), item('n', 'new-ticket', 20), item('r2', 'ticket-reader', 30)]),
    ).toEqual([
      { kind: 'new-ticket', ids: ['n'] },
      { kind: 'ticket-reader', ids: ['r1', 'r2'] },
    ]);
    expect(restoreAllPlan([item('r1', 'ticket-reader', 10), item('n', 'new-ticket', 40)])).toEqual([
      { kind: 'ticket-reader', ids: ['r1'] },
      { kind: 'new-ticket', ids: ['n'] },
    ]);
    expect(restoreAllPlan([])).toEqual([]);
  });

  it('asks before Close All only when an item holds a draft, counting the drafted ones', () => {
    expect(closeAllConfirmation([item('a', 'ticket-reader', 1), item('b', 'new-ticket', 2)])).toBeUndefined();
    expect(closeAllConfirmation([])).toBeUndefined();
    expect(closeAllConfirmation([item('a', 'ticket-reader', 1, 'Unsent note'), item('b', 'new-ticket', 2)])).toEqual({
      title: 'Close 2 minimized tickets?',
      message: 'One of them has unsent text that will be discarded.',
      confirmLabel: 'Close All',
      tone: 'danger',
    });
    expect(
      closeAllConfirmation([
        item('a', 'ticket-reader', 1, 'Unsent note'),
        item('b', 'new-ticket', 2, 'Unsaved ticket'),
        item('c', 'ticket-reader', 3),
      ])?.message,
    ).toBe('2 of them have unsent text that will be discarded.');
    expect(closeAllConfirmation([item('b', 'new-ticket', 2, 'Unsaved ticket')])).toMatchObject({
      title: 'Close the minimized ticket?',
      message: 'It has unsent text that will be discarded.',
    });
  });
});

describe('described minimized items (HS2-E7AR4S)', () => {
  it('names an item by its label, then its description when it has one', () => {
    expect(minimizedItemName({ label: 'HS2-ABC123', description: 'Synthetic title' })).toBe(
      'HS2-ABC123 Synthetic title',
    );
    expect(minimizedItemName({ label: 'New ticket: Synthetic' })).toBe('New ticket: Synthetic');
    expect(minimizedItemName({ label: 'HS2-ABC123', description: '' })).toBe('HS2-ABC123');
  });

  it('announces the description with the draft only when a described item has a draft', () => {
    expect(minimizedItemAccessibleDescription({ description: 'Synthetic title', draft: 'Unsent note' })).toBe(
      'Synthetic title, Unsent note',
    );
    expect(minimizedItemAccessibleDescription({ description: 'Synthetic title' })).toBeUndefined();
    // An undescribed row keeps its badge in its accessible name, as before.
    expect(minimizedItemAccessibleDescription({ draft: 'Unsaved ticket' })).toBeUndefined();
  });
});

describe('minimized record persistence (HS2-3JR0ZH)', () => {
  const parse = (raw: string | null | undefined) => (raw ? (JSON.parse(raw) as number[]) : []);
  const serialize = (list: readonly number[]) => JSON.stringify(list);

  it('round-trips a list and removes the key once the list is empty', () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => values.set(key, value),
      removeItem: (key: string) => values.delete(key),
    };
    saveMinimizedRecords(storage, 'k', [1, 2], serialize);
    expect(loadMinimizedRecords(storage, 'k', parse)).toEqual([1, 2]);
    saveMinimizedRecords(storage, 'k', [], serialize);
    expect(values.has('k')).toBe(false);
    expect(loadMinimizedRecords(storage, 'k', parse)).toEqual([]);
  });

  it('survives unavailable or throwing storage and malformed values', () => {
    const throwing = {
      getItem: () => {
        throw new Error('denied');
      },
      setItem: () => {
        throw new Error('quota');
      },
      removeItem: () => {
        throw new Error('denied');
      },
    };
    expect(loadMinimizedRecords(throwing, 'k', parse)).toEqual([]);
    expect(() => {
      saveMinimizedRecords(throwing, 'k', [1], serialize);
    }).not.toThrow();
    expect(loadMinimizedRecords(undefined, 'k', parse)).toEqual([]);
    expect(loadMinimizedRecords({ getItem: () => '{' }, 'k', parse)).toEqual([]);
  });
});

describe('minimized items across projects (HS2-G5AD9Z)', () => {
  const projects = [
    { id: 'a', label: 'Alpha' },
    { id: 'b', label: 'Beta' },
    { id: 'c', label: 'Gamma' },
  ];
  const appKind = (list: MinimizedDialogItem[]): MinimizedDialogKind => ({
    ...fakeKind('ai-prompt', {}),
    scope: 'app',
    // Every tab lists the same app-scope items.
    items: () => list,
  });
  const prompt = (id: string, minimizedAt: number, projectId?: string): MinimizedDialogItem => ({
    ...item(id, 'ai-prompt', minimizedAt),
    ...(projectId ? { projectId } : {}),
  });

  it('lists nothing while no project has a minimized item', () => {
    expect(minimizedItemsAcrossProjects([fakeKind('ticket-reader', {}), appKind([])], projects)).toEqual([]);
    expect(minimizedItemsAcrossProjects([], [])).toEqual([]);
  });

  it("groups each open project's items in tab order, oldest first, leaving empty projects out", () => {
    const readers = fakeKind('ticket-reader', {
        a: [item('a:r1', 'ticket-reader', 1), item('a:r2', 'ticket-reader', 5)],
        c: [item('c:r1', 'ticket-reader', 2)],
      }),
      composer = fakeKind('new-ticket', { a: [item('a:new', 'new-ticket', 3, 'Unsaved ticket')] });
    const groups = minimizedItemsAcrossProjects([readers, composer], projects);
    expect(groups.map((group) => [group.projectId, group.label, group.items.map((entry) => entry.id)])).toEqual([
      ['a', 'Alpha', ['a:r1', 'a:new', 'a:r2']],
      ['c', 'Gamma', ['c:r1']],
    ]);
    // Tab-scope items carry the project of the tab that holds them, for Restore.
    expect(groups.flatMap((group) => group.items.map((entry) => entry.projectId))).toEqual(['a', 'a', 'a', 'c']);
  });

  it('lists app-scope prompts once, under their own project, and under Other when it is not open', () => {
    const readers = fakeKind('ticket-reader', { b: [item('b:r1', 'ticket-reader', 4)] });
    const prompts = appKind([prompt('q1', 2, 'b'), prompt('p1', 1, 'a'), prompt('machine', 3), prompt('gone', 0, 'z')]);
    const groups = minimizedItemsAcrossProjects([readers, prompts], projects);
    expect(groups.map((group) => [group.label, group.items.map((entry) => entry.id)])).toEqual([
      ['Alpha', ['p1']],
      ['Beta', ['q1', 'b:r1']],
      ['Other', ['gone', 'machine']],
    ]);
    expect(groups.at(-1)?.projectId).toBeUndefined();
  });

  it('drops a closed project: only open projects head a group', () => {
    const readers = fakeKind('ticket-reader', {
      a: [item('a:r1', 'ticket-reader', 1)],
      b: [item('b:r1', 'ticket-reader', 2)],
    });
    expect(minimizedItemsAcrossProjects([readers], projects).map((group) => group.label)).toEqual(['Alpha', 'Beta']);
    expect(minimizedItemsAcrossProjects([readers], [{ id: 'b', label: 'Beta' }]).map((group) => group.label)).toEqual([
      'Beta',
    ]);
  });

  it('heads each project by name, adding its host or path when another open project shares the name', () => {
    expect(
      minimizedProjectHeadings([
        { id: 'a', name: 'Site', root: '/work/site' },
        { id: 'b', name: 'Site', root: '/work/other/site', remoteHost: 'build-host' },
        { id: 'c', name: 'Docs', root: '/work/docs' },
      ]),
    ).toEqual([
      { id: 'a', label: 'Site (/work/site)' },
      { id: 'b', label: 'Site (build-host)' },
      { id: 'c', label: 'Docs' },
    ]);
  });
});
