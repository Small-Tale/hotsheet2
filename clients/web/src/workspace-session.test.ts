import { describe, expect, it } from 'vitest';

import {
  activeProjectRoot,
  dismissHs1CleanupPrompt,
  dismissHs1MigrationPrompt,
  hs1CleanupPromptDismissed,
  hs1MigrationPromptDismissed,
  loadProjectWorkspaceSession,
  saveActiveProjectRoot,
  saveProjectWorkspaceSession,
} from './workspace-session';

describe('workspace session', () => {
  it('round trips independently restorable inspector and reader tabs', () => {
    const values = new Map<string, string>(),
      storage = {
        getItem: (key: string) => values.get(key) ?? null,
        setItem: (key: string, value: string) => values.set(key, value),
      };
    const session = {
      selectedView: 'backlog' as const,
      selectedTicketKeys: ['HS2-ONE'],
      searchOpen: true,
      searchQuery: 'draft',
      inspectorTab: 'timeline' as const,
      readerTab: 'attachments' as const,
      composer: {
        open: true,
        title: 'Lost thought',
        details: 'Still here',
        category: 'bug',
        upNext: true,
        priority: 'high',
        backlog: false,
        attachments: [{ id: 'a', name: 'proof.png' }],
      },
      composingNote: true,
      newNoteDraft: 'note',
      feedbackReplies: { n: [{ offset: 4, text: 'reply' }] },
      feedbackSelections: { n: ['a'] },
      feedbackNoteId: 'n',
      feedbackDraft: 'overall response',
      notWorking: {
        ticketId: '1',
        slug: 'HS2-ONE',
        connectionId: 'git',
        mode: 'reopen' as const,
        note: 'broken',
        attachments: [],
      },
    };
    saveProjectWorkspaceSession(storage, 'project', session);
    expect(loadProjectWorkspaceSession(storage, 'project')).toEqual(session);
    saveActiveProjectRoot(storage, '/repo');
    expect(activeProjectRoot(storage)).toBe('/repo');
  });
  it('HS2-XXP9MM keeps workspace state usable when browser writes are denied', () => {
    const session = loadProjectWorkspaceSession(
      { getItem: () => JSON.stringify({ selectedView: 'all', composer: { open: false } }) },
      'project',
    );
    if (!session) throw new Error('Expected a workspace session');
    const storage = {
      setItem() {
        throw new DOMException('Synthetic storage error', 'SecurityError');
      },
    };
    expect(() => {
      saveActiveProjectRoot(storage, '/repo');
      saveProjectWorkspaceSession(storage, 'project', session);
    }).not.toThrow();
  });
  it('ignores malformed state, defaults older reader tabs, and sanitizes nested collections', () => {
    expect(loadProjectWorkspaceSession({ getItem: () => '{bad' }, 'p')).toBeUndefined();
    const value = JSON.stringify({
      selectedView: 'wat',
      composer: { attachments: [null, { id: 'x', name: 'x' }] },
      selectedTicketKeys: [1, 'HS2-X'],
      feedbackReplies: { n: [null, { offset: 1, text: 'ok' }] },
    });
    expect(loadProjectWorkspaceSession({ getItem: () => value }, 'p')).toMatchObject({
      selectedView: 'all',
      selectedTicketKeys: ['HS2-X'],
      inspectorTab: 'info',
      readerTab: 'info',
      // Sessions saved before HS2-V72HCC have no priority or backlog choice.
      composer: { attachments: [{ id: 'x', name: 'x' }], priority: 'default', backlog: false },
      feedbackReplies: { n: [{ offset: 1, text: 'ok' }] },
    });
  });
  it('HS2-0SB96H reads selection keys, and a session saved before keys by its slugs', () => {
    const load = (fields: Record<string, unknown>) =>
      loadProjectWorkspaceSession(
        { getItem: () => JSON.stringify({ composer: { open: false }, selectedView: 'all', ...fields }) },
        'p',
      );
    expect(load({ selectedTicketKeys: ['git:A'] })?.selectedTicketKeys).toEqual(['git:A']);
    // A legacy session's slugs come back for `restoreTicketSelection` to resolve against live rows.
    expect(load({ selectedTicketSlugs: ['HS2-A', 7] })?.selectedTicketKeys).toEqual(['HS2-A']);
    // Keys win over a legacy field; neither yields an empty selection.
    expect(load({ selectedTicketKeys: ['git:A'], selectedTicketSlugs: ['HS2-B'] })?.selectedTicketKeys).toEqual([
      'git:A',
    ]);
    expect(load({})?.selectedTicketKeys).toEqual([]);
  });
  it('HS2-C5Y899 restores a saved query with its search open, whatever the stored open flag says', () => {
    const load = (fields: Record<string, unknown>) =>
      loadProjectWorkspaceSession(
        { getItem: () => JSON.stringify({ composer: { open: false }, selectedView: 'all', ...fields }) },
        'p',
      );
    // Saved closed with a query, or saved before `searchOpen` existed: the query keeps it open.
    expect(load({ searchOpen: false, searchQuery: 'gauge' })).toMatchObject({ searchOpen: true, searchQuery: 'gauge' });
    expect(load({ searchQuery: 'tag:client' })).toMatchObject({ searchOpen: true, searchQuery: 'tag:client' });
    // An open empty search stays open; a closed empty or whitespace-only one stays closed.
    expect(load({ searchOpen: true, searchQuery: '' })?.searchOpen).toBe(true);
    expect(load({ searchOpen: false, searchQuery: '' })?.searchOpen).toBe(false);
    expect(load({ searchOpen: false, searchQuery: '   ' })?.searchOpen).toBe(false);
    expect(load({ searchOpen: 'yes', searchQuery: 7 })).toMatchObject({ searchOpen: false, searchQuery: '' });
  });
  it('restores well-formed custom view ids and rejects malformed ones', () => {
    const stored = (selectedView: string) =>
      JSON.stringify({ selectedView, composer: { open: false }, selectedTicketKeys: [], feedbackReplies: {} });
    expect(loadProjectWorkspaceSession({ getItem: () => stored('custom:needs-docs') }, 'p')?.selectedView).toBe(
      'custom:needs-docs',
    );
    expect(loadProjectWorkspaceSession({ getItem: () => stored('custom:Needs docs!') }, 'p')?.selectedView).toBe('all');
  });
  it('dismisses one detected HS1 source without hiding a changed source identity', () => {
    const values = new Map<string, string>(),
      storage = {
        getItem: (key: string) => values.get(key) ?? null,
        setItem: (key: string, value: string) => values.set(key, value),
      };
    expect(hs1MigrationPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000017')).toBe(false);
    dismissHs1MigrationPrompt(storage, 'project', '/work/.hotsheet/db\u000017');
    expect(hs1MigrationPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000017')).toBe(true);
    expect(hs1MigrationPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000016')).toBe(false);
  });
  it('dismisses the cleanup reminder durably without hiding a changed HS1 source', () => {
    const values = new Map<string, string>(),
      storage = {
        getItem: (key: string) => values.get(key) ?? null,
        setItem: (key: string, value: string) => values.set(key, value),
      };
    expect(hs1CleanupPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000017')).toBe(false);
    dismissHs1CleanupPrompt(storage, 'project', '/work/.hotsheet/db\u000017');
    expect(hs1CleanupPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000017')).toBe(true);
    expect(hs1CleanupPromptDismissed(storage, 'project', '/work/.hotsheet/db\u000016')).toBe(false);
  });
});
