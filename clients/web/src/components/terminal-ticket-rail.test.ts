import { readFileSync } from 'node:fs';

import type { PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { describe, expect, it } from 'vitest';

import { defined } from '../test-defined';
import { terminalRailProjectMenuItems, TerminalTicketRail, terminalTicketRailPanel } from './terminal-ticket-rail';
import { ticketInspectorPanel } from './ticket-inspector';

describe('TerminalTicketRail', () => {
  const props = {
    projects: [
      { id: 'one', name: 'Project One' },
      { id: 'two', name: 'Project Two' },
    ],
    selectedProjectId: 'one',
    views: [
      { id: 'all', label: 'Queue' },
      { id: 'backlog', label: 'Backlog' },
    ],
    selectedViewId: 'all',
    controls: 'Controls' as never,
    content: 'Tickets' as never,
  };
  const detail = {
    key: 'ticket:HS2-TEST',
    parts: ticketInspectorPanel({
      slug: 'HS2-TEST',
      title: 'Pushed ticket',
      status: 'started',
      priority: 'default',
      category: 'task',
      tags: [],
      details: '',
    }),
  };
  it('starts on a compact project ticket surface whose project menu can grow to fit longer names', () => {
    const markup = String(TerminalTicketRail({ ...props, collapseControl: true }));
    expect(markup).toContain('data-component="nav-stack"');
    // The project switcher is a PopupMenu in a single nested-dropdown group (HS2-2609BW).
    expect(markup).toContain('data-terminal-rail-project="one"');
    expect(markup).toMatch(
      /data-component="toolbar-control-group"[^>]*data-content="text"[^>]*data-nested-dropdown="true"[^>]*><span data-terminal-rail-project="one"[^>]*data-component="popup-menu"/,
    );
    expect(markup).toContain('<span class="kui-popup-menu__text">Project One</span>');
    expect(markup).toContain('Project One');
    expect(markup).toContain('name="terminal-rail-view"');
    expect(markup).toContain('Queue');
    expect(markup).toContain('aria-label="Hide ticket rail"');
    expect(markup).toContain('data-action="toggle-ticket-inspector"');
    expect(markup).toContain('data-component="terminal-ticket-rail-list"');
    const viewSelect = markup.match(/<kui-select[^>]*name="terminal-rail-view"[^>]*>/)?.[0];
    expect(viewSelect).not.toContain('kui-select--fit-menu');
    // The view title is Kerf's title Select with an inset ring, not an app className hook (HS2-DAMHD1).
    expect(viewSelect).toContain('data-presentation="title"');
    expect(viewSelect).toContain('data-focus-ring-inset="true"');
    expect(viewSelect).toContain('terminal-ticket-rail__view');
    expect(viewSelect).toContain('data-trigger-max=""');
    expect(viewSelect).not.toContain('terminal-ticket-rail__view-select');
  });
  it('lists open projects directly and has no Minimized Projects item while none is minimized (HS2-2609BW)', () => {
    const items = terminalRailProjectMenuItems(props.projects, 'two');
    expect(items).toEqual([
      {
        label: 'Project One',
        checked: false,
        action: 'select-terminal-rail-project',
        attributes: { 'data-project-id': 'one' },
      },
      {
        label: 'Project Two',
        checked: true,
        action: 'select-terminal-rail-project',
        attributes: { 'data-project-id': 'two' },
      },
    ]);
    expect(terminalRailProjectMenuItems([], '')).toEqual([]);
    expect(String(TerminalTicketRail(props))).not.toContain('Minimized Projects');
  });
  it('moves minimized projects into a final Minimized Projects submenu drawn like Restore Project rows (HS2-2609BW)', () => {
    const projects = [...props.projects, { id: 'three', name: 'Project Three' }, { id: 'four', name: 'Project Four' }],
      minimized = [
        { id: 'three', name: 'Project Three', location: 'local' as const, upNextCount: 2 },
        { id: 'four', name: 'Project Four', location: 'remote' as const, description: 'Host B' },
      ];
    const items = terminalRailProjectMenuItems(projects, 'one', minimized);
    expect(items.map((item) => ('label' in item ? item.label : item.kind))).toEqual([
      'Project One',
      'Project Two',
      'divider',
      'Minimized Projects',
    ]);
    const group = items.at(-1)!;
    if (!('submenu' in group) || !group.submenu) throw new Error('missing submenu');
    expect(group.checked).toBe(false);
    expect(group.action).toBeUndefined();
    expect(group.submenu.map((item) => ('label' in item ? item.label : item.kind))).toEqual([
      'Project Three',
      'Project Four',
    ]);
    const [three, four] = group.submenu as PopupMenuItem[];
    // Each row switches the rail; it keeps the shared row's project id, location icon and status.
    expect(three).toMatchObject({
      action: 'select-terminal-rail-project',
      checked: false,
      attributes: { 'data-project-id': 'three', 'data-location': 'local' },
    });
    expect(String(defined(three).details)).toContain('data-up-next-count="2"');
    expect(String(defined(four).icon)).toContain('data-lucide="cloud"');
    expect(four?.description).toBe('Host B');
    // A minimized project the rail already shows is the checked row, and its group is checked too.
    const showing = terminalRailProjectMenuItems(projects, 'four', minimized),
      showingGroup = showing.at(-1)!;
    if (!('submenu' in showingGroup) || !showingGroup.submenu) throw new Error('missing submenu');
    expect(showingGroup.checked).toBe(true);
    expect(showingGroup.submenu.map((item) => 'checked' in item && item.checked)).toEqual([false, true]);
    // With every project minimized there is no leading divider.
    expect(
      terminalRailProjectMenuItems(projects.slice(2), 'three', minimized).map((item) => item.kind ?? 'item'),
    ).toEqual(['item']);
    const markup = String(TerminalTicketRail({ ...props, projects, minimizedProjects: minimized }));
    expect(markup).toContain('Minimized Projects');
    expect(markup).toContain('data-rail-minimized-projects="true"');
  });
  it('is a Workbench navigation panel whose root view lists tickets under its pinned controls (HS2-FY06N4)', () => {
    const parts = terminalTicketRailPanel(props);
    expect(parts.toggle).toEqual({ action: 'toggle-ticket-inspector', name: 'ticket rail' });
    expect(parts.navStack.backLabel).toBe('Back to ticket list');
    expect(parts.navStack.toolbarConfig?.centerAlign).toBeUndefined();
    expect(parts.navStack.views.map((view) => view.key)).toEqual(['root']);
    const [root] = parts.navStack.views;
    // The project selector is the root view's toolbar group, ahead of the panel's standard toggle.
    expect(String(defined(root).toolbar?.leading)).toContain('data-terminal-rail-project="one"');
    expect(String(defined(root).header)).toContain('class="kui-toolbar terminal-ticket-rail__controls"');
    expect(String(defined(root).header)).toContain('name="terminal-rail-view"');
    // The sidebar keeps its normal surface, not the sunken work surface (HS2-ZJX00P), and the Pane
    // still draws the one line under the pinned header.
    expect(root?.pane?.appearance).toBeUndefined();
    expect(root?.pane?.chromeDividers).toBe('always');
    // The Pane's header line is the only line under the pinned header; the stack's chrome
    // separator under the project toolbar doubled it (HS2-VYJQZV).
    expect(parts.navStack.separator).toBe('hidden');
    expect(String(defined(root).content)).toContain('Tickets');
    expect(String(defined(root).content)).not.toContain('data-terminal-rail-project');
  });
  it('shows the search scope control in the rail and names All Tickets while expanded (HS2-5WXA6W)', () => {
    const view = terminalTicketRailPanel({ ...props, searchScope: { allTickets: false, viewLabel: 'Queue' } });
    expect(String(defined(view.navStack.views[0]).header)).toContain('name="terminal-rail-view"');
    expect(String(defined(view.navStack.views[0]).content)).toContain('aria-label="Search Scope"');
    expect(String(defined(view.navStack.views[0]).content)).toContain('aria-pressed="false"');

    const all = terminalTicketRailPanel({ ...props, searchScope: { allTickets: true, viewLabel: 'Queue' } });
    expect(String(defined(all.navStack.views[0]).header)).toContain('All Tickets');
    expect(String(defined(all.navStack.views[0]).header)).not.toContain('name="terminal-rail-view"');
    expect(String(defined(all.navStack.views[0]).content)).toContain('aria-pressed="true"');
  });
  it('pushes the ticket detail as one toolbar row with its pinned header and scrolling body (HS2-FY06N4)', () => {
    const parts = terminalTicketRailPanel({ ...props, detail });
    expect(parts.navStack.views.map((view) => view.key)).toEqual(['root', 'ticket:HS2-TEST']);
    const pushed = defined(parts.navStack.views[1]);
    // Kerf renders the back control first and the panel toggle last; the view adds the ticket
    // number (centered) and its actions — no second toolbar and no hand-made back button.
    expect(String(pushed.toolbar?.leading)).toContain('data-action="copy-ticket-slug"');
    expect(String(pushed.toolbar?.trailing)).toContain('data-action="open-ticket-reader"');
    expect(String(pushed.header)).toContain('data-component="ticket-inspector-header"');
    expect(String(pushed.header)).toContain('Pushed ticket');
    expect(String(pushed.content)).toContain('data-component="ticket-inspector-body"');
    const markup = String(TerminalTicketRail({ ...props, detail, collapseControl: true }));
    expect(markup).toContain('data-nav-back');
    expect(markup).toContain('aria-label="Back to ticket list"');
    expect(markup).not.toContain('terminal-ticket-rail__back');
    expect(markup.match(/data-component="toolbar" /g)?.length).toBeGreaterThan(0);
  });
  it('keeps open search in the controls row and centers the ticket header independently', () => {
    const css = readFileSync(new URL('./terminal-ticket-rail.css', import.meta.url), 'utf8'),
      source = readFileSync(new URL('./terminal-ticket-rail.tsx', import.meta.url), 'utf8');
    // The controls fill the Toolbar's leading zone, so they start at the chrome's inline inset
    // (HS2-5BE8NE); a wrapper wraps the closed full-width view group without leaving a
    // content-width control island at the right (HS2-JJ6ZE1).
    expect(source).toMatch(
      /<Toolbar\s+className="terminal-ticket-rail__controls"[^>]*responsive="none"\s+leading=\{\s*<Row wrap flex className="terminal-ticket-rail__groups">\s*\{controls\}\s*<\/Row>\s*\}/,
    );
    expect(source).not.toMatch(/terminal-ticket-rail__controls"[^/]*center=/);
    expect(css).not.toMatch(/__controls \{/);
    expect(css).not.toMatch(/__controls[^{]*\{[^}]*grid-(?:column|row)/);
    // The composed groups take their rail presentation through their own props; this stylesheet
    // styles no other component.
    expect(css).not.toContain('view-mode-switcher');
    expect(css).not.toContain('ticket-search-field');
    expect(css).not.toContain('quick-ticket-composer');
    expect(css).not.toContain('notification-center');
    expect(css).not.toContain('.kui-');
    const controlsCss = readFileSync(new URL('./workspace-controls.css', import.meta.url), 'utf8'),
      searchCss = readFileSync(new URL('./ticket-search-field.css', import.meta.url), 'utf8');
    expect(controlsCss).not.toContain('view-mode-switcher--rail');
    expect(searchCss).not.toContain('ticket-search-field--row');
    expect(css).not.toMatch(/ticket-inspector__header > \.kui-toolbar \{[^}]*padding-left/);
    // Kerf beta.62 balances the toolbar tracks itself (`centerAlign="balanced"`).
    expect(css).not.toContain('ticket-inspector__header > .kui-toolbar');
    expect(css).not.toContain('.kui-toolbar-text');
    // Kerf's NavStack renders the back control; the app styles none of its own (HS2-FY06N4).
    expect(css).not.toContain('terminal-ticket-rail__back');
  });
  it('uses the canonical compact-rail spacing while retaining control and transition geometry', () => {
    const css = readFileSync(new URL('./terminal-ticket-rail.css', import.meta.url), 'utf8');
    expect(css).not.toContain('--wa-space-');
    // The project switcher is a PopupMenu at Kerf's own toolbar styling; the app styles none of it (HS2-2609BW).
    expect(css).not.toContain('__project');
    expect(css).not.toContain('--kui-toolbar-trailing-justify-self');
    expect(css).not.toMatch(/__project \{[^}]*\b(padding|min-height|height):/);
    expect(css).not.toContain('.kui-select__custom-selected');
    expect(css).not.toMatch(/\.kui-select \{/);
    expect(css).not.toMatch(/__project \.kui-toolbar__/);
    // The controls Toolbar keeps Kerf's own inset; the app adds no rule on that toolbar root (HS2-K9KWJJ).
    expect(css).not.toMatch(/__controls \{/);
    // The Pane's header divider draws the line under the heading; the heading Toolbar adds none (HS2-2703EK).
    expect(css).not.toContain('__heading');
    expect(css).not.toContain('--kui-sunken-panel-radius');
    // The rail search's row entrance is Kerf's stacked fill-search motion (KF-XFPJSY, HS2-DAMHD1).
    expect(readFileSync(new URL('./ticket-search-field.css', import.meta.url), 'utf8')).not.toContain('translateY');
    // The view-title Select's 36px geometry and inset focus ring are Kerf's `presentation="title"` and
    // `focusRingInset` (KF-PZ23ZP, HS2-DAMHD1); this module styles no Select part.
    expect(css).not.toContain('::part(');
    expect(css).not.toContain('view-select');
    expect(css).not.toMatch(/__heading \{[^}]*min-height/);
  });
  it('separates the heading from the ticket scroller and preserves the shared compact launcher', () => {
    const css = readFileSync(new URL('./terminal-ticket-rail.css', import.meta.url), 'utf8'),
      markup = String(
        TerminalTicketRail({ ...props, action: { kind: 'new-ticket', label: 'Ticket…', size: 'compact' } }),
      ),
      heading = markup.match(/<header class="kui-toolbar terminal-ticket-rail__heading"[\s\S]*?<\/header>/)![0];
    // One line separates the heading from the tickets: the Pane header's, not a second toolbar
    // divider stacked on it (HS2-2703EK).
    expect(heading).not.toContain('divider-sides="b"');
    // The rail asks the launcher for its compact size instead of restyling it (HS2-8FS5BJ).
    expect(heading).toContain('class="quick-ticket-composer__launcher" data-size="compact"');
    expect(css).not.toContain('quick-ticket-composer');
    expect(heading).toContain('Ticket…');
    expect(heading).not.toContain('kui-toolbar-control-group');
  });
  it('lets the NavStack view own vertical scrolling instead of an app scroller (HS2-FY06N4)', () => {
    const css = readFileSync(new URL('./terminal-ticket-rail.css', import.meta.url), 'utf8');
    expect(css).not.toContain('__content');
    expect(css).not.toContain('content-transition');
    expect(css).not.toContain('__back');
  });
});
