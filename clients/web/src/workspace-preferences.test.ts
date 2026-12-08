import { describe, expect, it } from 'vitest';

import {
  DEFAULT_WORKSPACE_PREFERENCES,
  loadWorkspacePreferences,
  saveWorkspacePreferences,
  sortableWorkspaceView,
  toggleCollapsedCommandGroup,
} from './workspace-preferences';

describe('workspace preferences', () => {
  it('loads defaults when storage is missing or malformed', () => {
    expect(loadWorkspacePreferences({ getItem: () => null })).toEqual(DEFAULT_WORKSPACE_PREFERENCES);
    expect(loadWorkspacePreferences({ getItem: () => '{bad json' })).toEqual(DEFAULT_WORKSPACE_PREFERENCES);
  });

  it('HS2-XXP9MM preserves the previous preference on quota failure and permits the next save', () => {
    let stored: string | null = null;
    let full = false;
    const storage = {
      getItem: () => stored,
      setItem(_key: string, value: string) {
        if (full) throw new DOMException('Synthetic storage error', 'QuotaExceededError');
        stored = value;
      },
    };
    const preferences = { ...DEFAULT_WORKSPACE_PREFERENCES, sidebarVisible: false };
    saveWorkspacePreferences(storage, DEFAULT_WORKSPACE_PREFERENCES);
    full = true;
    saveWorkspacePreferences(storage, preferences);
    expect(loadWorkspacePreferences(storage)).toEqual(DEFAULT_WORKSPACE_PREFERENCES);
    full = false;
    saveWorkspacePreferences(storage, preferences);
    expect(loadWorkspacePreferences(storage)).toEqual(preferences);
  });

  it('validates each persisted field and derives a missing sort direction', () => {
    const stored = JSON.stringify({
      viewMode: 'board',
      sort: 'priority',
      sidebarVisible: false,
      inspectorVisible: false,
      commandGroupExpanded: false,
    });
    expect(loadWorkspacePreferences({ getItem: () => stored })).toEqual({
      viewMode: 'board',
      ticketViewMode: 'board',
      orchestrationViewMode: 'orchestration',
      sorts: {
        list: { sort: 'priority', sortDirection: 'ascending' },
        board: { sort: 'priority', sortDirection: 'ascending' },
        // Workers sorting is newer than the single legacy sort, so it starts at its default (HS2-YCYXQ3).
        workers: { sort: 'updated', sortDirection: 'descending' },
      },
      sidebarVisible: false,
      inspectorVisible: false,
      commandGroupExpanded: false,
      commandGroupsCollapsed: {},
    });
    const invalid = JSON.stringify({
      viewMode: 'grid',
      sort: 'random',
      sortDirection: 'sideways',
      sidebarVisible: 'no',
    });
    expect(loadWorkspacePreferences({ getItem: () => invalid })).toEqual(DEFAULT_WORKSPACE_PREFERENCES);
  });

  it('persists one complete versioned preference record', () => {
    const values = new Map<string, string>();
    saveWorkspacePreferences(
      { setItem: (key, value) => values.set(key, value) },
      {
        viewMode: 'settings',
        ticketViewMode: 'board',
        orchestrationViewMode: 'list',
        sorts: {
          list: { sort: 'title', sortDirection: 'descending' },
          board: { sort: 'priority', sortDirection: 'ascending' },
          workers: { sort: 'title', sortDirection: 'ascending' },
        },
        sidebarVisible: false,
        inspectorVisible: true,
        commandGroupExpanded: false,
        commandGroupsCollapsed: { project: ['Quality', 'Git'] },
      },
    );
    expect(loadWorkspacePreferences({ getItem: (key) => values.get(key) ?? null })).toEqual({
      viewMode: 'settings',
      ticketViewMode: 'board',
      orchestrationViewMode: 'list',
      sorts: {
        list: { sort: 'title', sortDirection: 'descending' },
        board: { sort: 'priority', sortDirection: 'ascending' },
        workers: { sort: 'title', sortDirection: 'ascending' },
      },
      sidebarVisible: false,
      inspectorVisible: true,
      commandGroupExpanded: false,
      commandGroupsCollapsed: { project: ['Quality', 'Git'] },
    });
  });

  it('HS2-YCYXQ3 remembers a Workers sort without Status and defaults records saved before it', () => {
    const load = (record: Record<string, unknown>) =>
      loadWorkspacePreferences({ getItem: () => JSON.stringify(record) }).sorts;
    expect(sortableWorkspaceView('workers')).toBe('workers');
    expect(sortableWorkspaceView('board')).toBe('board');
    expect(sortableWorkspaceView('notifications')).toBe('list');
    // A record from before Workers sorted keeps its list and board choices and gets the default.
    expect(
      load({
        sorts: {
          list: { sort: 'status', sortDirection: 'ascending' },
          board: { sort: 'title', sortDirection: 'ascending' },
        },
      }),
    ).toEqual({
      list: { sort: 'status', sortDirection: 'ascending' },
      board: { sort: 'title', sortDirection: 'ascending' },
      workers: DEFAULT_WORKSPACE_PREFERENCES.sorts.workers,
    });
    expect(DEFAULT_WORKSPACE_PREFERENCES.sorts.workers).toEqual({ sort: 'updated', sortDirection: 'descending' });
    expect(load({ sorts: { workers: { sort: 'priority', sortDirection: 'ascending' } } }).workers).toEqual({
      sort: 'priority',
      sortDirection: 'ascending',
    });
    // Status is not a Workers sort: every ticket in a worker column is Started.
    expect(load({ sorts: { workers: { sort: 'status', sortDirection: 'ascending' } } }).workers.sort).toBe('updated');
  });

  it('HS2-D1QK9S drops the retired Live section detail choice from records saved before it', () => {
    const values = new Map<string, string>([
      [
        'hotsheet.layout.workspace-preferences.v1',
        JSON.stringify({ sidebarVisible: false, liveSectionExpanded: true }),
      ],
    ]);
    const storage = { getItem: (key: string) => values.get(key) ?? null };
    const loaded = loadWorkspacePreferences(storage);
    expect(loaded).toEqual({ ...DEFAULT_WORKSPACE_PREFERENCES, sidebarVisible: false });
    expect(loaded).not.toHaveProperty('liveSectionExpanded');
    // The next save rewrites the record without the retired key.
    saveWorkspacePreferences({ setItem: (key, value) => values.set(key, value) }, loaded);
    expect(JSON.parse(values.get('hotsheet.layout.workspace-preferences.v1')!)).not.toHaveProperty(
      'liveSectionExpanded',
    );
  });

  it('remembers the last ticket view independently of a persisted Notifications or Settings view (HS2-42T028)', () => {
    const load = (record: Record<string, unknown>) =>
      loadWorkspacePreferences({ getItem: () => JSON.stringify(record) }).ticketViewMode;
    expect(load({ viewMode: 'settings', ticketViewMode: 'board' })).toBe('board');
    expect(load({ viewMode: 'notifications', ticketViewMode: 'list' })).toBe('list');
    // Records saved before the field existed derive it from a persisted ticket view, else list.
    expect(load({ viewMode: 'board' })).toBe('board');
    expect(load({ viewMode: 'settings' })).toBe('list');
    expect(load({ viewMode: 'list', ticketViewMode: 'settings' })).toBe('list');
  });

  it('HS2-CJF9MW restores a saved Milestones view as Settings › Milestones', () => {
    const record = JSON.stringify({ viewMode: 'milestones', ticketViewMode: 'board', sidebarVisible: false });
    const loaded = loadWorkspacePreferences({ getItem: () => record });
    expect(loaded).toMatchObject({
      viewMode: 'settings',
      settingsCategory: 'milestones',
      ticketViewMode: 'board',
      sidebarVisible: false,
    });
    // Other saved views carry no settings category.
    for (const viewMode of ['list', 'board', 'workers', 'orchestration', 'notifications', 'settings'])
      expect(loadWorkspacePreferences({ getItem: () => JSON.stringify({ viewMode }) })).not.toHaveProperty(
        'settingsCategory',
      );
  });

  it('remembers the orchestration projects’ view apart from the ticket view, Orchestration by default (HS2-BRRSYM)', () => {
    const load = (record: Record<string, unknown>) =>
      loadWorkspacePreferences({ getItem: () => JSON.stringify(record) }).orchestrationViewMode;
    expect(load({})).toBe('orchestration');
    expect(load({ ticketViewMode: 'board' })).toBe('orchestration');
    expect(load({ orchestrationViewMode: 'board', ticketViewMode: 'list' })).toBe('board');
    expect(load({ orchestrationViewMode: 'workers' })).toBe('workers');
    expect(load({ orchestrationViewMode: 'settings' })).toBe('orchestration');
    expect(load({ orchestrationViewMode: 7 })).toBe('orchestration');
  });

  it('validates and independently toggles remembered named command groups per project', () => {
    const stored = JSON.stringify({
      commandGroupsCollapsed: { alpha: [' Quality ', 'Quality', 3, ''], beta: ['Git'], empty: 'bad' },
    });
    const loaded = loadWorkspacePreferences({ getItem: () => stored }).commandGroupsCollapsed;
    expect(loaded).toEqual({ alpha: ['Quality'], beta: ['Git'] });
    const collapsed = toggleCollapsedCommandGroup(loaded, 'alpha', 'Release');
    expect(collapsed).toEqual({ alpha: ['Quality', 'Release'], beta: ['Git'] });
    expect(toggleCollapsedCommandGroup(collapsed, 'alpha', 'Quality')).toEqual({ alpha: ['Release'], beta: ['Git'] });
    expect(toggleCollapsedCommandGroup(collapsed, 'beta', 'Git')).toEqual({ alpha: ['Quality', 'Release'], beta: [] });
  });

  it('replaces obsolete status sorting for columns without changing list sorting', () => {
    const stored = JSON.stringify({
      viewMode: 'board',
      sorts: {
        list: { sort: 'status', sortDirection: 'descending' },
        board: { sort: 'status', sortDirection: 'ascending' },
      },
    });
    expect(loadWorkspacePreferences({ getItem: () => stored }).sorts).toEqual({
      list: { sort: 'status', sortDirection: 'descending' },
      board: { sort: 'updated', sortDirection: 'descending' },
      workers: { sort: 'updated', sortDirection: 'descending' },
    });
  });
});
