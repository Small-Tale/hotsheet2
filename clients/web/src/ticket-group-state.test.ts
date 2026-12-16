import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  collapsedTicketGroupKeys,
  collapsedTicketGroups,
  projectGroupRegistrySync,
  projectTicketGroupName,
  projectTicketGroups,
  readCollapsedTicketGroups,
  resetTicketGroupState,
  resetTicketGroupSurfaces,
  TICKET_GROUP_BUSY_REASON,
  ticketGroupBusyReason,
  ticketGroupCollapsed,
  ticketGroupDialog,
  ticketGroupDropTarget,
  ticketGroupMatchesSearch,
  ticketGroupMergeDialog,
  ticketGroupOperation,
  ticketGroupSearchNames,
  ticketGroupSettingsByProject,
  toggleTicketGroupCollapsed,
} from './ticket-group-state';

const summary = (id: string, name: string, flags: { legacy?: boolean; duplicate?: boolean } = {}) => ({
  id,
  name,
  count: 1,
  named: true,
  legacy: flags.legacy ?? false,
  duplicate: flags.duplicate ?? false,
});

function memoryStorage(initial?: string) {
  const values = new Map<string, string>(initial === undefined ? [] : [['hotsheet.ticket-groups.collapsed', initial]]);
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
    values,
  };
}

describe('ticket group collapse preference (HS2-WZ3JGZ)', () => {
  beforeEach(() => {
    collapsedTicketGroups.value = new Set();
  });

  it('toggles per project, view, and group key, and persists each change', () => {
    const storage = memoryStorage();
    expect(ticketGroupCollapsed('p', 'all', 'Board')).toBe(false);
    toggleTicketGroupCollapsed('p', 'all', 'Board', storage);
    expect(ticketGroupCollapsed('p', 'all', ' board ')).toBe(true);
    expect(ticketGroupCollapsed('p', 'backlog', 'Board')).toBe(false);
    expect(ticketGroupCollapsed('q', 'all', 'Board')).toBe(false);
    expect(readCollapsedTicketGroups(storage)).toEqual(collapsedTicketGroups.value);
    // Repeated, interleaved toggles: collapse a second group, expand the first, collapse it again.
    toggleTicketGroupCollapsed('p', 'all', 'Search', storage);
    toggleTicketGroupCollapsed('p', 'all', 'BOARD', storage);
    expect(collapsedTicketGroupKeys('p', 'all', ['Board', 'Search', 'Other'])).toEqual(['search']);
    toggleTicketGroupCollapsed('p', 'all', 'Board', storage);
    expect(collapsedTicketGroupKeys('p', 'all', ['Board', 'Search'])).toEqual(['board', 'search']);
    expect(readCollapsedTicketGroups(storage).size).toBe(2);
    toggleTicketGroupCollapsed('p', 'all', 'Board', storage);
    toggleTicketGroupCollapsed('p', 'all', 'Search', storage);
    expect(readCollapsedTicketGroups(storage).size).toBe(0);
  });

  it('reads missing, malformed, and mixed stored values as a clean set', () => {
    expect(readCollapsedTicketGroups(undefined).size).toBe(0);
    expect(readCollapsedTicketGroups(memoryStorage()).size).toBe(0);
    expect(readCollapsedTicketGroups(memoryStorage('{not json')).size).toBe(0);
    expect(readCollapsedTicketGroups(memoryStorage('{"a":1}')).size).toBe(0);
    expect([...readCollapsedTicketGroups(memoryStorage('["a",1,null,"b"]'))]).toEqual(['a', 'b']);
    expect(
      readCollapsedTicketGroups({
        getItem: () => {
          throw new Error('blocked');
        },
      }).size,
    ).toBe(0);
  });

  it('keeps the choice for this page when storage refuses the write', () => {
    toggleTicketGroupCollapsed('p', 'all', 'Board', {
      setItem: () => {
        throw new Error('quota');
      },
    });
    expect(ticketGroupCollapsed('p', 'all', 'Board')).toBe(true);
    toggleTicketGroupCollapsed('p', 'all', 'Board', undefined);
    expect(ticketGroupCollapsed('p', 'all', 'Board')).toBe(false);
  });

  it('clears transient surfaces without touching preferences or reported groups', () => {
    toggleTicketGroupCollapsed('p', 'all', 'Board', undefined);
    projectTicketGroups.value = { p: [summary('Board', 'Board', { legacy: true })] };
    ticketGroupDropTarget.value = { scope: 'list', key: 'board' };
    ticketGroupDialog.value = { mode: 'new', name: '', groups: [], session: 1, projectId: 'p', keys: ['HS2-A'] };
    resetTicketGroupSurfaces();
    expect(ticketGroupDropTarget.value).toBeUndefined();
    expect(ticketGroupDialog.value).toBeUndefined();
    expect(ticketGroupCollapsed('p', 'all', 'Board')).toBe(true);
    expect(projectTicketGroups.value).toEqual({ p: [summary('Board', 'Board', { legacy: true })] });
    projectTicketGroups.value = {};
  });
});

describe('ticket group registry names (HS2-9KZSD4)', () => {
  const SPRINT = '7K3M9P2QXA',
    OTHER = '8B4N0R3SYB';
  beforeEach(() => {
    projectTicketGroups.value = {
      p: [summary(SPRINT, 'Sprint One'), summary('Board', 'Board', { legacy: true })],
      q: [summary(OTHER, 'sprint one')],
    };
  });

  it('names a project’s groups from its summaries, with fallbacks', () => {
    expect(projectTicketGroupName('p', SPRINT)).toBe('Sprint One');
    expect(projectTicketGroupName('p', OTHER)).toBe(`Group ${OTHER}`);
    expect(projectTicketGroupName('p', 'board')).toBe('Board');
    expect(projectTicketGroupName(undefined, SPRINT)).toBe(`Group ${SPRINT}`);
  });

  it('matches group: search terms by display name or by id', () => {
    expect(ticketGroupMatchesSearch(SPRINT, 'sprint  ONE')).toBe(true);
    expect(ticketGroupMatchesSearch(SPRINT, SPRINT)).toBe(true);
    expect(ticketGroupMatchesSearch(SPRINT, 'Sprint')).toBe(false);
    expect(ticketGroupMatchesSearch('Board', 'board')).toBe(true);
    expect(ticketGroupMatchesSearch(undefined, 'Board')).toBe(false);
    expect(ticketGroupMatchesSearch('9C5P1T4VZC', 'Group 9C5P1T4VZC')).toBe(true);
  });

  it('completes the distinct display names of loaded groups', () => {
    expect(ticketGroupSearchNames([{ group: SPRINT }, { group: OTHER }, { group: 'Board' }, {}])).toEqual([
      'Board',
      'Sprint One',
    ]);
  });
});

describe('ticketGroupBusyReason (HS2-1S8MTK)', () => {
  it('makes every project wait while any project’s group change runs', () => {
    const operation = { projectId: 'alpha', projectName: 'Alpha', title: 'Merging A into B' };
    expect(ticketGroupBusyReason(undefined, 'alpha')).toBeUndefined();
    expect(ticketGroupBusyReason(operation, 'alpha')).toBe(TICKET_GROUP_BUSY_REASON);
    expect(ticketGroupBusyReason(operation, 'beta')).toBe('Wait for the group change in Alpha to finish.');
    expect(ticketGroupBusyReason({ projectId: 'alpha', title: 'Deleting x' }, 'beta')).toBe(
      'Wait for the group change in another project to finish.',
    );
  });
});

describe('resetTicketGroupState (HS2-K40115)', () => {
  it('returns every group signal to its import state, rereading collapse preferences', () => {
    const stored = new Map<string, string>();
    vi.stubGlobal('localStorage', { getItem: (key: string) => stored.get(key) ?? null });
    try {
      stored.set('hotsheet.ticket-groups.collapsed', JSON.stringify(['p\u0000all\u0000g']));
      collapsedTicketGroups.value = new Set(['other']);
      ticketGroupDropTarget.value = { projectId: 'p', group: 'g' } as unknown as typeof ticketGroupDropTarget.value;
      ticketGroupDialog.value = { projectId: 'p' } as unknown as typeof ticketGroupDialog.value;
      projectTicketGroups.value = { p: [] };
      projectGroupRegistrySync.value = { p: {} } as unknown as typeof projectGroupRegistrySync.value;
      ticketGroupSettingsByProject.value = { p: {} };
      ticketGroupMergeDialog.value = { busy: true } as unknown as typeof ticketGroupMergeDialog.value;
      ticketGroupOperation.value = { projectId: 'p', groupIds: [] } as unknown as typeof ticketGroupOperation.value;

      resetTicketGroupState();

      expect([...collapsedTicketGroups.value]).toEqual(['p\u0000all\u0000g']);
      expect(ticketGroupDropTarget.value).toBeUndefined();
      expect(ticketGroupDialog.value).toBeUndefined();
      expect(projectTicketGroups.value).toEqual({});
      expect(projectGroupRegistrySync.value).toEqual({});
      expect(ticketGroupSettingsByProject.value).toEqual({});
      expect(ticketGroupMergeDialog.value).toBeUndefined();
      expect(ticketGroupOperation.value).toBeUndefined();
      stored.delete('hotsheet.ticket-groups.collapsed');
      resetTicketGroupState();
      expect(collapsedTicketGroups.value.size).toBe(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
