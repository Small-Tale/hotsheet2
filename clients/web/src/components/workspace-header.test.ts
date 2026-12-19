import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { defined } from '../test-defined';
import { createTicketSearchModel } from '../ticket-search-model';
import {
  applyWorkspaceSortDirection,
  EmptyTrashAction,
  nextWorkspaceSort,
  TicketViewAction,
  WorkspaceControls,
  WorkspaceHeader,
  WorkspaceIdentity,
  type WorkspaceSort,
  type WorkspaceSortDirection,
  workspaceSortTrigger,
  type WorkspaceUpNextState,
  workspaceUpNextState,
  type WorkspaceViewMode,
} from './workspace-header';

/** A Kerf-managed model edited (not committed) to `text`, as the live field would be mid-typing. */
function searchModelWith(text: string, tags: readonly string[]) {
  const model = createTicketSearchModel({ tags: () => tags });
  model.edit({ query: text, tokens: [] });
  return model;
}

describe('WorkspaceHeader', () => {
  // The Workers view is a default-off experimental area (HS2-06BG7M); these cases cover it on.
  beforeEach(() => {
    featureSettings.value = allFeaturesOn();
  });
  afterEach(() => {
    resetFeatureSettings();
  });

  it('HS2-WEKNRD shows a guidance-only Lucide recommendations action and narrow overflow entry', () => {
    const guidance = String(
      WorkspaceControls({ mode: 'settings', guidanceSearch: true, guidanceRecommendations: true }),
    );
    expect(guidance).toContain('data-action="open-guidance-recommendations"');
    expect(guidance).toContain('aria-label="AI Recommendations"');
    expect(guidance).toContain('data-workspace-overflow-action="open-guidance-recommendations"');
    expect(guidance).toContain('data-lucide="wand-sparkles"');
    expect(String(WorkspaceControls({ mode: 'settings' }))).not.toContain('open-guidance-recommendations');
  });
  it('HS2-B8M0QB shows a brand source-check action and narrow overflow entry only in guidance', () => {
    const guidance = String(
      WorkspaceControls({ mode: 'settings', guidanceSearch: true, guidanceRecommendations: true }),
    );
    expect(guidance).toContain('data-action="open-guidance-updates"');
    expect(guidance).toContain('aria-label="Check Guidance Sources"');
    expect(guidance).toContain('data-workspace-overflow-action="open-guidance-updates"');
    expect(guidance).toContain('data-lucide="refresh-cw"');
    expect(String(WorkspaceControls({ mode: 'settings' }))).not.toContain('open-guidance-updates');
    expect(readFileSync(resolve('src/components/workspace-controls.css'), 'utf8')).toContain(
      '--kui-toolbar-control-background: var(--wa-color-brand-fill-loud)',
    );
  });
  it('collapses disabled search in Notifications and Settings even if an open state is supplied (HS2-6ZK9KF)', () => {
    for (const mode of ['notifications', 'settings'] as const) {
      const markup = String(WorkspaceControls({ mode, searchOpen: true }));
      expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="false"/);
      expect(markup).toContain('data-search-open="false"');
      expect(markup).toContain('data-search-field-keep-open="true"');
    }
    expect(String(WorkspaceControls({ mode: 'list', searchOpen: true }))).toMatch(
      /class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="true"/,
    );
  });
  it('projects a compact primary heading when the project view title moves into the main toolbar', () => {
    const markup = String(WorkspaceIdentity({ projectName: 'Queue', id: 'workspace-page-title', headingLevel: 1 }));
    // The identity is a real ToolbarText, so a Toolbar leading zone accepts it (HS2-EZ1N7Z).
    expect(markup).toContain('class="kui-toolbar-text workspace-header__identity" data-component="toolbar-text"');
    expect(markup).toContain('id="workspace-page-title"');
    expect(markup).toContain('data-size="large"');
    expect(markup).toContain('role="heading" aria-level="1"');
    expect(markup).toContain('>Queue</span>');
  });
  it('HS2-J89JC7 offers Orchestration after Workers only in an orchestration project, never in the rail', () => {
    const values = (markup: string) =>
      [...markup.matchAll(/<button[^>]*data-segment-value="([^"]+)"/g)].map((match) => match[1]);
    expect(values(String(WorkspaceControls({ mode: 'list' })))).toEqual([
      'list',
      'board',
      'workers',
      'notifications',
      'settings',
    ]);
    const orchestration = String(WorkspaceControls({ mode: 'orchestration', orchestration: true }));
    expect(values(orchestration)).toEqual(['list', 'board', 'workers', 'orchestration', 'notifications', 'settings']);
    expect(orchestration).toContain('aria-label="Orchestration View"');
    expect(orchestration).toContain('data-lucide="workflow"');
    expect(orchestration).toMatch(
      /data-segment-value="orchestration"[^>]*aria-pressed="true"|aria-pressed="true"[^>]*data-segment-value="orchestration"/,
    );
    // The overflow menu names the same view; the rail offers none.
    expect(orchestration).toContain('Show Orchestration View');
    expect(
      values(String(WorkspaceControls({ mode: 'list', orchestration: true, presentation: 'rail' }))),
    ).not.toContain('orchestration');
  });
  it('projects all modes, resets, and edits through canonical native segments', () => {
    const icons = {
      list: 'list',
      board: 'columns-3',
      workers: 'users-round',
      orchestration: 'workflow',
      notifications: 'bell',
      settings: 'settings',
    };
    for (const mode of [
      'list',
      'board',
      'workers',
      'notifications',
      'settings',
      'list',
      'board',
    ] satisfies WorkspaceViewMode[]) {
      const markup = String(WorkspaceControls({ mode }));
      expect(markup.match(/aria-label="View mode"/g)).toHaveLength(1);
      expect(markup).toContain('data-component="segmented-control"');
      expect(markup).toContain('data-appearance="toolbar" data-shape="pill"');
      expect(markup).toContain('data-layout="content"');
      const buttons = [...markup.matchAll(/<button[^>]*data-segment-value="([^"]+)"[^>]*>[\s\S]*?<\/button>/g)];
      expect(buttons).toHaveLength(5);
      for (const [button, value] of buttons) {
        expect(button).toContain('data-action="set-view-mode"');
        expect(button).toContain('tabindex="0"');
        expect(button).toContain(`aria-pressed="${String(value === mode)}"`);
        expect(button).toContain(`data-selected="${String(value === mode)}"`);
        expect(button).toContain(`data-lucide="${icons[value as keyof typeof icons]}"`);
      }
    }
  });

  it.each([0, 7, 120])('preserves the full accessible notification count %s and clamped badge', (count) => {
    const markup = String(WorkspaceControls({ mode: 'notifications', notificationCount: count }));
    expect(markup).toContain(`aria-label="Notifications View${count ? `, ${count} pending` : ''}"`);
    const button = /<button[^>]*data-segment-value="notifications"[^>]*>[\s\S]*?<\/button>/.exec(markup)?.[0] ?? '';
    // Kerf's choice badge with the up-next palette replaces the app's corner span (HS2-ZV6P0D).
    expect(button).not.toContain('view-mode-switcher__badge');
    if (count) {
      expect(button).toMatch(
        new RegExp(
          `data-component="badge"[^>]*data-placement="corner"[^>]*aria-hidden="true">${count > 99 ? '99\\+' : count}</span>`,
        ),
      );
      expect(button).toContain('var(--hs-ticket-state-up-next)');
      expect(button).toContain('var(--hs-ticket-state-up-next-on)');
    } else expect(button).not.toContain('data-component="badge"');
  });

  it.each([0, 1, 3, 120])(
    'counts %s waiting pairing requests on the Settings choice and menu item (HS2-BZHMEV)',
    (count) => {
      const markup = String(WorkspaceControls({ mode: 'list', settingsCount: count })),
        settingsButton = /<button[^>]*data-segment-value="settings"[^>]*>[\s\S]*?<\/button>/.exec(markup)?.[0] ?? '',
        waiting = `${count} pairing request${count === 1 ? '' : 's'} waiting`;
      expect(settingsButton).toContain(`aria-label="Settings View${count ? `, ${waiting}` : ''}"`);
      expect(markup).toContain(count ? `Show Settings (${waiting})` : 'Show Settings');
      if (count)
        expect(settingsButton).toContain(
          `class="view-mode-switcher__badge" aria-hidden="true">${count > 99 ? '99+' : count}</span>`,
        );
      else expect(settingsButton).not.toContain('view-mode-switcher__badge');
      // The Notifications count stays its own concept.
      expect(markup).toContain('aria-label="Notifications View"');
    },
  );

  it('HS2-HJC6ZW enables the Workers selection actions for a selected ticket, in the toolbar and overflow', () => {
    const selectionButtons = (markup: string) =>
        markup.match(/<button[^>]*data-action="(?:toggle-selected-up-next|open-selected-ticket-actions)"[^>]*>/g) ?? [],
      overflowStar = (markup: string) =>
        /<button[^>]*data-workspace-overflow-action="toggle-selected-up-next"[^>]*>/.exec(markup)?.[0] ?? '',
      selected = String(
        WorkspaceControls({ mode: 'workers', selectedTicketCount: 1, selectedTicketsUpNextEligible: true }),
      );
    expect(selectionButtons(selected)).toHaveLength(2);
    for (const button of selectionButtons(selected)) expect(button).not.toMatch(/\sdisabled/);
    expect(overflowStar(selected)).not.toMatch(/\sdisabled|aria-disabled="true"/);
    // No selection, an immutable source and an unavailable project each turn them off.
    for (const markup of [
      String(WorkspaceControls({ mode: 'workers', selectedTicketCount: 0, selectedTicketsUpNextEligible: true })),
      String(WorkspaceControls({ mode: 'workers', unavailableReason: 'Offline', selectedTicketCount: 1 })),
    ])
      for (const button of selectionButtons(markup)) expect(button).toMatch(/\sdisabled/);
    const immutable = String(
      WorkspaceControls({
        mode: 'workers',
        selectedTicketCount: 1,
        selectedTicketsUpNextEligible: true,
        selectedTicketsMutable: false,
      }),
    );
    expect(selectionButtons(immutable)[0]).toMatch(/\sdisabled/);
    expect(selectionButtons(immutable)[1]).not.toMatch(/\sdisabled/);
  });

  it('HS2-YCYXQ3 enables the Workers sort in the toolbar and overflow, without Status', () => {
    const markup = String(
        WorkspaceControls({ mode: 'workers', sort: 'title', sortDirection: 'ascending', selectedTicketCount: 1 }),
      ),
      toolbar = markup.slice(0, markup.indexOf('data-workspace-overflow="true"')),
      overflow = markup.slice(markup.indexOf('data-workspace-overflow="true"'));
    expect(toolbar).toContain('data-workspace-sort-menu="true"');
    expect(toolbar).not.toMatch(
      /data-workspace-sort-menu="true"[^>]*><button[^>]*class="kui-popup-menu__trigger"[^>]*disabled/,
    );
    expect(toolbar).toContain('aria-label="Sort Tickets: Title, ascending"');
    expect(toolbar).not.toContain('data-workspace-sort="status"');
    const sortItems = overflow.match(/<button[^>]*data-workspace-overflow-action="set-workspace-sort"[^>]*>/g) ?? [];
    expect(sortItems.map((item) => /data-workspace-sort="(\w+)"/.exec(item)?.[1])).toEqual([
      'updated',
      'priority',
      'title',
    ]);
    for (const item of sortItems) expect(item).not.toMatch(/\sdisabled|aria-disabled="true"/);
    // An unavailable project still disables the Workers sort.
    expect(String(WorkspaceControls({ mode: 'workers', unavailableReason: 'Offline' }))).toMatch(
      /data-workspace-sort-menu="true"[^>]*><button[^>]*class="kui-popup-menu__trigger"[^>]*disabled/,
    );
  });

  it('HS2-N7T4HV enables ticket search on Workers in the toolbar and overflow', () => {
    const markup = String(WorkspaceControls({ mode: 'workers', searchOpen: true })),
      toolbar = markup.slice(0, markup.indexOf('data-workspace-overflow="true"')),
      overflow = markup.slice(markup.indexOf('data-workspace-overflow="true"'));
    expect(toolbar).toContain('data-search-field-id="workspace-search"');
    expect(toolbar).not.toContain('data-search-field-id="workspace-search" data-disabled="true"');
    expect(toolbar).toContain('data-expanded="true"');
    const searchItem = /<button[^>]*data-workspace-overflow-action="open-workspace-search"[^>]*>/.exec(overflow)?.[0];
    expect(searchItem).toBeDefined();
    expect(searchItem).not.toMatch(/\sdisabled|aria-disabled="true"/);
    // Orchestration and an unavailable project still keep it disabled.
    expect(String(WorkspaceControls({ mode: 'orchestration' }))).toContain(
      'data-search-field-id="workspace-search" data-disabled="true"',
    );
    expect(String(WorkspaceControls({ mode: 'workers', unavailableReason: 'Offline' }))).toContain(
      'data-search-field-id="workspace-search" data-disabled="true"',
    );
  });

  it('shows the Kerf Workers count and keeps its exact accessible text (HS2-FV0TC8)', () => {
    const workersButton = (workers?: { live: number; progressAgeMs?: number }) =>
      /<button[^>]*data-segment-value="workers"[^>]*>[\s\S]*?<\/button>/.exec(
        String(WorkspaceControls({ mode: 'list', workers })),
      )?.[0] ?? '';
    const live = workersButton({ live: 2, progressAgeMs: 120_000 });
    expect(live).toContain('aria-label="Workers View, 2 live"');
    expect(live).toContain('title="2 workers live · last progress 2m ago"');
    expect(live).toMatch(
      /data-component="badge"[^>]*data-tone="info"[^>]*data-placement="corner" aria-hidden="true">2</,
    );
    const busy = workersButton({ live: 128 });
    expect(busy).toContain('aria-label="Workers View, 128 live"');
    expect(busy).toContain('title="128 workers live · no progress yet"');
    expect(busy).toContain('data-placement="corner" aria-hidden="true">99+</span>');
    expect(workersButton({ live: 0 })).not.toContain('data-placement="corner"');
    const idle = workersButton();
    expect(idle).toContain('aria-label="Workers View"');
    expect(idle).toContain('title="Workers view"');
    expect(idle).not.toContain('data-placement="corner"');
  });

  it('offers equal-width List, Columns, and Notifications in the explicit rounded rail presentation', () => {
    const markup = String(WorkspaceControls({ mode: 'notifications', presentation: 'rail', notificationCount: 7 }));
    expect(markup).toContain('data-shape="rounded"');
    expect(markup).toContain('data-layout="equal"');
    // The rail pages a Columns view like the phone board; Settings stays in the main workspace (HS2-656Q43).
    expect(markup.match(/data-action="set-view-mode"/g)).toHaveLength(4);
    expect(markup).toContain('data-segment-value="board"');
    expect(markup).toContain('data-workspace-overflow');
    expect(markup).not.toContain('data-segment-value="settings"');
    expect(markup).not.toContain('data-view-mode="settings"');
  });

  it('exposes an accessible selected view mode and optional search field', () => {
    const markup = String(
      WorkspaceHeader({
        projectName: 'Hot Sheet 2',
        mode: 'settings',
        searchOpen: true,
        searchModel: searchModelWith('NOT tag:server AND tag:cl', ['client', 'server']),
        searchHelpOpen: true,
        sort: 'priority',
        sortDirection: 'descending',
      }),
    );
    const enabled = String(
      WorkspaceControls({
        mode: 'list',
        searchOpen: true,
        searchModel: searchModelWith('NOT tag:server AND tag:cl', ['client', 'server']),
      }),
    );
    expect(markup).not.toContain('All Tickets');
    expect(markup).toContain('data-component="toolbar-text"');
    expect(markup).toContain('data-hide-below="224px"');
    expect(markup).toContain('<span class="kui-toolbar-text__text" data-toolbar-text-title>Hot Sheet 2');
    expect(markup).toContain('aria-label="View mode"');
    expect(markup).toContain(
      'data-segment-value="settings" data-selected="true" aria-label="Settings View" aria-pressed="true"',
    );
    // Kerf 5.0.0-beta.158 keeps the editor mounted while collapsed; the field's own state says it is closed.
    expect(markup).toMatch(
      /data-search-field-id="workspace-search"[^>]*data-disabled="true"[^>]*data-expanded="false"/,
    );
    const guidance = String(
      WorkspaceControls({
        mode: 'settings',
        guidanceSearch: true,
        searchOpen: true,
        searchModel: searchModelWith('', []),
      }),
    );
    expect(guidance).toContain('data-search-field-editor="guidance-search"');
    expect(guidance).toContain('role="searchbox" aria-label="Search guidance rules"');
    expect(guidance).toContain('Focus Search');
    expect(guidance).not.toContain('aria-label="Search Syntax Help"');
    expect(enabled).toContain('data-search-field-editor="workspace-search"');
    expect(enabled).toContain('role="searchbox" aria-label="Search tickets"');
    expect(enabled).toMatch(
      /data-search-field-text data-empty="false">NOT <\/span><span class="kui-search-field__token"[^>]*data-token-value="tag:server">.*tag:server.*data-search-field-text data-empty="false"> AND tag:cl<\/span>/s,
    );
    expect(enabled).toContain('aria-label="Edit tag:server"');
    expect(enabled).toContain('>tag:server</button>');
    expect(enabled).toContain('aria-label="Remove tag:server"');
    // The settings view disables the field, and Kerf renders no suggestions for a disabled field; an
    // enabled field shows Kerf's in-flow rows without the committed tag (HS2-5JXBQY).
    expect(markup).not.toContain('kui-search-field__suggestion');
    expect(enabled).toContain('class="kui-search-field__suggestion" data-search-field-suggestion="tag:client"');
    expect(enabled).not.toContain('data-search-field-suggestion="tag:server"');
    expect(enabled).toContain('data-action="edit-ticket-search-token"');
    expect(enabled).toContain('data-action="clear-ticket-search"');
    // HS2-BV9PCH: the sort is a public PopupMenu whose rows are radio items, current one checked.
    expect(markup).toContain('<span data-workspace-sort-menu="true" class="kui-popup-menu"');
    expect(markup).toContain('aria-label="Sort Tickets: Priority, descending"');
    expect(markup).toMatch(
      /<button data-workspace-sort="priority"[^>]*role="menuitemradio"[^>]*aria-checked="true"[\s\S]*?Priority, descending</,
    );
    expect(markup).toMatch(/<button data-workspace-sort="title"[^>]*role="menuitemradio"[^>]*aria-checked="false"/);
    expect(markup).toMatch(
      /class="kui-popup-menu__trigger"[^>]*><svg data-lucide="arrow-down-wide-narrow"[\s\S]*?Sort Tickets: Priority, descending/,
    );
    expect(markup).not.toContain('<input type="checkbox"');
    expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"(?=[^>]*data-expanded="false")/);
    expect(enabled).toMatch(/class="kui-toolbar-control-group ticket-search-field"(?=[^>]*data-expanded="true")/);
    expect(markup).not.toContain('workspace-header__search-tokens');
    expect(enabled).toContain('aria-label="Search Syntax Help"');
    expect(markup).not.toContain('aria-label="Date and time helper"');
    expect(
      String(
        WorkspaceControls({
          mode: 'list',
          searchOpen: true,
          searchModel: searchModelWith('created-after:', ['client']),
        }),
      ),
    ).toContain('data-date-prefix="created-after"');
    expect(markup).not.toContain('data-help-open="true"');
    const enabledWithHelp = String(WorkspaceControls({ mode: 'list', searchOpen: true, searchHelpOpen: true }));
    expect(enabledWithHelp).toContain('data-help-open="true"');
    expect(markup).not.toContain('class="workspace-header__search-button"');
    expect(markup).not.toContain('data-action="open-global-search"');
    expect(markup.indexOf('workspace-header__utility-group')).toBeLessThan(markup.indexOf('ticket-search-field'));
    expect(markup).toMatch(
      /workspace-header__utility-group[^>]*data-selected-chrome="outline"[^>]*data-selected-tone="pop"/,
    );
    const beforeOverflow = markup.slice(0, markup.indexOf('data-workspace-overflow="true"'));
    expect(beforeOverflow).toMatch(
      /data-workspace-sort-menu="true"[^>]*><button[^>]*class="kui-popup-menu__trigger"[^>]*disabled/,
    );
    expect(
      (
        beforeOverflow.match(/disabled[^>]*data-action="(?:toggle-selected-up-next|open-selected-ticket-actions)"/g) ??
        []
      ).length,
    ).toBe(2);
    expect(beforeOverflow).toContain(
      'data-component="search-field" data-search-field-id="workspace-search" data-disabled="true"',
    );
    const controlsCss = readFileSync(resolve(import.meta.dirname, 'workspace-controls.css'), 'utf8'),
      shellCss = readFileSync(resolve(import.meta.dirname, 'app-shell.css'), 'utf8');
    // No wrapper element: the search field sizes itself inside whichever Toolbar zone holds it (HS2-EZ1N7Z).
    expect(controlsCss).not.toContain('workspace-header__actions');
    expect(controlsCss).not.toContain('.kui-toolbar-control-group');
    // The header uses Kerf's search sizing without restyling its group (HS2-NZK4KA).
    expect(controlsCss).not.toContain('ticket-search-field');
    expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-content="search"/);
    // Token colors and the helper popovers belong to TicketSearchField, not the header (HS2-N5G6JS).
    expect(controlsCss).not.toContain('.kui-search-field {');
    expect(controlsCss).not.toContain('search-suggestions');
    expect(controlsCss).not.toContain('search-help');
    expect(controlsCss).not.toContain('.workspace-header__overflow-group {');
    // More stays beside expanded search and retains the Up Next action (HS2-NZK4KA).
    expect(String(WorkspaceControls({ mode: 'list', searchOpen: true }))).toMatch(
      /class="kui-toolbar-control-group workspace-header__overflow-group"[^>]*data-show-below="480px"/,
    );
    // The header module owns the Empty Trash text action that the page header places (HS2-T35VN7).
    const emptyTrash = String(EmptyTrashAction());
    expect(emptyTrash).toMatch(/<button[^>]*data-component="button"/);
    expect(emptyTrash).toContain('data-tone="danger"');
    expect(emptyTrash).toContain('data-emphasis="secondary"');
    expect(emptyTrash).toContain('data-action="open-empty-trash"');
    expect(emptyTrash).toContain('data-lucide="trash-2"');
    expect(emptyTrash).toContain('Empty Trash</span>');
    expect(controlsCss).not.toContain('workspace-header__text-action');
    expect(controlsCss).not.toContain('.workspace-header__text-action-label');
    expect(shellCss).not.toContain('.kui-toolbar:has(.ticket-search-field');
  });

  it.each([
    ['updated', 'ascending', 'clock-arrow-up'],
    ['updated', 'descending', 'clock-arrow-down'],
    ['priority', 'ascending', 'arrow-up-narrow-wide'],
    ['priority', 'descending', 'arrow-down-wide-narrow'],
    ['title', 'ascending', 'arrow-down-a-z'],
    ['title', 'descending', 'arrow-up-a-z'],
    ['status', 'ascending', 'list-sort-ascending'],
    ['status', 'descending', 'list-sort-descending'],
  ] satisfies Array<[WorkspaceSort, WorkspaceSortDirection, string]>)(
    'uses a semantic trigger for %s %s',
    (sort, direction, iconName) => {
      expect(workspaceSortTrigger(sort, direction).iconName).toBe(iconName);
      const label = sort === 'updated' ? 'Recently Updated' : defined(sort[0]).toUpperCase() + sort.slice(1);
      expect(
        String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'list', sort, sortDirection: direction })),
      ).toContain(`aria-label="Sort Tickets: ${label}, ${direction}"`);
    },
  );

  it('retains the selected sort while toggling its direction', () => {
    expect(nextWorkspaceSort('updated', 'descending', 'priority')).toEqual({
      sort: 'priority',
      direction: 'ascending',
    });
    expect(nextWorkspaceSort('priority', 'ascending', 'priority')).toEqual({
      sort: 'priority',
      direction: 'descending',
    });
    expect(nextWorkspaceSort('priority', 'descending', 'priority')).toEqual({
      sort: 'priority',
      direction: 'ascending',
    });
    expect(nextWorkspaceSort('priority', 'descending', 'updated')).toEqual({
      sort: 'updated',
      direction: 'descending',
    });
    expect(applyWorkspaceSortDirection(-3, 'ascending')).toBe(-3);
    expect(applyWorkspaceSortDirection(-3, 'descending')).toBe(3);
  });

  it('keeps an editable caret boundary after a trailing filter chip', () => {
    const markup = String(
      WorkspaceHeader({
        projectName: 'Hot Sheet 2',
        mode: 'list',
        searchOpen: true,
        searchModel: searchModelWith('tag:client ', ['client']),
      }),
    );
    expect(markup).toMatch(
      /data-token-value="tag:client"[\s\S]*<\/span><span data-search-field-text data-empty="true">\u200b<\/span><\/div>/,
    );
  });

  it('omits status sorting from column view while retaining it for list view', () => {
    // Both the toolbar sort menu and the More menu share the radio rows (HS2-BV9PCH).
    const statusRows = (markup: string) => markup.match(/data-workspace-sort="status"[^>]*role="menuitemradio"/g) ?? [];
    expect(statusRows(String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'board' })))).toHaveLength(0);
    expect(statusRows(String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'list' })))).toHaveLength(2);
  });

  it('offers the columns/board view toggle and its overflow entry (HS2-ZYJMDP)', () => {
    const markup = String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'board' }));
    expect(markup).toContain('data-segment-value="board" data-selected="true" aria-label="Columns View"');
    expect(markup).toContain('data-workspace-overflow-action="set-view-mode" data-view-mode="board"');
    expect(markup.match(/data-action="set-view-mode"/g)).toHaveLength(5);
  });

  it('delegates the collapsed find state to the canonical SearchField trigger', () => {
    const markup = String(
      WorkspaceHeader({
        projectName: 'Hot Sheet 2',
        mode: 'list',
        notificationCount: 7,
        searchHelpOpen: true,
      }),
    );
    expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"(?=[^>]*data-expanded="false")/);
    expect(markup).toContain('data-component="search-field" data-search-field-id="workspace-search"');
    expect(markup).toContain('data-collapsible="true" data-expanded="false"');
    expect(markup).toContain(
      'class="kui-search-field__expand" data-action="expand-search-field" aria-label="Search tickets"',
    );
    expect(markup).not.toContain('class="workspace-header__search-button"');
    expect(markup).not.toContain('aria-label="Matching tags"');
    expect(markup).not.toContain('aria-label="Date and time helper"');
    expect(markup).not.toContain('aria-label="Search syntax"');
    expect(markup).toContain('aria-label="Notifications View, 7 pending"');
    expect(markup).toMatch(/data-placement="corner"[^>]*aria-hidden="true">7<\/span>/);
    expect(markup.match(/data-action="set-view-mode"/g)).toHaveLength(5);
    expect(markup).not.toContain('data-workspace-search="true"');
  });

  it('registers WorkspaceControls as the sole owner of its shared styles (HS2-3D5CCR)', () => {
    const headerPath = resolve(import.meta.dirname, 'workspace-header.tsx');
    const controlsPath = resolve(import.meta.dirname, 'workspace-controls.tsx');
    expect(existsSync(resolve(import.meta.dirname, 'workspace-header.css'))).toBe(false);
    expect(readFileSync(headerPath, 'utf8')).not.toMatch(/^import ['"].+\.css['"];/m);
    expect(readFileSync(controlsPath, 'utf8')).toContain("import './workspace-controls.css';");
    const catalog = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../kerf.components.json'), 'utf8')) as {
      components: Array<{ id: string; selection?: { styleSources?: string[] } }>;
    };
    const owners = catalog.components.filter((entry) =>
      entry.selection?.styleSources?.includes('src/components/workspace-controls.css'),
    );
    expect(owners.map((entry) => entry.id)).toEqual(['workspace-controls']);
  });

  it('keeps the view-mode switcher styles with WorkspaceControls (HS2-XK6HJ3)', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'workspace-controls.css'), 'utf8');
    expect(css).toMatch(/\.view-mode-switcher__content \{[^}]*position: relative;/);
    expect(css).toMatch(
      /\.view-mode-switcher__badge \{[^}]*min-width: remify\(14\.4px\);[^}]*padding: remify\(1px\) remify\(5px\);/,
    );
    expect(css).not.toMatch(/\.view-mode-switcher__badge \{[^}]*(?:^|[;{]\s*)height:/);
    // HS2-Z6WW8P: the count uses the up-next fill's paired text color, never the warning-fill text color,
    // which turns light in dark mode while the yellow fill stays bright.
    expect(css).toMatch(/\.view-mode-switcher__badge \{[^}]*color: var\(--hs-ticket-state-up-next-on\);/);
    expect(css).not.toMatch(/\.view-mode-switcher__badge \{[^}]*color: var\(--wa-color-warning-on-normal\)/);
  });

  it("leaves the disabled utility buttons to Kerf's ToolbarControlGroup (KF-FTADQT, HS2-0MH5V1)", () => {
    const css = readFileSync(resolve(import.meta.dirname, 'workspace-controls.css'), 'utf8');
    expect(css).not.toContain(':disabled');
    expect(css).not.toContain('.workspace-header__utility-action');
    const empty = String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'list' }));
    expect(empty).not.toContain('workspace-header__utility-action');
    expect(empty).toMatch(/<button[^>]*disabled[^>]*data-action="open-selected-ticket-actions"/);
  });

  it('enables selected-ticket actions and reflects the shared Up Next state', () => {
    const empty = String(WorkspaceHeader({ projectName: 'Hot Sheet 2', mode: 'list' }));
    expect(empty).toMatch(/<button[^>]*disabled[^>]*data-action="toggle-selected-up-next"/);
    expect(empty).toMatch(/<button[^>]*disabled[^>]*data-action="open-selected-ticket-actions"/);
    const selected = String(
      WorkspaceHeader({
        projectName: 'Hot Sheet 2',
        mode: 'list',
        selectedTicketCount: 2,
        selectedTicketsUpNext: 'all',
        selectedTicketsUpNextEligible: true,
      }),
    );
    expect(selected).toMatch(/data-action="toggle-selected-up-next"[^>]*aria-pressed="true"/);
    expect(selected).toMatch(/data-action="toggle-selected-up-next"[^>]*data-selected-chrome="none"/);
    expect(selected).not.toMatch(/data-action="toggle-selected-up-next"[^>]*disabled/);
    expect(selected).not.toMatch(/data-action="open-selected-ticket-actions"[^>]*disabled/);
  });

  it('disables the selected-ticket Up Next toggle and its overflow entry with the provider reason (HS2-Y32T8A)', () => {
    const reason = 'One or more selected ticket providers do not support Up Next.',
      markup = String(
        WorkspaceHeader({
          projectName: 'Hot Sheet 2',
          mode: 'list',
          selectedTicketCount: 2,
          selectedTicketsUpNextEligible: true,
          selectedTicketsUpNextDisabledReason: reason,
        }),
      );
    expect(markup).toMatch(/<button[^>]*disabled[^>]*data-action="toggle-selected-up-next"[^>]*title="[^"]*Up Next\."/);
    expect(markup).toContain(`title="${reason}"`);
    expect(markup).toMatch(/data-workspace-overflow-action="toggle-selected-up-next"/);
    expect(markup).not.toMatch(/data-action="open-selected-ticket-actions"[^>]*disabled/);
  });

  it.each([
    [[], 'none'],
    [[false], 'none'],
    [[true], 'all'],
    [[false, true], 'mixed'],
    [[true, true], 'all'],
    [[false, false], 'none'],
  ] satisfies Array<[boolean[], WorkspaceUpNextState]>)('projects Up Next selection %j as %s', (values, state) => {
    expect(workspaceUpNextState(values)).toBe(state);
    const markup = String(
      WorkspaceHeader({
        projectName: 'Demo',
        mode: 'list',
        selectedTicketCount: values.length,
        selectedTicketsUpNext: state,
        selectedTicketsUpNextEligible: values.length > 0,
      }),
    );
    expect(markup).toContain(`aria-pressed="${state === 'mixed' ? 'mixed' : String(state === 'all')}"`);
    expect(markup.match(new RegExp(`data-up-next-state="${state}"`, 'g'))).toHaveLength(2);
    // One outline per star in every state, plus a yellow fill layer (half when mixed) under it (HS2-YVH2JT).
    expect(markup.match(/workspace-header__up-next-outline/g) ?? []).toHaveLength(2);
    expect(markup.match(/workspace-header__up-next-fill/g) ?? []).toHaveLength(state === 'none' ? 0 : 2);
    expect(markup.match(/data-fill="half"/g) ?? []).toHaveLength(state === 'mixed' ? 2 : 0);
    expect(markup.match(/data-lucide="star"[^>]*fill="currentColor"/g) ?? []).toHaveLength(state === 'none' ? 0 : 2);
    const utility = markup.slice(
      markup.indexOf('workspace-header__utility-group'),
      markup.indexOf('ticket-search-field'),
    );
    expect(utility).not.toContain('wa-button');
    expect(utility.match(/<button /g)).toHaveLength(2);
  });

  it.each([
    { selectedTicketsUpNextEligible: false, selectedTicketsMutable: true },
    { selectedTicketsUpNextEligible: true, selectedTicketsMutable: false },
  ])('preserves eligibility and provider capability guards: %j', (guards) => {
    const markup = String(WorkspaceHeader({ projectName: 'Demo', mode: 'list', selectedTicketCount: 1, ...guards }));
    expect(markup).toMatch(/<button[^>]*disabled[^>]*data-action="toggle-selected-up-next"/);
    expect(markup).toMatch(
      /<button[^>]*data-workspace-overflow-action="toggle-selected-up-next"[^>]*class="kui-popup-menu__item"[^>]*aria-disabled="true"/,
    );
  });

  it('keeps selected-ticket menus available for copying read-only tickets', () => {
    const markup = String(
      WorkspaceHeader({ projectName: 'Demo', mode: 'list', selectedTicketCount: 2, selectedTicketsMutable: false }),
    );
    expect(markup).not.toMatch(/<button[^>]*disabled[^>]*data-action="open-selected-ticket-actions"/);
    const overflowAction = markup.match(
      /<button[^>]*data-workspace-overflow-action="open-selected-ticket-actions"[^>]*>/,
    )?.[0];
    expect(overflowAction).toContain('class="kui-popup-menu__item"');
    expect(overflowAction).not.toContain('aria-disabled="true"');
  });

  it('omits every project control for global shell modes', () => {
    const markup = String(WorkspaceHeader({ projectName: 'Terminals', mode: 'list', controlsVisible: false }));
    expect(markup).toMatch(/^<header class="kui-toolbar workspace-header" data-component="toolbar"/);
    expect(markup).toContain('<div class="kui-toolbar__trailing" data-toolbar-zone="trailing"></div>');
    expect(markup).not.toContain('toolbar-control-group');
    expect(markup).not.toContain('Search tickets');
  });

  it('relocates every progressively hidden command into the responsive overflow', () => {
    const markup = String(
      WorkspaceHeader({
        projectName: 'Hot Sheet 2',
        mode: 'board',
        sort: 'priority',
        sortDirection: 'descending',
        notificationCount: 7,
        selectedTicketCount: 2,
        selectedTicketsUpNext: 'all',
        selectedTicketsUpNextEligible: true,
      }),
    );
    expect(markup).toContain('kui-popup-menu__label">More Workspace Controls</span>');
    // PopupMenu items carry the app's routing and state as data attributes (HS2-CSRJ9Y).
    expect(markup).toContain(
      'data-workspace-overflow-kind="utility" data-workspace-overflow-action="toggle-selected-up-next" data-workspace-overflow-state="all"',
    );
    expect(markup).toContain(
      'data-workspace-overflow-kind="utility" data-workspace-overflow-action="open-selected-ticket-actions"',
    );
    expect(markup).toContain('data-workspace-overflow-action="set-workspace-sort" data-workspace-sort="priority"');
    expect(markup).not.toContain('data-workspace-sort="status"');
    expect(markup).toContain(
      'data-workspace-overflow-kind="search" data-workspace-overflow-action="open-workspace-search"',
    );
    expect(markup).toContain('data-view-mode="notifications"');
    expect(markup).toContain('Show Notifications (7 pending)');
    const controlsCss = readFileSync(resolve(import.meta.dirname, 'workspace-controls.css'), 'utf8');
    // Kerf's icon-only trigger owns its width and centers it in the single group (HS2-06GDW3,
    // KF-Y3YZBE fixed in 5.0.0-beta.51), so the app sets neither a width nor a centering workaround.
    expect(controlsCss).not.toContain('.workspace-header__sort {');
    expect(controlsCss).not.toContain('KF-Y3YZBE');
    // The single sort group owns the pill; its nested trigger stays transparent so it does not
    // draw a second, shorter pill that pokes out of the group's rounding (HS2-W3VD53).
    expect(controlsCss).not.toContain('.workspace-header__sort::part(');
    // The focus ring is a single pill on the group (following its radius), not a mismatched ring on
    // the smaller inner combobox (HS2-M1DF1D).
    // The group's own pill shape (`shape="pill"`) carries the ring radius; no app radius rule.
    expect(markup).toMatch(/workspace-header__sort-group[^>]*data-shape="pill"/);
    expect(controlsCss).not.toMatch(/\.workspace-header__sort-group \{[^}]*border-radius/);
    // Kerf paints the pill ring (`focusRing="outline"`); the app draws no ring of its own.
    expect(markup).toMatch(/workspace-header__sort-group[^>]*data-focus-ring="outline"/);
    expect(controlsCss).not.toContain('.workspace-header__sort-group:focus-within');
    // HS2-BV9PCH: the caret-free PopupMenu, nested in the single group, hands its focus ring to the
    // group (`focusRingOwner="group"`, KF-MV6ZJN), so only the outer pill paints a ring.
    expect(markup).toMatch(/workspace-header__sort-group"[^>]*data-nested-dropdown="true"/);
    expect(markup).toMatch(
      /data-workspace-sort-menu="true"[^>]*class="kui-popup-menu"[^>]*data-focus-ring-owner="group"><button[^>]*class="kui-popup-menu__trigger"/,
    );
    expect(markup).not.toContain('kui-popup-menu__caret');
    expect(markup).not.toContain('name="workspace-sort"');
    // The retired Select needs no selected-value color, and the app styles no Kerf part.
    expect(controlsCss).not.toContain('--kui-select-selected-color');
    expect(controlsCss).not.toContain('.kui-');
    // Kerf applies strict Toolbar content-width thresholds; the rail's More menu starts hidden
    // and appears when measured open search needs other controls to yield (HS2-HH1F6P).
    expect(controlsCss).not.toContain('@container kui-toolbar');
    expect(markup).toMatch(/view-mode-switcher"[^>]*data-hide-below="176px"/);
    expect(markup).toMatch(/workspace-header__sort-group"[^>]*data-hide-below="416px"/);
    expect(markup).toMatch(/workspace-header__utility-group"[^>]*data-hide-below="480px"/);
    expect(markup).toMatch(/workspace-header__overflow-group"[^>]*data-show-below="480px"/);
    const railMarkup = String(
      WorkspaceControls({ mode: 'list', presentation: 'rail', sort: 'updated', sortDirection: 'descending' }),
    );
    for (const group of ['view-mode-switcher', 'workspace-header__sort-group', 'workspace-header__utility-group'])
      expect(railMarkup).toContain(`${group} ${group}--rail`);
    expect(railMarkup).toMatch(/workspace-header__overflow-group"[^>]*data-show-below="0px"/);
    expect(railMarkup).not.toContain('data-hide-below');
    expect(markup).not.toContain('--rail');
    // Both toolbars keep Kerf's shrinkable inline search; the rail view always fills its row.
    expect(railMarkup).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-sizing="content"/);
    expect(markup).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-content="search"/);
    // The rail's view switcher fills its own row through Kerf's `sizing="fill"`.
    expect(railMarkup).toMatch(/view-mode-switcher view-mode-switcher--rail"[^>]*data-sizing="fill"/);
    expect(railMarkup).toContain('class="workspace-header__search-actions" data-presentation="rail"');
    expect(String(WorkspaceControls({ mode: 'list', presentation: 'rail', searchOpen: true }))).toMatch(
      /view-mode-switcher view-mode-switcher--rail"[^>]*data-sizing="fill"/,
    );
    // Transition matrix for the yield state: closed -> open -> closed again, toolbar and rail. The
    // header's groups always opt into Kerf's yield, which acts only while a sibling is expanded, so
    // the search's own expanded state is the single source of truth.
    const groups = ['view-mode-switcher', 'workspace-header__sort-group', 'workspace-header__utility-group'];
    const yieldsIn = (html: string, group: string) =>
      new RegExp(`class="kui-toolbar-control-group ${group}"[^>]*data-visibility="yield-to-expanded-sibling"`).test(
        html,
      );
    const closedMarkup = String(WorkspaceControls({ mode: 'list', searchOpen: false }));
    const openMarkup = String(WorkspaceControls({ mode: 'list', searchOpen: true }));
    for (const group of groups) {
      expect(yieldsIn(closedMarkup, group)).toBe(true);
      expect(yieldsIn(openMarkup, group)).toBe(true);
    }
    expect(yieldsIn(closedMarkup, 'workspace-header__overflow-group')).toBe(false);
    expect(yieldsIn(openMarkup, 'workspace-header__overflow-group')).toBe(false);
    expect(closedMarkup).toMatch(/class="kui-toolbar-control-group ticket-search-field"(?=[^>]*data-expanded="false")/);
    expect(openMarkup).toMatch(/class="kui-toolbar-control-group ticket-search-field"(?=[^>]*data-expanded="true")/);
    expect(String(WorkspaceControls({ mode: 'list', searchOpen: false }))).toBe(closedMarkup);
    // The rail never yields; it wraps its groups onto rows instead (HS2-K9KWJJ).
    const railOpen = String(WorkspaceControls({ mode: 'list', presentation: 'rail', searchOpen: true }));
    expect(railOpen).not.toContain('yield-to-expanded-sibling');
    expect(railOpen).not.toContain('--yield');
    expect(railOpen).toMatch(/class="kui-toolbar-control-group ticket-search-field"[^>]*data-expanded="true"/);
    expect(controlsCss).not.toContainSource('.workspace-header__sort-group { display: none; }');
    // An open search hides its sibling groups through Kerf's yield visibility, never through app
    // modifiers, by reading the search field's rendered state, or by styling it from this stylesheet
    // (HS2-0SARDD, HS2-8FS5BJ, HS2-DAMHD1).
    expect(controlsCss).not.toContain('--yield');
    expect(controlsCss).not.toContain('view-mode-switcher--rail');
    expect(controlsCss).not.toContain('ticket-search-field');
    expect(controlsCss).not.toContain('.workspace-header__identity {');
  });
});

describe('TicketViewAction settings actions', () => {
  it('renders Ticket sources as one brand "+ Data Source…" pill that opens the source dialog (HS2-G9J35B)', () => {
    const markup = String(TicketViewAction({ action: { kind: 'add-data-source' } }));
    expect(markup).toMatch(
      /<button[^>]*data-tone="brand"[^>]*data-shape="pill"[^>]*data-action="open-provider-dialog"/,
    );
    expect(markup).toContain('plus');
    expect(markup).toContain('Data Source…');
  });
  it('renders Commands as an outlined Add group… pill then a brand Add command… pill (HS2-YKB7HS)', () => {
    const markup = String(TicketViewAction({ action: { kind: 'command-settings' } }));
    const group = markup.indexOf('data-action="add-command-group"'),
      command = markup.indexOf('data-action="add-command-setting"');
    expect(group).toBeGreaterThan(-1);
    expect(command).toBeGreaterThan(group);
    expect(markup).toMatch(
      /<button[^>]*data-emphasis="secondary"[^>]*data-shape="pill"[^>]*data-action="add-command-group"/,
    );
    expect(markup).toMatch(/<button[^>]*data-tone="brand"[^>]*data-shape="pill"[^>]*data-action="add-command-setting"/);
    expect(markup).toContain('Add group…');
    expect(markup).toContain('Add command…');
  });
  it('uses small pills with shorter labels in the narrow page header (HS2-YKB7HS)', () => {
    const markup = String(TicketViewAction({ action: { kind: 'command-settings', size: 'compact' } }));
    expect(markup).toMatch(/data-size="compact"[^>]*title="Add a command group"[^]*Group…/);
    expect(markup).toMatch(/data-size="compact"[^>]*title="Add a custom command"[^]*Command…/);
    expect(markup).not.toContain('Add group…');
  });
  it('disables both actions until the project has loaded its command settings (HS2-A6K8D5)', () => {
    const disabled = (markup: string) =>
      ['add-command-group', 'add-command-setting'].map((action) =>
        new RegExp(
          `<button[^>]*\\bdisabled\\b[^>]*data-action="${action}"|<button[^>]*data-action="${action}"[^>]*\\bdisabled\\b`,
        ).test(markup),
      );
    expect(disabled(String(TicketViewAction({ action: { kind: 'command-settings', ready: false } })))).toEqual([
      true,
      true,
    ]);
    expect(disabled(String(TicketViewAction({ action: { kind: 'command-settings', ready: true } })))).toEqual([
      false,
      false,
    ]);
  });
});
