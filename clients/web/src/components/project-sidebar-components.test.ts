import { readFileSync } from 'node:fs';

import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Archive, Plus } from 'lucide';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { CommandNavigation, isCommandNavigationIcon } from './command-navigation';
import { DriveControl } from './drive-control';
import { ProjectSidebar } from './project-sidebar';
import { aggregateAlignedChartValues, chartDomainMaximum, ProjectSummary } from './project-summary';
import { RepositorySummary } from './repository-summary';
import { SavedViewContextMenu } from './saved-view-context-menu';
import { ViewNavigation } from './view-navigation';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

describe('ProjectSidebar component slice', () => {
  it('uses one stable menu-item grid for icon, label, trailing content, and selection', () => {
    const markup = String(
      ListItem({
        action: 'select',
        itemId: 'archive',
        selected: true,
        icon: LucideIcon({ icon: Archive, name: 'archive' }),
        label: 'Archive',
        trailing: '241' as never,
      }),
    );
    expect(markup).toContain('data-component="list-item"');
    expect(markup).toContain('data-item-id="archive"');
    expect(markup).toContain('aria-current="page"');
    expect(markup).toContain('list-item__icon');
    expect(markup).toContain('list-item__label');
    expect(markup).toContain('list-item__trailing');
  });

  it('shares one menu-header contract for action and toggle groups', () => {
    const icon = LucideIcon({ icon: Plus, name: 'plus' });
    const action = String(ListHeader({ label: 'Views', action: 'add', actionLabel: 'Add view', actionIcon: icon }));
    const toggle = String(
      ListHeader({ label: 'Commands', action: 'toggle', actionIcon: icon, expanded: false, toggle: true }),
    );
    expect(action).toContain('data-component="list-header"');
    expect(action).toContain('aria-label="Add view"');
    const popoverAction = String(
      ListHeader({
        label: 'Tags',
        action: 'add',
        actionLabel: 'Add tag',
        actionIcon: icon,
        triggerAttributes: { popoverTarget: 'tag-popover', 'aria-haspopup': 'dialog', 'aria-controls': 'tag-popover' },
      }),
    );
    expect(popoverAction).toContain('popoverTarget="tag-popover"');
    expect(popoverAction).toContain('aria-haspopup="dialog"');
    expect(popoverAction).toContain('aria-controls="tag-popover"');
    expect(toggle).toContain('aria-expanded="false"');
    const disabled = String(
      ListHeader({
        label: 'Views',
        action: 'add',
        actionLabel: 'Add view',
        actionIcon: icon,
        actionDisabled: true,
        disabledReason: 'Not available yet.',
      }),
    );
    expect(disabled).toContain('disabled');
    expect(disabled).toContain('title="Not available yet."');
  });
  it('derives project progress bars and accessible summary text from props', () => {
    const markup = String(ProjectSummary({ completedToday: 8, inProgress: 2, trend: [1, 4], projectId: 'demo' }));
    expect(markup).not.toContain('coverage');
    expect(markup).not.toContain('project-summary__coverage');
    expect(markup).toContain('Tickets completed over the last 2 days: 1, 4');
    expect(markup).toContain('8 completed today');
    expect(markup).toContain('2 in progress');
    expect(markup).toContain('data-action="open-project-stats"');
    expect(markup).toContain('data-project-id="demo"');
    expect(markup).toContain('aria-label="Open project statistics: 8 completed today, 2 in progress"');
    expect(markup).toContain('aria-pressed="false"');
    expect(String(ProjectSummary({ completedToday: 8, inProgress: 2, trend: [1, 4], pressed: true }))).toContain(
      'aria-pressed="true"',
    );
    expect(markup.match(/data-bar=/g)).toHaveLength(2);
    const partial = String(ProjectSummary({ completedToday: 8, inProgress: 2, trend: [1, 4], partial: true }));
    // Lower bounds stay in the accessible name only; the visible counts carry no glyph (HS2-521WNH).
    expect(partial).toContain('>8 completed today');
    expect(partial).not.toContain('≥');
    expect(partial).toContain('at least 8 completed today');
  });

  it('uses an explicit shared chart domain without allowing bars to overflow it', () => {
    const shared = String(ProjectSummary({ completedToday: 4, inProgress: 1, trend: [1, 4], chartMaximum: 8 }));
    expect(shared).toContain('data-chart-maximum="8"');
    expect(shared).toContain('--bar-height:13%');
    expect(shared).toContain('--bar-height:50%');
    const undersized = String(ProjectSummary({ completedToday: 9, inProgress: 1, trend: [9], chartMaximum: 4 }));
    expect(undersized).toContain('data-chart-maximum="9"');
    expect(undersized).toContain('--bar-height:100%');
  });

  it('generalizes aligned aggregate domains across unequal chart series', () => {
    const aggregate = aggregateAlignedChartValues([[2, 1, 4], [3, 5], []]);
    expect(aggregate).toEqual([2, 4, 9]);
    expect(chartDomainMaximum(aggregate)).toBe(9);
    expect(chartDomainMaximum([], 0)).toBe(1);
  });

  it('renders zero-completion days as explicit baseline marks', () => {
    const markup = String(ProjectSummary({ completedToday: 1, inProgress: 0, trend: [0, 1] }));
    expect(markup).toContain('data-zero="true"');
    expect(markup).toContain('data-zero="false"');
  });

  it('aligns an aggregate background behind the project bars and describes both series', () => {
    const markup = String(
      ProjectSummary({ completedToday: 4, inProgress: 1, trend: [2, 4], backgroundTrend: [1, 3, 5], chartMaximum: 5 }),
    );
    expect(markup).toContain('data-chart-background="true"');
    expect(markup).toContain('Tickets completed over the last 3 days: 0, 2, 4. All projects: 1, 3, 5');
    expect(markup.match(/data-background-bar=/g)).toHaveLength(3);
    expect(markup.match(/data-bar=/g)).toHaveLength(3);
    expect(markup).toContain('data-background-bar="2" data-background-zero="false"');
    expect(markup).toContain('--bar-height:100%');
    const css = readFileSync(new URL('./project-summary.css', import.meta.url), 'utf8');
    expect(css).toMatch(
      /project-summary__bar-slot \{[^}]*min-width: remify\(4\.8px\);[^}]*max-width: remify\(14\.4px\);[^}]*flex: 1 1 remify\(14\.4px\)/,
    );
  });

  it('scales each project fill as a proportion of its aggregate background without clamping a small fill up toward the whole bar (HS2-C9JM65)', () => {
    // Day 1: project 4 of aggregate 9; day 2: project 1 of aggregate 9; the tallest aggregate day is 9.
    const markup = String(
      ProjectSummary({ completedToday: 1, inProgress: 0, trend: [4, 1], backgroundTrend: [9, 9], chartMaximum: 9 }),
    );
    // The gray aggregate bars fill the domain (100%) on both days.
    expect(markup.match(/data-background-bar="\d" data-background-zero="false"/g)).toHaveLength(2);
    expect(markup).toContain('--bar-height:100%');
    // Fills are value/maximum: 44% and 11%. The 11% fill must stay proportional (an eleventh of the bar),
    // not be floored up to ~12% where a fraction would read as the whole aggregate bar.
    expect(markup).toContain('--bar-height:44%');
    expect(markup).toContain('--bar-height:11%');
    expect(markup).not.toContain('--bar-height:12%');
    // A small non-zero fill relies on a low min-height for visibility (not a large clamp).
    const css = readFileSync(new URL('./project-summary.css', import.meta.url), 'utf8');
    expect(css).toMatch(
      /project-summary__bar-background,\s*\.project-summary__bar-foreground \{[^}]*min-height: remify\(2px\)/,
    );
  });

  it('renders repository status as one discoverable action', () => {
    const markup = String(RepositorySummary({ branch: 'main', unpushed: 3, behind: 2, uncommitted: 1 }));
    expect(markup).toContain('Repository status for main: 3 ahead, 2 behind, 1 uncommitted, 0 conflicted');
    expect(markup).toContain('data-lucide="git-branch"');
    expect(markup).toContain('data-wrap="nowrap" style="color:var(--wa-color-brand-on-quiet)">main</span>');
    expect(markup).toContain('3 unpushed commits');
    expect(markup).toContain('2 commits behind');
    expect(markup).not.toContain('data-lucide="file-pen-line"');
  });

  it('makes repository failures and conflicts visible from the collapsed summary', () => {
    expect(String(RepositorySummary({ branch: 'main', unpushed: 0, uncommitted: 0, error: true }))).toContain(
      'data-state="error"',
    );
    expect(String(RepositorySummary({ branch: 'main', unpushed: 0, uncommitted: 0, conflicted: 2 }))).toContain(
      'data-state="conflicted"',
    );
  });

  it('projects current view, counts, and attention', () => {
    const markup = String(
      ViewNavigation({
        selectedId: 'all',
        items: [
          { id: 'all', label: 'All Tickets', count: 4, icon: 'all' },
          { id: 'review', label: 'Review', count: 2, attention: true, icon: 'needs-review' },
        ],
      }),
    );
    expect(markup.match(/class="view-navigation__count"/g)).toHaveLength(2);
    expect(markup).toContain('aria-current="page"');
    expect(markup).toContain('data-attention="true"');
    expect(markup).toContain('aria-label="Add view"');
    expect(markup).toMatch(/aria-current="page"[\s\S]*class="view-navigation__count"/);
    expect(markup).not.toContain('disabled');
    const searching = String(
      ViewNavigation({
        selectedId: 'all',
        items: [
          { id: 'all', label: 'Queue', countLoading: true, icon: 'all' },
          { id: 'archive', label: 'Archive', count: 3, searchCount: true, icon: 'archive' },
        ],
      }),
    );
    expect(searching).toContain('aria-label="Searching this view"');
    expect(searching).toContain('data-component="loading-spinner"');
    expect(searching).toContain('aria-label="3 search results"');
    expect(searching).toContain('data-lucide="search"');
    expect(searching).toMatch(/aria-label="3 search results"[^>]*>\s*<div class="kui-row" data-component="row"/);
    const custom = String(
      ViewNavigation({
        selectedId: 'custom:docs',
        items: [{ id: 'custom:docs', label: 'Needs docs', icon: 'custom', manageable: true }],
      }),
    );
    expect(custom).toContain('data-lucide="search"');
    expect(custom).toContain('aria-label="More Actions for Needs docs"');
    expect(custom).toContain('data-component="list-action-row"');
    expect(custom).toContain('data-action="open-saved-view-menu"');
    expect(custom).toContain('data-item-label="Needs docs"');
    expect(custom).not.toContain('aria-label="Rename Needs docs"');
    expect(custom).not.toContain('aria-label="Delete Needs docs"');
    const menu = String(SavedViewContextMenu({ id: 'custom:docs', label: 'Needs docs', x: 20, y: 30 }));
    expect(menu).toContain('aria-label="Needs docs View Actions"');
    expect(menu).toContain('data-action="edit-saved-view"');
    expect(menu).toContain('data-action="delete-saved-view"');
  });

  it('renders the ticket drop highlight from its prop so a re-render keeps it (HS2-G8EK08)', () => {
    const items = [
      { id: 'all', label: 'All Tickets', icon: 'all' as const },
      { id: 'backlog', label: 'Backlog', icon: 'backlog' as const },
      { id: 'errors', label: 'Ticket errors', icon: 'errors' as const },
    ];
    const idle = String(ViewNavigation({ selectedId: 'all', items }));
    expect(idle).toContain('data-ticket-drop-key="view:backlog"');
    expect(idle).not.toContain('data-dragging-ticket');
    expect(idle).not.toContain('data-state="drag-target"');
    const over = String(ViewNavigation({ selectedId: 'all', items, dropTargetId: 'backlog' }));
    expect(over.match(/<button[^>]*data-state="drag-target"[^>]*>/g)?.join('')).toContain('data-item-id="backlog"');
    expect(over.match(/data-dragging-ticket="true"/g)).toHaveLength(1);
    // A row that takes no ticket drop never shows the highlight.
    const errors = String(ViewNavigation({ selectedId: 'all', items, dropTargetId: 'errors' }));
    expect(errors).not.toContain('data-dragging-ticket');
    expect(errors).not.toContain('data-ticket-drop-key="view:errors"');
  });

  it('gives parsing errors a distinct shared navigation item', () => {
    const markup = String(
      ViewNavigation({
        selectedId: 'errors',
        items: [{ id: 'errors', label: 'Ticket errors', count: 2, attention: true, icon: 'errors' }],
      }),
    );
    // The danger tone rides on the app-owned row wrapper as ListItem tokens, not a ListItem class (HS2-QM0C3T).
    expect(markup).toContain('data-view-tone="danger"');
    expect(markup).not.toContain('menu-item--errors');
    expect(markup).toContain('data-lucide="file-warning"');
    expect(markup).toContain('aria-current="page"');
  });

  it('renders expanded command state and running presentation', () => {
    const markup = String(
      CommandNavigation({
        label: 'Commands',
        expanded: true,
        commands: [
          {
            id: 'test',
            label: 'Test',
            color: '#3b82f6',
            icon: 'test',
            group: 'Checks',
            running: true,
            lastRun: 'completed (exit 0)',
          },
        ],
      }),
    );
    expect(markup).toContain('aria-expanded="true"');
    expect(markup).toContain('Running Test');
    expect(markup).toContain('data-busy="true"');
    expect(markup).toContain('data-component="loading-spinner"');
    expect(markup).toContain('data-lucide="test-tube-2"');
    expect(markup).toContain('data-command-color="#3b82f6"');
    expect(markup).toContain('data-command-palette="blue"');
    expect(markup).toContain('data-command-group="Checks"');
    expect(markup).toContain('class="kui-list command-navigation__items"');
    expect(markup).toContain('data-scrollable="false"');
    expect(markup).toContain('data-action="toggle-command-section"');
    expect(markup).toContain('data-density="compact"');
    expect(markup).toContain('Last run: completed (exit 0). Press and hold for output.');
    const css = readFileSync(new URL('./command-navigation.css', import.meta.url), 'utf8');
    // The wrapper sets its palette color inline; no per-palette CSS rule (HS2-SAXCMZ).
    expect(markup).toContain('data-command-palette="blue" style="--command-color:var(--hs-command-blue)"');
    expect(css).not.toContain("[data-command-palette='blue']");
    // The row paints its own tones through Kerf's public ListItem tokens; no broad border-token
    // override and no wrapper fill (HS2-Z5YQWT).
    expect(css).toContainSource(
      ".command-navigation__command:not([data-command-palette='transparent']) { --kui-list-item-background: var(--command-color); --kui-list-item-border: transparent; --kui-list-item-hover-border: transparent; --kui-list-item-selected-border: transparent; --kui-list-item-color: var(--hs-command-on);",
    );
    // Every row, transparent included, drops the item's inline margin so transparent rows are not
    // inset from filled ones (HS2-F9JKMJ).
    expect(css).toMatch(/\.command-navigation__command \{\s*--kui-layout-inline-margin: 0;/);
    expect(css.match(/--kui-layout-inline-margin/g)).toHaveLength(1);
    expect(css).not.toContain('--kui-color-neutral-border-normal');
    expect(css).not.toContain('--kui-color-brand-border-quiet');
    expect(css).not.toMatch(/command-navigation__command:not\([^)]*\) \{[^}]*\n {2}background:/);
    // The app wrapper, not the Kerf ListItem root, carries the command class (KUI-L022).
    expect(markup).toContain(
      '<div class="command-navigation__command" data-command-palette="blue" style="--command-color:var(--hs-command-blue)"><button',
    );
    expect(markup).not.toContain('kui-list-item command-navigation__command');
  });

  it('shows half-opacity type icons for idle shell and AI commands', () => {
    const markup = String(
      CommandNavigation({
        label: 'Commands',
        expanded: true,
        commands: [
          { id: 'shell', label: 'Shell', color: 'blue', icon: 'build', kind: 'shell' },
          { id: 'ai', label: 'AI', color: 'purple', icon: 'send', kind: 'ai' },
        ],
      }),
    );
    expect(markup).toContain('aria-label="Shell Command"');
    expect(markup).toContain('data-lucide="square-terminal"');
    expect(markup).toContain('aria-label="AI command"');
    expect(markup).toContain('data-lucide="bot"');
    const css = readFileSync(new URL('./command-navigation.css', import.meta.url), 'utf8');
    expect(css).toMatchSource(/\.command-navigation__type \{[^}]*opacity: \.5/);
  });

  it('renders every configured HS1 command icon instead of replacing it by command kind', () => {
    const configured = [
      'send',
      'file-text',
      'arrow-left-right',
      'soap-dispenser-droplet',
      'circle-check-big',
      'balloon',
      'git-compare',
      'git-compare-arrows',
      'wand',
      'globe',
    ] as const;
    expect(configured.every(isCommandNavigationIcon)).toBe(true);
    const markup = String(
      CommandNavigation({
        label: 'Commands',
        expanded: true,
        commands: configured.map((icon, index) => ({ id: String(index), label: icon, color: 'blue', icon })),
      }),
    );
    for (const icon of configured) expect(markup).toContain(`data-lucide="${icon}"`);
  });

  it('collapses named command groups independently without hiding ungrouped commands', () => {
    const markup = String(
      CommandNavigation({
        label: 'Commands',
        expanded: true,
        collapsedGroups: ['Quality'],
        commands: [
          { id: 'test', label: 'Test', color: 'blue', icon: 'test', group: 'Quality' },
          { id: 'ship', label: 'Ship', color: 'purple', icon: 'send', group: 'Git' },
          { id: 'status', label: 'Status', color: 'green', icon: 'build' },
        ],
      }),
    );
    expect(markup).toMatch(/data-command-group="Quality"[^]*aria-expanded="false"/);
    expect(markup).toMatch(/data-command-group="Quality"[^]*data-size="xs"/);
    expect(markup).not.toContain('data-item-id="test"');
    expect(markup).toMatch(/data-command-group="Git"[^]*aria-expanded="true"/);
    expect(markup).toMatch(/data-command-group="Git"[^]*data-size="xs"/);
    expect(markup).toMatch(/data-component="list-header"[^]*data-size="sm"[^]*Commands/);
    expect(markup).toContain('data-item-id="ship"');
    expect(markup).toContain('data-item-id="status"');
    // Disclosure arrows reflect each header's state through Kerf's default DisclosureArrow
    // instead of a fixed chevron (HS2-DTJ5YZ).
    expect(markup).not.toContain('data-lucide="chevron-down"');
    expect(markup).toMatch(/data-command-group="Quality"[^]*--_kui-disclosure-arrow-rotation:0deg/);
    expect(markup).toMatch(/data-command-group="Git"[^]*--_kui-disclosure-arrow-rotation:90deg/);
  });

  it('renders a neutral or unrecognized command color as a transparent, unstyled button (HS2-ZQWQCM)', () => {
    const markup = String(
      CommandNavigation({
        label: 'Commands',
        expanded: true,
        commands: [{ id: 'custom', label: 'Custom', color: '#123456', icon: 'build' }],
      }),
    );
    expect(markup).toContain('data-command-color="transparent"');
    expect(markup).not.toContain('--command-color:'); // no color overrides are applied, so the default styling shows
  });

  it('changes drive action semantics with running state', () => {
    const idle = String(DriveControl({ running: false, tool: 'Codex', optionsOpen: true }));
    expect(idle).toContain('Drive with Codex');
    expect(idle).toContain('data-action="toggle-drive-options"');
    // A Kerf SplitButton on the success fill; the running workflow switches it to neutral (HS2-TQDZET).
    expect(idle).toMatch(
      /data-component="split-button"[^>]*data-tone="success"|data-tone="success"[^>]*data-component="split-button"/u,
    );
    expect(idle).toContain('aria-expanded="true"');
    const running = String(DriveControl({ running: true, tool: 'Codex' }));
    expect(running).toContain('Codex workflow is running');
    expect(running).toContain('data-tone="neutral"');
    expect(running).toContain('data-running="true"');
    const disabled = String(
      DriveControl({ running: true, tool: 'Codex', disabled: true, disabledReason: 'Cannot stop here.' }),
    );
    expect(disabled).toContain('disabled');
    expect(disabled).toContain('title="Cannot stop here."');
  });

  it('names the walked-to provider and says why in the tooltip, not the accessible name (HS2-99S0ME)', () => {
    const moved = String(
      DriveControl({ running: false, tool: 'Backup Agent', note: 'Refusing Agent is at its usage limit.' }),
    );
    expect(moved).toContain('>Drive with Backup Agent<');
    expect(moved).toContain('aria-label="Drive with Backup Agent"');
    expect(moved).toContain('title="Drive with Backup Agent. Refusing Agent is at its usage limit."');
    // Running and disabled states keep their own tooltips.
    expect(String(DriveControl({ running: true, tool: 'Backup Agent', note: 'x' }))).toContain(
      'title="Backup Agent workflow is running"',
    );
    expect(String(DriveControl({ running: false, tool: 'Codex' }))).toContain('title="Drive with Codex"');
  });

  it('composes the five sidebar boundaries without duplicating their markup', () => {
    const markup = String(
      ProjectSidebar({
        completedToday: 1,
        inProgress: 2,
        completionTrend: [0, 1],
        branch: 'main',
        unpushed: 0,
        uncommitted: 1,
        views: [{ id: 'all', label: 'All Tickets', icon: 'all' }],
        selectedViewId: 'all',
        commandGroupLabel: 'Commands',
        commands: [{ id: 'test', label: 'Test', color: '#3b82f6', icon: 'test' }],
        commandGroupExpanded: true,
        driveRunning: false,
        driveTool: 'codex',
        openCount: 7,
        upNextCount: 3,
        activeCount: 2,
      }),
    );
    for (const component of [
      'project-summary',
      'repository-summary',
      'view-navigation',
      'command-navigation',
      'drive-control',
    ])
      expect(markup).toContain(`data-component="${component}"`);
    // Kerf Text centers the work summary caption (HS2-TQDZET).
    const summary = markup.match(/<p[^>]*data-work-summary=""[^>]*>7 open, 3 up next, 2 active/u)?.[0] ?? '';
    expect(summary).toContain('data-component="text"');
    expect(summary).toContain('data-align="center"');
    expect(markup.indexOf('data-work-summary')).toBeLessThan(markup.indexOf('data-component="drive-control"'));
  });

  it('builds the sidebar on the unpadded kui-pane so children own their inset', () => {
    const markup = String(
      ProjectSidebar({
        completedToday: 1,
        inProgress: 2,
        completionTrend: [0, 1],
        branch: 'main',
        unpushed: 0,
        uncommitted: 1,
        views: [{ id: 'all', label: 'All Tickets', icon: 'all' }],
        selectedViewId: 'all',
        commandGroupLabel: 'Commands',
        commands: [],
        commandGroupExpanded: true,
        driveRunning: false,
        driveTool: 'codex',
        openCount: 7,
        upNextCount: 3,
        activeCount: 2,
        collapseControl: true,
      }),
    );
    // The Pane is the sidebar itself: its class is an app hook that no application rule styles
    // (KUI-L022), so the Workbench rail sees a Pane-only child and routes safe areas to it.
    expect(markup).toContain('class="kui-pane project-sidebar"');
    expect(markup).toContain('data-component="pane"');
    // The Pane owns the scrolling content and footer slots; Kerf Lists inside them lay out the parts
    // (HS2-302C76): the content's m gap and block inset, the summary's inline inset, and the footer inset.
    expect(markup).toContain('<section class="kui-pane__content kui-content" aria-label="Project sidebar">');
    expect(markup).toMatch(
      /aria-label="Project sidebar"><div class="kui-list" data-component="list"[^>]*data-control-insets="tb" style="--_kui-list-gap:var\(--kui-space-m\)">/,
    );
    expect(markup).toMatch(
      /<footer class="kui-pane__footer"[^>]*><div class="kui-list"[^>]*data-control-insets="trbl"/,
    );
    const css = readFileSync(new URL('./project-sidebar.css', import.meta.url), 'utf8');
    // The pane shell owns only card chrome; the sidebar styles no child component (HS2-4APEJP).
    expect(markup).toMatch(/data-control-insets="rl"[^>]*><button type="button" class="project-summary"/);
    expect(css).not.toMatch(/\.(project-summary|drive-control)\b/);
    expect(css).toMatch(/\.project-sidebar__drive-row \{[^}]*grid-template-columns: minmax\(0, 1fr\) auto/);
    // Kerf Text owns the work summary (HS2-TQDZET); the conversation toggle stays app-owned until
    // HS2-Q5ZZFF adopts a pressed Kerf Button (KF-HJD6XB).
    expect(css).not.toContain('.project-sidebar__work-summary');
    expect(css).toContain('.project-sidebar__conversation');
    // Kerf's Toolbar pins its zones to their columns, so the lone collapse control already sits at the
    // gutter; the app adds no rule on the pane header toolbar (HS2-PKPGGZ).
    expect(css).not.toContain('.kui-toolbar');
    expect(css).not.toMatch(/\.project-sidebar \{/);
  });

  it('HS2-4F4EBG keeps the Project Pane until an actual host report exists', () => {
    const common = {
      completedToday: 1,
      inProgress: 2,
      completionTrend: [0, 1],
      branch: 'main',
      unpushed: 0,
      uncommitted: 0,
      views: [],
      selectedViewId: 'all',
      commandGroupLabel: 'Commands',
      commands: [],
      commandGroupExpanded: true,
      driveRunning: false,
      driveTool: 'codex',
      openCount: 1,
      upNextCount: 1,
      activeCount: 1,
    };
    const withoutHost = String(
      ProjectSidebar({
        ...common,
        page: 'host-stats',
        live: {
          host: {
            hostName: 'Studio',
            hasReport: false,
            cpu: { status: 'unavailable' },
            memory: { status: 'unavailable' },
            cpuTrend: [],
          },
        },
      }),
    );
    expect(withoutHost).not.toContain('data-component="paged-view"');
    expect(withoutHost).toContain('data-host-resource-summary="compact"');
    const withHost = String(
      ProjectSidebar({
        ...common,
        page: 'host-stats',
        live: {
          callouts: [],
          hostIsRemote: false,
          expanded: false,
          host: {
            hostName: 'Studio',
            hasReport: true,
            report: { ageMs: 1_000, current: true },
            cpu: { status: 'live', percent: 42, valueText: '42%' },
            memory: { status: 'live', percent: 66, valueText: '66%' },
            cpuTrend: [],
          },
        },
      }),
    );
    expect(withHost).toContain('data-page="host-stats"');
    expect(withHost).toContain('data-paged-view-page="host-stats"');
    expect(withHost).toContain('data-host-resource-summary="compact"');
    expect(withHost).toContain('data-host-stats-page=""');
    expect(withHost).toContain('This computer · updated just now');
  });

  it('omits the command section when the project has no commands', () => {
    const markup = String(
      ProjectSidebar({
        completedToday: 0,
        inProgress: 0,
        completionTrend: [],
        branch: 'main',
        unpushed: 0,
        uncommitted: 0,
        views: [],
        selectedViewId: 'all',
        commandGroupLabel: 'Project commands',
        commands: [],
        commandGroupExpanded: true,
        driveRunning: false,
        driveTool: 'codex',
        openCount: 0,
        upNextCount: 0,
        activeCount: 0,
      }),
    );
    expect(markup).not.toContain('data-component="command-navigation"');
    expect(markup).not.toContain('Project commands');
  });

  it('offers split-button overrides and a separate chat before the workflow starts', () => {
    const base = {
      completedToday: 0,
      inProgress: 0,
      completionTrend: [],
      branch: 'main',
      unpushed: 0,
      uncommitted: 0,
      views: [],
      selectedViewId: 'all',
      commandGroupLabel: 'Commands',
      commands: [],
      commandGroupExpanded: true,
      driveRunning: false,
      driveTool: 'codex' as const,
      openCount: 0,
      upNextCount: 0,
      activeCount: 0,
    };
    const markup = String(ProjectSidebar(base));
    expect(markup).not.toContain('name="drive-tool"');
    expect(markup).toContain('Drive with Codex');
    expect(markup).toContain('Choose Drive Provider, Model, and Effort');
    expect(markup).toContain('data-component="button"');
    expect(markup).toContain('data-action="open-conversation"');
    expect(markup).toContain('aria-label="Open Codex Conversation"');
    expect(markup).toContain('title="Open chat without starting the Hot Sheet workflow"');
    expect(markup).toContain('aria-pressed="false"');
    expect(markup).not.toContain('project-sidebar__conversation"');
    expect(markup).not.toContain('aria-pressed="false" disabled');
    const opened = String(ProjectSidebar({ ...base, driveTool: 'claude', conversationOpen: true }));
    expect(opened).toContain('aria-label="Open Claude Conversation"');
    expect(opened).toContain('aria-pressed="true"');
    expect(String(ProjectSidebar({ ...base, conversationDisabled: true }))).toMatch(
      /data-action="open-conversation"[^>]*disabled/,
    );
    const options = String(
      ProjectSidebar({
        ...base,
        driveOptionsOpen: true,
        driveTools: [{ id: 'codex', display_name: 'Codex', models: [] }],
        driveSelection: { tool: 'codex' },
        driveDefaultSelection: { tool: 'codex' },
      }),
    );
    expect(options).toContain('aria-label="Drive Provider, Model, and Effort Options"');
    // Unread chat messages badge the chat toggle and join its accessible name (HS2-59CXAC).
    expect(markup).not.toContain('project-sidebar__conversation-badge');
    for (const [count, shown, label] of [
      [1, '1', '1 unread message'],
      [7, '7', '7 unread messages'],
      [120, '99+', '120 unread messages'],
    ] as const) {
      const badged = String(ProjectSidebar({ ...base, conversationUnread: count }));
      expect(badged).toContain(`aria-label="Open Codex Conversation, ${label}"`);
      expect(badged).toMatch(
        new RegExp(
          `data-unread-count="${count}"[\\s\\S]*data-component="badge"[\\s\\S]*>${shown.replace('+', '\\+')}<`,
        ),
      );
      expect(badged).toMatch(/data-component="badge"[^>]*aria-hidden="true"/);
    }
    expect(String(ProjectSidebar({ ...base, conversationUnread: 0 }))).not.toContain('data-unread-count');
    expect(readFileSync(new URL('./project-sidebar.css', import.meta.url), 'utf8')).toMatch(
      /\.project-sidebar__conversation-badge \{[^}]*position: absolute;[^}]*pointer-events: none;/,
    );
  });
});
