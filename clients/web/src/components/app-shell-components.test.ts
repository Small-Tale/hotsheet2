import { readFileSync } from 'node:fs';

import { clampRegionSize, ResizableRegion, resizeRegionFromPointer } from '@kerfjs/ui/resizable-region';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import {
  addDemoProject,
  closeProjectTab,
  projectTabs,
  resizeDemoCollapsed,
  resizeDemoWidth,
  selectProjectTab,
  setRegionSize,
  shellMode,
  shellStatsProjectName,
} from '../ux-demo/app-shell-demo';
import { WORKSPACE_TOOLBAR_LABEL } from '../workspace-toolbar-visibility';
import { AppShell } from './app-shell';
import { AppTabContextMenu } from './app-tab-context-menu';
import { ConnectionStateBanner } from './connection-state-banner';
import { MainShell } from './main-shell';
import {
  PROJECT_TAB_SPINNER_SIZE,
  ProjectTab,
  projectTabActivityDash,
  projectTabActivitySegments,
} from './project-tab';
import { ProjectTabBar } from './project-tab-bar';
import type { SidebarPanelParts } from './sidebar-panel';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

/** Minimal left-rail panel parts: the Workbench composes the toolbar and its collapse toggle. */
const sidebarParts = (name: string): SidebarPanelParts => ({
  label: name,
  toolbar: { label: `${name} Toolbar` },
  toggle: { action: 'toggle-project-sidebar', name },
  content: 'side' as never,
  pane: {},
});

const inspectorParts = (content: string, name = 'Ticket Inspector'): SidebarPanelParts => ({
  label: name,
  toolbar: { label: `${name} Toolbar` },
  toggle: { action: 'toggle-ticket-inspector', name },
  content: content as never,
  pane: {},
});

describe('application shell components', () => {
  it('places the announcer in the left sidebar toolbar and relocates its control when collapsed (HS2-6PZ35D)', () => {
    const render = (sidebarVisible: boolean, mobile = false) =>
      String(
        AppShell({
          tabs: [],
          sidebar: sidebarParts('Project Sidebar'),
          sidebarVisible,
          mobile,
          announcerTrigger: 'announcer-control' as never,
          header: 'head' as never,
          workspace: 'work' as never,
        }),
      );
    const expanded = render(true);
    expect(expanded.indexOf('announcer-control')).toBeLessThan(expanded.indexOf('data-component="project-tab-bar"'));
    expect(expanded).toContain('aria-label="Project Sidebar Toolbar"');
    expect(expanded).toContain('aria-label="Announcer"');
    expect(expanded).toContain('aria-label="Hide Project Sidebar"');
    const collapsed = render(false);
    expect(collapsed).toContain('aria-label="Show Project Sidebar"');
    expect(collapsed).toContain('announcer-control');
    expect(render(false, true)).toContain('announcer-control');
    // A relocated group renders in the rail and again in the workspace toolbar. A phone's one-row
    // toolbar keeps its width for search, so there the announcer stays in the rail (HS2-RDFY4A).
    const relocates = (html: string) => html.split('announcer-control').length - 1 === 2;
    expect(relocates(collapsed)).toBe(true);
    expect(relocates(render(false, true))).toBe(false);
  });

  it('docks the open announcer below the sidebar footer and falls back to its corner card (HS2-BS0XFK)', () => {
    const render = ({
      sidebarVisible = true,
      mobile = false,
      mode = 'project' as const,
      gridFullscreen = false,
      open = true,
    } = {}) =>
      String(
        AppShell({
          tabs: [],
          sidebar: { ...sidebarParts('Project Sidebar'), footer: 'drive-row' as never },
          sidebarVisible,
          mobile,
          mode,
          gridFullscreen,
          announcerTrigger: 'announcer-control' as never,
          announcer: open ? { docked: 'announcer-docked' as never, corner: 'announcer-corner' as never } : undefined,
          header: 'head' as never,
          workspace: 'work' as never,
        }),
      );
    const shown = render();
    expect(shown).toContain('announcer-docked');
    expect(shown).not.toContain('announcer-corner');
    // The dock sits after the drive row, inside the rail.
    expect(shown.indexOf('drive-row')).toBeLessThan(shown.indexOf('announcer-docked'));
    expect(shown.indexOf('announcer-docked')).toBeLessThan(shown.indexOf('data-component="project-tab-bar"'));
    // Every state without a shown rail keeps exactly the corner card.
    for (const hidden of [
      render({ sidebarVisible: false }),
      render({ sidebarVisible: false, mobile: true }),
      render({ gridFullscreen: true, mode: 'terminals' as never }),
    ]) {
      expect(hidden).not.toContain('announcer-docked');
      expect(hidden.split('announcer-corner').length - 1).toBe(1);
    }
    // A phone's open drawer docks it like the desktop rail.
    expect(render({ mobile: true })).toContain('announcer-docked');
    // Closed: neither placement, and the footer keeps only its own content.
    const closed = render({ open: false });
    expect(closed).toContain('drive-row');
    expect(closed).not.toContain('announcer-docked');
    expect(closed).not.toContain('announcer-corner');
  });

  it('shows a detached announcer only as its floating surface, whatever the rails show (HS2-51X25Z)', () => {
    const render = ({
      sidebarVisible = true,
      mobile = false,
      mode = 'project' as const,
      gridFullscreen = false,
    } = {}) =>
      String(
        AppShell({
          tabs: [],
          sidebar: { ...sidebarParts('Project Sidebar'), footer: 'drive-row' as never },
          sidebarVisible,
          mobile,
          mode,
          gridFullscreen,
          announcerTrigger: 'announcer-control' as never,
          announcer: { floating: 'announcer-floating' as never },
          header: 'head' as never,
          workspace: 'work' as never,
        }),
      );
    for (const html of [
      render(),
      render({ sidebarVisible: false }),
      render({ mobile: true }),
      render({ sidebarVisible: false, mobile: true }),
      render({ gridFullscreen: true, mode: 'terminals' as never }),
    ]) {
      expect(html.split('announcer-floating').length - 1).toBe(1);
      expect(html).not.toContain('announcer-docked');
      expect(html).not.toContain('announcer-corner');
    }
    // The rail footer keeps only its own content while the announcer floats.
    const shown = render();
    expect(shown.indexOf('drive-row')).toBeGreaterThan(-1);
    expect(shown.indexOf('announcer-floating')).toBeGreaterThan(shown.indexOf('data-component="project-tab-bar"'));
  });

  it('delegates terminal-drawer motion and restore placement to ResizableRegion policies', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    const productionCss = readFileSync(new URL('../style.css', import.meta.url), 'utf8');
    expect(css).not.toContain('--wa-space-');
    expect(css).not.toMatch(/data-collapsed[^}]*kui-resizable-region__content/);
    expect(css).not.toContain('data-transitioning');
    // The Workbench owns the panels' chrome, motion, and restore corners: no app rule targets them
    // (HS2-P289N2); focus mode lifts the drawer through the public popup-layer token.
    expect(css).not.toContain('kui-resizable-region');
    expect(css).toContainSource(".app-shell[data-terminal-focus-mode='true'] { --kui-workbench-popup-z: 200; }");
    // Kerf's opt-in viewport lock sizes and clips the root to the dynamic viewport (HS2-4TN9GK).
    expect(productionCss).not.toContain('100dvh');
    expect(readFileSync(new URL('../../index.html', import.meta.url), 'utf8')).toContain('data-viewport="locked"');
    expect(productionCss).toContain('--hotsheet-safe-area-top: env(safe-area-inset-top, 0px)');
    expect(productionCss).toContain('--hotsheet-safe-area-bottom: env(safe-area-inset-bottom, 0px)');
    expect(productionCss).toContain('--hotsheet-safe-area-left: env(safe-area-inset-left, 0px)');
    // Safe-area insets live inside the scroll owners, never on a container that would shorten them
    // (HS2-4A29RR): the rails route them into the sidebar and inspector Panes (HS2-RWGQWN), so the
    // shell carries no inspector inset rules of its own.
    expect(css).not.toContain('.ticket-inspector__header');
    expect(css).not.toContain('.ticket-inspector-panel');
    expect(css).not.toContain('--hotsheet-safe-area-right');
    expect(productionCss).toContainSource(
      'html:root { --kui-safe-area-block-start: var(--hotsheet-safe-area-top); --kui-safe-area-block-end: var(--hotsheet-safe-area-bottom); --kui-safe-area-inline-start: var(--hotsheet-safe-area-left); --kui-safe-area-inline-end: var(--hotsheet-safe-area-right); }',
    );
    // The shell publishes the scroll-end inset as a token on its own workspace; the ticket scrollers read it
    // in their own stylesheets rather than the shell reaching into them (HS2-DR549A).
    expect(css).toContainSource(
      ".app-shell__workspace[data-bottom-edge='true'] { --hotsheet-scroll-end-inset: calc(var(--hotsheet-safe-area-bottom) + var(--app-shell-restore-clearance)); }",
    );
    expect(css).toContainSource(
      ".app-shell__workspace[data-bottom-edge='true']:not([data-presentation='edge-to-edge']) { padding-bottom: calc(var(--app-shell-workspace-padding) + var(--hotsheet-scroll-end-inset)); scroll-padding-bottom: var(--hotsheet-scroll-end-inset); }",
    );
    expect(css).not.toContain('data-workbench-drawer');
    expect(css).not.toContain('ticket-board-column');
    const boardColumnCss = readFileSync(new URL('./ticket-board-column.css', import.meta.url), 'utf8');
    expect(boardColumnCss).toMatchSource(
      /\.ticket-board-column__tickets \{[^}]*padding: var\(--kui-space-none\) var\(--kui-space-xs\) calc\(var\(--kui-space-m\) \+ var\(--hotsheet-scroll-end-inset, 0px\)\);[^}]*scroll-padding-bottom: var\(--hotsheet-scroll-end-inset, 0px\);/,
    );
  });

  it('HS2-FW9CJT uses measured Workbench restore clearance only in the inset phone workspace', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).toContainSource(
      ".app-shell__workspace[data-bottom-edge='true'][data-presentation='inset'] { --app-shell-restore-clearance: var(--kui-scroll-clearance-block-end, 0px); }",
    );
    expect(css).toContainSource(
      ".app-shell__workspace[data-floating-controls='true'][data-bottom-edge='true'] { --hotsheet-scroll-end-inset: calc(var(--hotsheet-safe-area-bottom) + max(remify(72px), var(--app-shell-restore-clearance))); }",
    );
  });

  it('marks the phone workspace bottom edge from the drawer state it composes (HS2-4A29RR, HS2-DR549A)', () => {
    const edge = (props: Partial<Parameters<typeof AppShell>[0]>) =>
      /data-bottom-edge="(true|false)"/.exec(
        String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, ...props })),
      )?.[1];
    const drawer = 'drawer' as never;
    expect(edge({})).toBe('false');
    expect(edge({ mobile: true })).toBe('true');
    expect(edge({ mobile: true, terminalDrawer: drawer, terminalDrawerVisible: false })).toBe('true');
    expect(edge({ mobile: true, terminalDrawer: drawer, terminalDrawerVisible: true })).toBe('false');
    // Only project mode composes the drawer, so the other modes always reach the edge.
    expect(edge({ mobile: true, mode: 'terminals', terminalDrawer: drawer, terminalDrawerVisible: true })).toBe('true');
    expect(edge({ mobile: false, terminalDrawer: drawer, terminalDrawerVisible: false })).toBe('false');
  });

  it('shows the phone scrim only for a rendered open rail, never in rail-less stats mode (HS2-S2XQP8)', () => {
    const scrim = (props: Partial<Parameters<typeof AppShell>[0]>) =>
      String(
        AppShell({
          tabs: [],
          header: 'head' as never,
          workspace: 'work' as never,
          sidebar: { content: 'side' } as never,
          inspector: { content: 'insp' } as never,
          ...props,
        }),
      ).includes('app-shell__scrim');
    expect(scrim({ mobile: true, sidebarVisible: true, inspectorVisible: false })).toBe(true);
    // A phone has no right rail: its surfaces push onto the compact navigation stack (HS2-AZTESX).
    expect(scrim({ mobile: true, sidebarVisible: false, inspectorVisible: true })).toBe(false);
    expect(scrim({ mobile: true, sidebarVisible: false, inspectorVisible: false })).toBe(false);
    expect(scrim({ mobile: false, sidebarVisible: true })).toBe(false);
    // Phone stats and a fullscreen grid compose no rails, so remembered rail visibility must not dim them.
    expect(scrim({ mobile: true, mode: 'stats', sidebarVisible: true, inspectorVisible: true })).toBe(false);
    expect(scrim({ mobile: true, gridFullscreen: true, sidebarVisible: true, inspectorVisible: true })).toBe(false);
    expect(scrim({ mobile: true, sidebar: undefined, inspector: undefined, sidebarVisible: true })).toBe(false);
  });

  it('clips the shell without making it a focus-scroll owner while preserving workspace scrolling (HS2-JBTPNR)', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).toMatch(/\.app-shell \{[^}]*overflow: clip;/);
    expect(css).toMatch(/\.app-shell__workspace \{[^}]*overflow: auto;/);
    expect(css).toMatch(/\.app-shell__workspace \{[^}]*overflow-anchor: none;/);
  });

  it('defines the supported application floor as 1024 by 600 CSS pixels', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    const productionCss = readFileSync(new URL('../style.css', import.meta.url), 'utf8');
    expect(css).toMatch(/\.app-shell \{[^}]*min-width: remify\(1024px\)/);
    expect(css).toMatch(/\.app-shell \{[^}]*min-height: remify\(600px\)/);
    // The desktop host enforces the floor's height instead of clipping the shell's bottom (HS2-K0DMGD);
    // narrow windows take the phone layout, so its minimum width stays phone-sized.
    // HS2-Z83JCD: since HS2-Z2ZZ40 the numbers live in window_floor.rs, and lib.rs passes them once and
    // raises the frame floor by the macOS title bar's height so the content itself keeps 600 px.
    const tauri = readFileSync(new URL('../../src-tauri/src/lib.rs', import.meta.url), 'utf8');
    const floor = readFileSync(new URL('../../src-tauri/src/window_floor.rs', import.meta.url), 'utf8');
    expect(floor).toMatch(/pub const MIN_INNER_WIDTH: f64 = 360\.0;/);
    expect(floor).toMatch(/pub const MIN_INNER_HEIGHT: f64 = 600\.0;/);
    expect(tauri.match(/\.min_inner_size\(/g)).toHaveLength(1);
    expect(tauri).toMatch(/\.min_inner_size\(MIN_INNER_WIDTH, MIN_INNER_HEIGHT\)/);
    expect(tauri).toMatch(/set_min_size\(Some\(tauri::LogicalSize::new\(MIN_INNER_WIDTH, height\)\)\)/);
    expect(tauri).toMatch(/let height = min_frame_height\(/);
    expect(productionCss).not.toContain('overflow: clip');
    // Phones are exempt from the desktop floor, so a short phone window stays inside the locked viewport.
    expect(css).toMatch(/\.app-shell\[data-mobile='true'\] \{[^}]*min-width: 0;[^}]*min-height: 0;/);
    expect(productionCss).not.toContain('.app-shell');
    expect(css).not.toMatch(/\.app-shell\[data-presentation='viewport'\] \{[^}]*(?:min-width|min-height):/);
    expect(css).not.toMatch(
      /@media[^{}]*max-width[^{}]*\{[^{}]*\.app-shell > \.kui-resizable-region[^{}]*display: none/,
    );
  });

  it('keeps expanded project search inline while preserving the other toolbar modes (HS2-NZK4KA)', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    const markup = String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never }));
    const expanded = String(
      AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, workspaceSearchOpen: true }),
    );
    expect(markup).toContain('data-responsive="trailing-priority" data-responsive-at="narrow"');
    expect(expanded).toContain('data-workspace-search-open="true"');
    expect(expanded).toContain('data-responsive="none" data-responsive-at="narrow"');
    expect(css).not.toContain('.kui-toolbar[aria-label=');
  });

  it('separates the terminal header from its lowered dashboard surface through ProjectTabBar props', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.project-tab-bar');
    const strip = (mode: 'project' | 'terminals' | 'stats', mobile = false) =>
      /<div class="project-tab-bar[^"]*"[^>]*>/.exec(
        String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, mode, mobile })),
      )?.[0];
    for (const mobile of [false, true]) {
      expect(strip('project', mobile)).toContain('data-surface="default" data-divider="false"');
      expect(strip('terminals', mobile)).toContain('data-surface="default" data-divider="true"');
      expect(strip('stats', mobile)).toContain('data-surface="default" data-divider="false"');
    }
  });
  it('keeps project navigation while the grid fills the shell without rails or its main toolbar (HS2-6P63KW)', () => {
    const props = {
      tabs: [],
      mode: 'terminals' as const,
      sidebar: sidebarParts('operations'),
      inspector: inspectorParts('tickets', 'ticket rail'),
      header: 'Workspace Grid' as never,
      workspace: 'grid' as never,
    };
    const normal = String(AppShell(props)),
      fullscreen = String(AppShell({ ...props, gridFullscreen: true }));
    expect(normal).toContain('id="app-left-rail"');
    expect(normal).toContain('id="app-right-rail"');
    expect(normal).toContain(`aria-label="${WORKSPACE_TOOLBAR_LABEL}"`);
    expect(fullscreen).toContain('data-grid-fullscreen="true"');
    expect(fullscreen).not.toContain('id="app-left-rail"');
    expect(fullscreen).not.toContain('id="app-right-rail"');
    expect(fullscreen).not.toContain(`aria-label="${WORKSPACE_TOOLBAR_LABEL}"`);
    expect(fullscreen).toContain('data-component="project-tab-bar"');
    expect(fullscreen).toContain('grid');
  });
  it('renders the phone view-switcher page header in place of pageHeader (HS2-T35VN7)', () => {
    const render = (props: Partial<Parameters<typeof AppShell>[0]>) =>
      String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, ...props }));
    const choices = [
      { value: 'all', label: 'Queue' },
      { value: 'trash', label: 'Trash' },
    ];
    const markup = render({
      mobile: true,
      pageHeader: '<p class="desktop-only">Page</p>' as never,
      mobileView: { value: 'trash', choices, action: { kind: 'empty-trash' } },
    });
    expect(markup).toContain('app-shell__mobile-view-header');
    // The Kerf Select root carries the name; its native combobox trigger carries the accessible name.
    const select = /<kui-select\b[^>]*>(?:<span[^>]*>[^<]*<\/span>)?<button[^>]*>/.exec(markup)?.[0] ?? '';
    expect(select).toContain('name="mobile-view"');
    expect(select).toContain('aria-label="Ticket View"');
    expect(markup).toContain('data-action="open-empty-trash"');
    expect(markup).not.toContain('desktop-only');
    const without = render({ pageHeader: '<p class="desktop-only">Page</p>' as never });
    expect(without).toContain('desktop-only');
    expect(without).not.toContain('app-shell__mobile-view-header');
    // Both page headers sit on the header's default surface, not the sunken main pane (HS2-YKB7HS).
    expect(markup).toContain('app-shell__page-header');
    expect(without).toContain('app-shell__page-header');
    // HS2-FMKC4Q: with no header the slot stays in place, hidden, so the work area below it keeps its
    // node (and any open popover inside it) when the header comes and goes across a resize.
    expect(render({})).toContain('<div class="app-shell__page-header" hidden></div>');
    expect(render({})).toContain('<div class="app-shell__banner" hidden></div>');
    expect(markup).toContain('<div class="app-shell__page-header"><');
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).toMatch(/\.app-shell__page-header \{\s*background: var\(--wa-color-surface-default\);/);
  });
  it('fills the window only in the viewport presentation the application root uses (HS2-DR549A)', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).toContainSource(
      ".app-shell[data-presentation='viewport'] { width: 100%; height: 100%; border: 0; border-radius: 0; }",
    );
    const shell = (props: Partial<Parameters<typeof AppShell>[0]>) =>
      String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, ...props }));
    expect(shell({})).toContain('data-presentation="framed"');
    expect(shell({ presentation: 'viewport' })).toContain('data-presentation="viewport"');
    expect(String(MainShell({ tabs: [], header: 'head' as never, workspace: 'work' as never }))).toContain(
      'data-component="app-shell" data-presentation="viewport"',
    );
  });
  it('draws a border between the white header chrome and the lowered work area (HS2-WH6CCR)', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    // The gray content region carries a top border so it reads as separate from the white
    // toolbar/tab-bar/page-header above it; terminals mode uses the tab-bar border instead.
    expect(css).toMatch(/\.app-shell__work-area \{[^}]*border-top: 1px solid var\(--wa-color-surface-border\)/);
    expect(css).toContainSource('.app-shell[data-mode="terminals"] .app-shell__work-area { border-top: 0; }');
    const shell = String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never }));
    expect(shell).toMatch(/class="kui-pane"[^>]*data-appearance="sunken"/);
    expect(shell).toMatch(/class="kui-pane"[^>]*data-chrome-dividers="none"/);
    expect(css).not.toMatch(/\.app-shell__work-area \{[^}]*background: var\(--wa-color-surface-lowered\)/);
    expect(css).not.toMatch(/\.app-shell__workspace \{[^}]*background: var\(--wa-color-surface-lowered\)/);
  });
  it('draws one continuous focus outline around the ticket work area', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    // HS2-MR4P4X: keyboard focus only; a mouse click never rings the pane.
    expect(css).toContainSource('.app-shell__work-area:focus-visible, .app-shell__work-area:has(:focus-visible)');
    expect(css).not.toMatch(/app-shell__work-area:focus(-within)?[ ,{]/);
    expect(css).toMatch(/app-shell__work-area:has\(:focus-visible\) \{[^}]*outline: 2px solid var\(--wa-color-focus\)/);
    expect(css).toMatch(
      /app-shell__work-area::after \{[^}]*z-index: 20[^}]*border: 2px solid transparent[^}]*pointer-events: none/,
    );
    expect(css).toMatch(
      /app-shell__work-area:has\(:focus-visible\)::after \{[^}]*border-color: var\(--wa-color-focus\)/,
    );
    // The magnified terminal's owner turns the ring off through a prop; the shell never inspects the
    // dashboard's markup (HS2-DR549A).
    expect(css).toContainSource(
      ".app-shell__work-area[data-focus-ring='false'] { outline-color: transparent; transition: none; }",
    );
    expect(css).toContainSource(
      ".app-shell__work-area[data-focus-ring='false']::after { border-color: transparent; transition: none; }",
    );
    expect(css).not.toContain('terminal-dashboard');
    const ring = (workAreaFocusRing?: boolean) =>
      /class="app-shell__work-area"[^>]*data-focus-ring="(true|false)"/.exec(
        String(AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, workAreaFocusRing })),
      )?.[1];
    expect(ring()).toBe('true');
    expect(ring(false)).toBe('false');
    expect(ring(true)).toBe('true');
    expect(css).not.toContain('--kui-resizable-region-separator-color');
  });
  it('leaves the inspector-sidebar tab presentation to TabBarItem (HS2-PKPGGZ)', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.kui-tab-bar-item__name');
  });
  it('lets the composer own the workspace top rhythm without removing spacing when absent', () => {
    const css = readFileSync(new URL('./app-shell.css', import.meta.url), 'utf8');
    const withComposer = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        composer: 'compose' as never,
        workspace: 'work' as never,
      }),
    );
    const withoutComposer = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
      }),
    );
    const withoutSidebar = String(
      AppShell({ tabs: [], header: 'head' as never, workspace: 'work' as never, sidebarVisible: false }),
    );
    expect(withComposer).toContain('data-has-composer="true"');
    expect(withoutComposer).toContain('data-has-composer="false"');
    expect(withoutSidebar).not.toContain('data-region-id="app-left-rail"');
    expect(withoutSidebar).not.toContain('aria-label="Show Project Sidebar"');
    expect(css).toMatch(/\.app-shell__composer \{[^}]*padding: remify\(12px\) remify\(16px\);/);
    expect(css).toMatchSource(/data-has-composer="true"[^}]*app-shell__workspace \{[^}]*padding-top: 0;/);
    expect(css).toMatchSource(
      /@media \(max-width: remify\(672px\)\)[\s\S]*\.app-shell__composer \{ padding: remify\(11\.2px\); \}/,
    );
  });
  it('projects every ProjectTab state without nesting actions', () => {
    const markup = String(
      ProjectTab({
        id: 'one',
        name: 'One',
        location: 'remote',
        selected: true,
        busy: true,
        disconnected: true,
        attention: true,
      }),
    );
    expect(markup).toContain('role="tab"');
    expect(markup).toContain('aria-selected="true"');
    expect(markup).toContain('data-location="remote"');
    expect(markup).toContain('data-ticket-drop-project="one"');
    expect(markup).toContain('data-tab-kind="project"');
    expect(markup).toContain('data-tab-id="one"');
    expect(markup).toContain('draggable="true"');
    expect(markup).toContain('tabindex="0"');
    expect(markup).toContain('aria-keyshortcuts="Delete Backspace Alt+Shift+ArrowLeft Alt+Shift+ArrowRight"');
    expect(markup).toMatch(/tab-bar-item__close[^>]*tabindex="-1"|tabindex="-1"[^>]*tab-bar-item__close/);
    expect(markup).toContain('data-lucide="cloud"');
    expect(markup).toContain('aria-label="Project busy"');
    expect(markup).not.toContain('data-lucide="loader-circle"');
    expect(markup).not.toContain('data-lucide="wifi-off"');
    expect(markup.indexOf('</button><button')).toBeGreaterThan(0);
    const restoreFailure = String(
      ProjectTab({
        id: 'failed',
        name: 'Failed',
        location: 'local',
        attention: true,
        restoreFailure: true,
        draggable: false,
      }),
    );
    expect(restoreFailure).toContain('data-restore-failure="true"');
    expect(restoreFailure).toContain('draggable="false"');
    expect(restoreFailure).toContain('data-lucide="circle-alert"');
    expect(restoreFailure).toContain('data-action="close-project-tab"');
    // A still-opening remembered project is a dormant Kerf placeholder with an opening spinner that
    // names it; it cannot be selected, closed, or dragged (HS2-2BEJXD).
    const pendingTab = String(
      ProjectTab({ id: 'pending:/work/alpha', name: 'alpha', location: 'local', pending: true }),
    );
    expect(pendingTab).toContain('data-project-pending="true"');
    // Kerf's named pending TabBarItem (HS2-XGSSK1): the visible name is the accessible name and it stays selectable.
    expect(pendingTab).toContain('data-pending="true"');
    expect(pendingTab).not.toContain('kui-skeleton');
    expect(pendingTab).toContain('aria-busy="true"');
    expect(pendingTab).toContain('draggable="false"');
    expect(pendingTab).toMatch(/role="tab"[^>]*aria-label="alpha"[^>]*data-action="select-project-tab"/);
    expect(pendingTab).not.toMatch(/role="tab"[^>]*disabled/);
    expect(pendingTab).not.toContain('Opening alpha');
    // Both tab spinners are sized by Kerf LoadingSpinner `size`, not app CSS on its svg (HS2-JVPPVV).
    for (const tab of [markup, pendingTab]) expect(tab).toMatch(/<svg[^>]*class="kui-loading-spinner"[^>]*data-size/);
    expect(PROJECT_TAB_SPINNER_SIZE).toBe(12.8);
    expect(readFileSync(new URL('./project-tab.css', import.meta.url), 'utf8')).not.toContain(
      '.project-tab__busy-spinner',
    );
    expect(pendingTab).not.toContain('data-action="close-project-tab"');
    // Pending tabs are left out of the mobile project Select until they register.
    const mobileBar = String(
      ProjectTabBar({
        mobile: true,
        tabs: [
          { id: 'beta', name: 'beta', location: 'local', selected: true },
          { id: 'pending:/work/alpha', name: 'alpha', location: 'local', pending: true },
        ],
      }),
    );
    expect(mobileBar).toContain('value="beta"');
    expect(mobileBar).toContain('pending:/work/alpha');
    const notificationMarkup = String(ProjectTab({ id: 'one', name: 'One', location: 'local', notificationCount: 2 }));
    expect(notificationMarkup).not.toContain('data-lucide="folder-git-2"');
    expect(notificationMarkup).toContain('aria-label="2 pending notifications"');
    expect(notificationMarkup).toContain('data-lucide="bell"');
    expect(String(ProjectTab({ id: 'empty', name: 'Empty', location: 'local' }))).not.toContain('project-tab__work');
    const queuedMarkup = String(ProjectTab({ id: 'queued', name: 'Queued', location: 'local', upNextCount: 99 }));
    expect(queuedMarkup).toContain('aria-label="99 Up Next tickets"');
    expect(queuedMarkup).toContain('>99</span>');
    expect(queuedMarkup).not.toContain('project-tab__activity-ring');
    const partialMarkup = String(
      ProjectTab({ id: 'partial', name: 'Partial', location: 'local', upNextCount: 2, countsPartial: true }),
    );
    expect(partialMarkup).toContain('aria-label="At least 2 Up Next tickets"');
    expect(partialMarkup).toContain('>2</span>');
    expect(partialMarkup).not.toContain('≥');
    const cappedActiveMarkup = String(
      ProjectTab({
        id: 'active',
        name: 'Active',
        location: 'local',
        notificationCount: 1,
        upNextCount: 125,
        activeTicketCount: 2,
      }),
    );
    expect(cappedActiveMarkup).toContain('aria-label="125 Up Next tickets, 2 active tickets"');
    // The label always projects the Up Next count (segments project the active count); 125 clamps to 99+.
    expect(cappedActiveMarkup).toContain('>99+</span>');
    expect(cappedActiveMarkup).toContain('project-tab__activity-ring');
    expect(cappedActiveMarkup).toContain('data-segments="2"');
    expect(cappedActiveMarkup).toContain('stroke-dasharray="21.2058 7.0686"');
    expect(cappedActiveMarkup).toContain('aria-label="1 pending notification"');
    const activeOnlyMarkup = String(
      ProjectTab({ id: 'working', name: 'Working', location: 'local', activeTicketCount: 1 }),
    );
    expect(activeOnlyMarkup).toContain('aria-label="1 active ticket"');
    expect(activeOnlyMarkup).toContain('project-tab__activity-ring');
    const projectTabCss = readFileSync(new URL('./project-tab.css', import.meta.url), 'utf8');
    // Dark ink keeps the up-next count legible on the filled yellow badge in dark mode (HS2-SXXK5Q);
    // the active (transparent, activity-ring) state uses primary text — black in light, white in dark —
    // for the count itself so it is not an unreadable yellow-on-tab number (HS2-TF43Y0).
    expect(projectTabCss).toMatch(/\.project-tab__work-count\s*\{[^}]*color:\s*var\(--hs-ticket-state-up-next-on\)/);
    expect(projectTabCss).not.toMatch(
      /\.project-tab__work-count\s*\{[^}]*color:\s*var\(--wa-color-warning-on-normal\)/,
    );
    expect(projectTabCss).toMatchSource(
      /\.project-tab__work\[data-active="true"\]\s+\.project-tab__work-count\s*\{[^}]*color:\s*var\(--wa-color-text-normal\)/,
    );
    // Kerf owns the attention and drop-target treatments; the tab configures its own TabBarItem root through
    // public tokens (HS2-AT4AAA, HS2-T67Z3N) and never reaches into the strip that composes it (HS2-DR549A).
    expect(projectTabCss).toContainSource(
      "[data-tab-kind='project'] { --kui-tab-bar-item-attention-color: var(--wa-color-danger-on-quiet); }",
    );
    expect(projectTabCss).not.toContain('.project-tab-bar');
    expect(projectTabCss).not.toContain('[data-attention=');
    expect(projectTabCss).not.toContain('data-dragging-ticket');
    expect(projectTabCss).not.toMatch(/\.project-tab[\s[{]/);
    expect(projectTabCss).toContainSource('animation:project-tab-activity-rotate 1.7s linear infinite');
    expect(projectTabCss).toContainSource('@media (prefers-reduced-motion:reduce)');
    expect(activeOnlyMarkup).toContain('data-segments="1"');
    // Up Next is 0 here, so the label reads 0 even though one ticket is active.
    expect(activeOnlyMarkup).toContain('>0</span>');
    expect(projectTabActivityDash(1)).toBe('42.4115 14.1372');
    expect(projectTabActivityDash(3)).toBe('14.1372 4.7124');
    // The ring caps its drawn segments at 8 so a large active count stays legible (HS2-7XHZY1).
    expect(projectTabActivitySegments(1)).toBe(1);
    expect(projectTabActivitySegments(8)).toBe(8);
    expect(projectTabActivitySegments(12)).toBe(8);
    expect(projectTabActivityDash(8)).toBe('5.3014 1.7671');
    expect(projectTabActivityDash(12)).toBe(projectTabActivityDash(8));
    const cappedRingMarkup = String(
      ProjectTab({ id: 'capped', name: 'Capped', location: 'local', upNextCount: 7, activeTicketCount: 12 }),
    );
    // Segments cap at 8 while the accessible label still reports the true active count and the center shows Up Next.
    expect(cappedRingMarkup).toContain('data-segments="8"');
    expect(cappedRingMarkup).toContain('stroke-dasharray="5.3014 1.7671"');
    expect(cappedRingMarkup).toContain('aria-label="7 Up Next tickets, 12 active tickets"');
    expect(cappedRingMarkup).toContain('>7</span>');
  });

  it('draws tab-selection focus around the complete compound pill', () => {
    const projectCss = readFileSync(new URL('./project-tab.css', import.meta.url), 'utf8'),
      barCss = readFileSync(new URL('./project-tab-bar.css', import.meta.url), 'utf8');
    // HS2-MDJCV9 (superseding HS2-A7QPW4): no project tab ellipsizes; local tabs keep their full width
    // and the strip scrolls instead.
    expect(String(ProjectTab({ id: 'focus', name: 'Focus', location: 'local' }))).toMatch(
      /class="kui-tab-bar-item" data-component="tab-bar-item"[^>]*data-name-overflow="visible"/,
    );
    // HS2-08P0V5: a remote `<host> · <project>` name never collapses; the strip scrolls instead.
    expect(
      String(ProjectTab({ id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:p', name: 'studio · hotsheet2', location: 'remote' })),
    ).toMatch(/class="kui-tab-bar-item" data-component="tab-bar-item"[^>]*data-name-overflow="visible"/);
    expect(projectCss).not.toContain('.project-tab:has(.kui-tab-bar-item__close)');
    expect(barCss).toMatch(
      /\.project-tab-bar \{[^}]*--kui-tab-bar-strip-margin-block: calc\(var\(--kui-space-2xs\) \* -1\);[^}]*--kui-tab-bar-strip-padding: var\(--kui-space-2xs\);/,
    );
    expect(barCss).not.toContain('.kui-tab-bar__tabs');
    // Kerf's adjacent placement keeps the trailing Add-project (+) beside the tabs rather than
    // sitting far-right (HS2-HV52WR).
    expect(
      String(ProjectTabBar({ tabs: [{ id: 'focus', name: 'Focus', location: 'local', selected: true }] })),
    ).toContain('data-trailing-placement="adjacent"');
    // The dashboards keep it beside the last tab too, never on the far edge (HS2-YFKQT1).
    for (const mode of ['terminals', 'stats'] as const)
      expect(String(ProjectTabBar({ tabs: [{ id: 'focus', name: 'Focus', location: 'local' }], mode }))).toContain(
        'data-trailing-placement="adjacent"',
      );
  });

  it('composes tabs with add and overflow actions', () => {
    const markup = String(ProjectTabBar({ tabs: [{ id: 'one', name: 'One', location: 'local', selected: true }] }));
    // Built on kerf's TabBar (HS2-Q6P9P0): the strip is the kerf tab-bar with a project className and a
    // stable bar id, the modes are its leading slot and add-project its trailing slot.
    expect(markup).toContain('data-component="tab-bar"');
    expect(markup).toContain('data-tab-bar-id="projects"');
    // The app strip wraps Kerf's TabBar; the TabBar root carries no app class (KUI-L022).
    expect(markup).toContain(
      '<div class="project-tab-bar" data-component="project-tab-bar" data-mode="project" data-surface="lowered" data-divider="true"><nav class="kui-tab-bar"',
    );
    expect(markup).toContain('role="tablist"');
    expect(markup).toContain('aria-label="Add Project"');
    expect(markup).toContain('data-action="choose-project"');
    expect(markup).not.toContain('data-action="add-project"');
    expect(markup).toContain('aria-label="Workspace Grid"');
    expect(markup).toContain('data-lucide="grid-3x3"');
    expect(markup).toContain('aria-label="Cross-Project Stats"');
    // The modes and Add project are borderless compact Kerf control groups of native buttons in the
    // TabBar's leading and trailing zones (HS2-PNCDAE).
    expect(markup).toMatch(
      /kui-tab-bar__leading"><div class="kui-toolbar-control-group"[^>]*aria-label="Global Dashboards" data-appearance="borderless"[^>]*data-size="compact"[^>]*><button type="button" data-action="set-shell-mode"/,
    );
    expect(markup).toMatch(
      /kui-tab-bar__trailing"><div class="kui-toolbar-control-group"[^>]*data-appearance="borderless"[^>]*data-single="true"[^>]*><button type="button" data-action="choose-project" aria-label="Add Project">/,
    );
    expect(markup).not.toContain('project-tab-bar__actions');
    expect(markup).not.toContain('project-tab-bar__modes');
    expect(markup).not.toContain('aria-label="Hide project sidebar"');
    expect(markup).toContain('data-project-id="one"');
    expect(markup.indexOf('Global Dashboards')).toBeLessThan(markup.indexOf('role="tablist"'));
  });

  it('pins a desktop workspace action in the TabBar end zone without changing mobile', () => {
    const desktop = String(
      ProjectTabBar({
        tabs: [{ id: 'one', name: 'One', location: 'local', selected: true }],
        workspaceAction: { kind: 'new-ticket' },
      }),
    );
    // Add-project stays adjacent to the tabs; Kerf pins the workspace action in TabBar's far-edge `end`
    // zone, so the strip needs no trailing-flex token, growing group, or auto margin (HS2-NE8JBS,
    // KF-A59SC4, HS2-T44PFW). The strip never styles the TabBar's markup (HS2-DR549A).
    expect(desktop).toContain('data-trailing-placement="adjacent"');
    expect(desktop).toMatch(/kui-tab-bar__trailing[^]*kui-toolbar-control-group[^]*data-action="choose-project"/);
    // The workspace action is data the strip renders as one standalone brand Kerf Button.
    expect(desktop).toContain('<div class="kui-tab-bar__end"><span class="quick-ticket-composer__launcher"');
    expect(desktop).toContain('data-action="expand-ticket-composer"');
    expect(desktop).toContain('data-component="button"');
    expect(desktop).toContain('New ticket…');
    const trash = String(
      ProjectTabBar({
        tabs: [{ id: 'one', name: 'One', location: 'local', selected: true }],
        workspaceAction: { kind: 'empty-trash' },
      }),
    );
    expect(trash).toContain('<div class="kui-tab-bar__end"><button');
    expect(trash).toContain('data-action="open-empty-trash"');
    expect(trash).not.toContain('expand-ticket-composer');
    expect(
      String(ProjectTabBar({ tabs: [{ id: 'one', name: 'One', location: 'local', selected: true }] })),
    ).not.toContain('kui-tab-bar__end');
    expect(desktop).not.toContain('project-tab-bar__workspace-action');
    const css = readFileSync(new URL('./project-tab-bar.css', import.meta.url), 'utf8');
    const rules = css.replace(/\/\*[^]*?\*\//g, '');
    expect(rules).not.toContain('--kui-tab-bar-trailing-flex');
    expect(rules).not.toContain('margin-inline-start: auto');
    expect(rules).not.toContain('.kui-');
    expect(css).not.toContainSource(
      '.project-tab-bar:not(.project-tab-bar--mobile) .project-tab-bar__actions { flex: 1 0 auto; }',
    );
    const mobile = String(
      ProjectTabBar({
        mobile: true,
        tabs: [{ id: 'one', name: 'One', location: 'local', selected: true }],
        workspaceAction: { kind: 'new-ticket' },
      }),
    );
    expect(mobile).not.toContain('expand-ticket-composer');
  });

  it('exposes the strip surface and bottom rule as props on desktop and mobile (HS2-DR549A)', () => {
    const tabs = [{ id: 'one', name: 'One', location: 'local' as const, selected: true }];
    const root = (props: Partial<Parameters<typeof ProjectTabBar>[0]>) =>
      /<div class="project-tab-bar[^"]*"[^>]*>/.exec(String(ProjectTabBar({ tabs, ...props })))?.[0];
    for (const mobile of [false, true]) {
      expect(root({ mobile })).toContain('data-surface="lowered" data-divider="true"');
      expect(root({ mobile, surface: 'default' })).toContain('data-surface="default" data-divider="true"');
      expect(root({ mobile, divider: false })).toContain('data-surface="lowered" data-divider="false"');
    }
    const css = readFileSync(new URL('./project-tab-bar.css', import.meta.url), 'utf8');
    expect(css).toMatch(
      /\.project-tab-bar \{[^}]*border-bottom: 1px solid var\(--wa-color-surface-border\);[^}]*background: var\(--wa-color-surface-lowered\);/,
    );
    expect(css).toContainSource(
      ".project-tab-bar[data-surface='default'] { background: var(--wa-color-surface-default); }",
    );
    expect(css).toContainSource(".project-tab-bar[data-divider='false'] { border-bottom: 0; }");
  });

  it('renders a project Select instead of the tab strip on mobile, keeping the mode switcher and add action (HS2-4C5RM7)', () => {
    const markup = String(
      ProjectTabBar({
        mobile: true,
        tabs: [
          { id: 'one', name: 'One', location: 'local', selected: false },
          { id: 'two', name: 'Two', location: 'local', selected: true },
        ],
      }),
    );
    // No kerf TabBar / tablist on mobile — the tabs become a project Select whose value is the active tab.
    expect(markup).not.toContain('role="tablist"');
    expect(markup).not.toContain('data-tab-kind="project"');
    // The selected project's close and minimize actions stay reachable in its phone menu (HS2-4Q9DVS).
    expect(markup).toContain('data-action="close-project-tab"');
    expect(markup).toContain('data-project-id="two"');
    expect(markup).toContain('Minimize Tab');
    expect(markup).toContain('aria-label="Two Project Actions"');
    expect(markup).toContain('class="project-tab-bar project-tab-bar--mobile"');
    expect(markup).toContain('name="mobile-project"');
    // Kerf Select's native combobox trigger is named "Project".
    expect(markup).toMatch(
      /<kui-select\b[^>]*name="mobile-project"[\s\S]*?class="kui-select__trigger"[^>]*aria-label="Project"/,
    );
    expect(markup).toContain('value="two"');
    expect(markup).toMatch(/class="kui-select__option"[^>]*data-value="one"/);
    expect(markup).toMatch(/class="kui-select__option"[^>]*data-value="two"/);
    // The dashboard mode switcher and Add-project action remain.
    expect(markup).toContain('aria-label="Workspace Grid"');
    expect(markup).toContain('data-action="choose-project"');
  });

  it.each([
    { label: 'Copying attachments', state: 'running' as const, percent: 37, text: '37%' },
    { label: 'Waiting for backup', state: 'running' as const, text: 'Working' },
    { label: 'Backup failed', state: 'failed' as const, text: 'Attention' },
    { label: 'Backup complete', state: 'succeeded' as const, text: 'Backup' },
  ])('keeps the mobile Project name independent of $label (HS2-Q6EM0B)', (operation) => {
    const markup = String(
      ProjectTabBar({
        mobile: true,
        tabs: [{ id: 'demo', name: 'Demo', location: 'local', selected: true, operation }],
      }),
    );
    expect(markup).toMatch(/<kui-select\b[\s\S]*?class="kui-select__trigger"[^>]*aria-label="Project"/);
    // Kerf Row and compact Text lay out the selected value (HS2-VMHN64).
    expect(markup).toMatch(/class="kui-row project-tab-bar__selected-project"[^>]*>Demo/);
    expect(markup).toContain(`aria-label="${operation.label}"`);
    expect(markup).toMatch(
      new RegExp(`class="kui-text project-tab-bar__operation"[^>]*><svg[^>]*>.*</svg> ${operation.text}</span>`),
    );
  });

  it('HS2-X8E1M2 disables every command of a locked remote terminal tab with the read-only reason', () => {
    const reason = 'Build host gave this computer read-only access, so terminals there can’t be started or opened.';
    const locked = String(
      AppTabContextMenu({
        kind: 'terminal',
        id: 'term',
        x: 10,
        y: 20,
        orchestrator: { owner: 'orchestrator' },
        feedback: { command: 'choose', label: 'Notify This Session', description: 'Sends feedback here.' },
        lockedReason: reason,
      }),
    );
    const items = locked.match(/<[^>]*data-tab-action="[^"]+"[^>]*>/g) ?? [];
    expect(items.length).toBeGreaterThanOrEqual(8);
    for (const item of items) {
      expect(item).toContain('aria-disabled="true"');
      expect(item).toContain(`title="${reason}"`);
    }
    const open = String(AppTabContextMenu({ kind: 'terminal', id: 'term', x: 10, y: 20 }));
    expect(open).not.toContain('aria-disabled="true"');
  });

  it('shares context-menu actions across project and terminal tabs with Option reversing direction', () => {
    const project = String(AppTabContextMenu({ kind: 'project', id: 'one', x: 10, y: 20 }));
    const terminal = String(AppTabContextMenu({ kind: 'terminal', id: 'term', x: 10, y: 20, direction: 'left' }));
    const chat = String(AppTabContextMenu({ kind: 'ai-chat', id: 'chat', x: 10, y: 20 }));
    for (const label of ['Close Tab', 'Close Other Tabs', 'Close Tabs to the Right', 'Close All Tabs'])
      expect(project).toContain(label);
    expect(project).toContain('aria-label="Project Tab Actions"');
    expect(project).toContain('data-action="project-tab-context-action"');
    expect(project).not.toContain('Rename…');
    const unavailable = String(
      AppTabContextMenu({ kind: 'project', id: 'failed', x: 10, y: 20, restoreFailure: true }),
    );
    expect(unavailable).toContain('Close Tab');
    expect(unavailable).not.toContain('Minimize Tab');
    expect(unavailable).not.toContain('Close Other Tabs');
    expect(unavailable).not.toContain('Close Tabs to the Right');
    expect(unavailable).not.toContain('Close All Tabs');
    expect(unavailable.match(/role="menuitem"/g)).toHaveLength(1);
    expect(terminal).toContain('aria-label="Terminal Tab Actions"');
    expect(terminal).toContain('Rename…');
    expect(terminal).toContain('data-tab-action="rename"');
    expect(terminal).toContain('Close Tabs to the Left');
    expect(terminal).toContain('data-action="terminal-tab-context-action"');
    expect(chat).toContain('aria-label="AI Chat Tab Actions"');
    expect(chat).toContain('data-chat-id="chat"');
    expect(chat).toContain('data-action="terminal-tab-context-action"');
    expect(chat).not.toContain('Rename…');
    // HS2-6MNMVB: an orchestrator-started terminal offers a person's takeover until it is theirs.
    for (const tab of [terminal, project, chat]) expect(tab).not.toContain('Take Over');
    const orchestrated = String(
      AppTabContextMenu({ kind: 'terminal', id: 'term', x: 10, y: 20, orchestrator: { owner: 'orchestrator' } }),
    );
    expect(orchestrated).toContain('data-tab-action="orchestrator-takeover"');
    expect(orchestrated).toContain('Take Over from Orchestrator');
    expect(orchestrated).toContain('data-tab-action="orchestrator-pause"');
    expect(orchestrated).toContain('Take Over and Pause');
    expect(orchestrated.indexOf('Rename…')).toBeLessThan(orchestrated.indexOf('Take Over from Orchestrator'));
    const theirs = String(
      AppTabContextMenu({ kind: 'terminal', id: 'term', x: 10, y: 20, orchestrator: { owner: 'human' } }),
    );
    expect(theirs).not.toContain('Take Over');
    expect(theirs).toContain('Rename…');
    // HS2-KR28FS: once it is a person's, it can be handed back; never while the orchestrator has it.
    expect(theirs).toContain('data-tab-action="orchestrator-hand-back"');
    expect(theirs).toContain('Hand Back to Orchestrator');
    expect(theirs).toContain('hand-helping');
    expect(orchestrated).not.toContain('Hand Back');
    for (const tab of [terminal, project, chat]) expect(tab).not.toContain('Hand Back');
  });

  it('offers Show Waiting Session on a project tab whose AI session waits (HS2-QEWM8K)', () => {
    const waiting = String(
      AppTabContextMenu({
        kind: 'project',
        id: 'one',
        x: 10,
        y: 20,
        waitingSession: 'Claude is waiting for your answer',
      }),
    );
    const item = waiting.match(/<[^>]*data-tab-action="show-waiting-session"[^>]*>/)?.[0] ?? '';
    // Its own action reaches the halted-session reveal; it is not a close command.
    expect(item).toContain('data-action="show-waiting-session"');
    expect(item).toContain('data-project-id="one"');
    expect(waiting).toContain('Show Waiting Session');
    expect(waiting).toContain('Claude is waiting for your answer');
    expect(waiting).toContain('data-lucide="circle-alert"');
    // First command, set apart from the tab commands by a divider.
    expect(waiting.indexOf('Show Waiting Session')).toBeLessThan(waiting.indexOf('Minimize Tab'));
    expect(waiting.match(/role="separator"/g)?.length).toBe(
      String(AppTabContextMenu({ kind: 'project', id: 'one', x: 10, y: 20 })).match(/role="separator"/g)!.length + 1,
    );
    for (const menu of [
      AppTabContextMenu({ kind: 'project', id: 'one', x: 10, y: 20 }),
      AppTabContextMenu({ kind: 'project', id: 'one', x: 10, y: 20, waitingSession: '' }),
      AppTabContextMenu({ kind: 'project', id: 'f', x: 10, y: 20, restoreFailure: true, waitingSession: 'X halted' }),
      AppTabContextMenu({ kind: 'terminal', id: 'term', x: 10, y: 20, waitingSession: 'X halted' }),
    ])
      expect(String(menu)).not.toContain('Show Waiting Session');
  });

  it('offers a terminal tab its feedback-primary command (HS2-H3S7YQ)', () => {
    const menu = (
      feedback: Parameters<typeof AppTabContextMenu>[0]['feedback'],
      kind: 'terminal' | 'project' = 'terminal',
    ) => String(AppTabContextMenu({ kind, id: 'term', x: 10, y: 20, feedback }));
    const choose = menu({
      command: 'choose',
      label: 'Receive Feedback Notifications',
      description: 'Instead of the oldest AI session.',
    });
    expect(choose).toContain('data-tab-action="feedback-primary-choose"');
    expect(choose).toContain('Receive Feedback Notifications');
    expect(choose).toContain('Instead of the oldest AI session.');
    expect(choose).toContain('data-lucide="heart"');
    expect(choose.indexOf('Rename…')).toBeLessThan(choose.indexOf('Receive Feedback Notifications'));
    const clear = menu({ command: 'clear', label: 'Stop Receiving Feedback Notifications' });
    expect(clear).toContain('data-tab-action="feedback-primary-clear"');
    expect(clear).toContain('heart-off');
    const disabled = menu({
      command: 'choose',
      label: 'Receive Feedback Notifications',
      description: 'hidden while disabled',
      disabledReason: 'A shell terminal cannot receive feedback notifications.',
    });
    expect(disabled).toMatch(/data-tab-action="feedback-primary-choose"[^>]*aria-disabled="true"/);
    expect(disabled).toContain('A shell terminal cannot receive feedback notifications.');
    expect(disabled).not.toContain('hidden while disabled');
    // No command without a terminal session, and never on a project tab.
    expect(menu(undefined)).not.toContain('feedback-primary');
    expect(menu({ command: 'choose', label: 'Receive Feedback Notifications' }, 'project')).not.toContain(
      'feedback-primary',
    );
  });

  it('clamps and projects accessible splitters in both axes', () => {
    expect(clampRegionSize(100, 180, 420)).toBe(180);
    expect(clampRegionSize(300.6, 180, 420)).toBe(301);
    expect(clampRegionSize(500, 180, 420)).toBe(420);
    expect(resizeRegionFromPointer(300, 20, 'end')).toBe(320);
    expect(resizeRegionFromPointer(300, 20, 'start')).toBe(280);
    expect(resizeRegionFromPointer(300, -20, 'start')).toBe(320);
    const markup = String(
      ResizableRegion({ id: 'left', label: 'Sidebar', size: 240, min: 180, max: 420, children: 'content' as never }),
    );
    expect(markup).toContain('aria-orientation="vertical"');
    expect(markup).toContain('aria-valuenow="240"');
    expect(markup).toContain('data-kui-resize-handle');
  });

  it('composes the terminal drawer as a center-only vertical region with collapsed recovery', () => {
    const open = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        terminalDrawer: 'drawer' as never,
        terminalDrawerVisible: true,
        terminalDrawerSize: 340,
      }),
    );
    expect(open).toContain('id="app-bottom-drawer"');
    expect(open).toContain('data-region-id="app-bottom-drawer"');
    expect(open).toContain('data-axis="vertical"');
    expect(open).toContain('data-edge="start"');
    expect(open).toContain('data-collapse-motion="fade-slide"');
    expect(open).toContain('data-content-overflow="clip"');
    expect(open).toContain('data-presentation="inline"');
    expect(open).toContain('aria-valuenow="340"');
    // The drawer docks under the main column inside the Workbench's center column.
    expect(open.indexOf('data-region-id="app-bottom-drawer"')).toBeGreaterThan(open.indexOf('</main>'));
    const tall = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        terminalDrawer: 'drawer' as never,
        terminalDrawerVisible: true,
        terminalDrawerSize: 700,
        terminalDrawerMax: 760,
        terminalDrawerTransitioning: true,
      }),
    );
    expect(tall).toContain('aria-valuemax="760"');
    expect(tall).toContain('aria-valuenow="700"');
    expect(tall).toContain('data-terminal-drawer-transitioning="true"');
    const collapsed = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        terminalDrawer: 'drawer' as never,
      }),
    );
    expect(collapsed).toContain('data-collapsed="true"');
    expect(collapsed).toContain('class="kui-workbench__restore" data-panel="bottom" data-position="bottom-end"');
    expect(collapsed).toContain('class="kui-floating-toolbar" data-component="floating-toolbar"');
    expect(collapsed).toContain(
      'class="kui-floating-toolbar" data-component="floating-toolbar" data-position="bottom-end" data-placement="floating" role="toolbar" aria-label="Terminal Drawer Controls"',
    );
    expect(collapsed).toContain('data-component="toolbar-control-group"');
    expect(collapsed).toContain('data-tone="default"');
    expect(collapsed).toContain('app-shell__restore-control-theme');
    expect(collapsed).toContain('aria-label="Show Terminal Drawer"');
    const popup = String(
      AppShell({
        tabs: [],
        header: 'head' as never,
        workspace: 'work' as never,
        terminalDrawer: 'drawer' as never,
        terminalDrawerVisible: true,
        terminalDrawerContentOverflow: 'visible',
      }),
    );
    expect(popup).toContain('data-content-overflow="visible"');
  });

  it('projects responsive side-panel and separator policies through ResizableRegion', () => {
    const markup = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
        mobile: true,
        sidePanelSeparator: 'hidden',
      }),
    );
    // The phone keeps the left rail as an overlay; the right rail gives way to the compact navigation
    // stack, whose root view is the workspace (HS2-AZTESX, KF-CD05D5).
    expect(markup.match(/data-presentation="overlay"/g)).toHaveLength(1);
    expect(markup).toContain('data-compact-navigation-active="true"');
    expect(markup).not.toContain('data-region-id="app-right-rail"');
    expect(markup).toContain('id="app-compact-navigation"');
    const desktop = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
        sidePanelSeparator: 'hidden',
        compactNavigation: { backLabel: 'Back to Queue', views: [{ key: 'reader:x', content: 'pushed' as never }] },
      }),
    );
    // Desktop never activates the stack or renders pushed views, and keeps both rails.
    expect(desktop).not.toContain('data-compact-navigation-active');
    expect(desktop).not.toContain('pushed');
    expect(desktop.match(/data-separator="hidden"/g)).toHaveLength(2);
    expect(desktop.match(/data-collapse-motion="slide"/g)).toHaveLength(2);
  });

  it('keeps the ticket rail beside the terminal dashboard', () => {
    const markup = String(
      AppShell({
        tabs: [],
        mode: 'terminals',
        sidebar: sidebarParts('Project Sidebar'),
        header: 'Terminals' as never,
        workspace: 'dashboard' as never,
        inspector: inspectorParts('ticket rail', 'ticket rail'),
      }),
    );
    expect(markup).toContain('data-region-id="app-left-rail"');
    expect(markup).toContain('aria-label="Operations rail"');
    expect(markup).toContain('data-region-id="app-right-rail"');
    expect(markup).toContain('aria-label="Tickets rail"');
    const hidden = String(
      AppShell({
        tabs: [],
        mode: 'terminals',
        sidebar: sidebarParts('Project Sidebar'),
        header: 'Terminals' as never,
        workspace: 'dashboard' as never,
        inspector: inspectorParts('ticket rail', 'ticket rail'),
        inspectorVisible: false,
      }),
    );
    expect(hidden).toContain('aria-label="Show ticket rail"');
    expect(hidden).toContain('data-collapsed="true"');
  });

  it('renders all connection semantics and only valid actions', () => {
    expect(String(ConnectionStateBanner({ state: 'connecting' }))).toContain('data-component="state-banner"');
    expect(String(ConnectionStateBanner({ state: 'offline' }))).toContain('data-control-insets="t"'); // HS2-YCB15Z, HS2-GXJTSE
    expect(String(ConnectionStateBanner({ state: 'connecting' }))).toContain('role="status"');
    expect(String(ConnectionStateBanner({ state: 'connecting' }))).not.toContain('<button');
    expect(String(ConnectionStateBanner({ state: 'connecting' }))).toContain('data-component="loading-spinner"');
    expect(String(ConnectionStateBanner({ state: 'offline' }))).toContain('data-action="retry-connection"');
    expect(String(ConnectionStateBanner({ state: 'authentication' }))).toContain(
      'data-action="authenticate-connection"',
    );
    expect(String(ConnectionStateBanner({ state: 'client-too-old' }))).toContain('data-action="reload-client"');
    expect(String(ConnectionStateBanner({ state: 'server-too-old' }))).toContain('Server update required');
    expect(String(ConnectionStateBanner({ state: 'compatibility-unknown' }))).toContain('Server compatibility unknown');
    expect(String(ConnectionStateBanner({ state: 'revision-mismatch' }))).toContain(
      'Different server build is running',
    );
  });

  it('composes all top-level regions', () => {
    const markup = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        headerActions: 'actions' as never,
        projectTabAction: { kind: 'new-ticket', label: 'tab-action' },
        pageHeader: Toolbar({
          dividerSides: '',
          leading: ToolbarText({ text: 'All Tickets', id: 'all-tickets-title', size: 'xlarge', headingLevel: 1 }),
        }),
        composer: 'compose' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
        banner: 'banner' as never,
        overlay: 'overlay' as never,
        viewportOverlay: 'viewport-overlay' as never,
      }),
    );
    expect(markup).toContain('data-component="app-shell"');
    expect(markup).toContain('data-region-id="app-left-rail"');
    expect(markup).toContain('aria-valuemin="250"');
    expect(markup).toContain('data-region-id="app-right-rail"');
    // HS2-7VRFX0: the viewport overlay sits in one keyed slot after the Workbench at every width.
    expect(markup).toContain(
      '<div class="app-shell__viewport-overlay" data-key="app-shell-viewport-overlay">viewport-overlay</div>',
    );
    expect(markup.indexOf('app-shell__viewport-overlay')).toBeGreaterThan(
      markup.indexOf('data-region-id="app-right-rail"'),
    );
    expect(markup).toContain('Ticket Workspace');
    // HS2-H4MWDB: stable data-keys let the morph match the scroll-container chain by identity so
    // toggling the conditional overlay/banner siblings above it never rebuilds it (which would
    // reset the workspace scrollTop, e.g. when the ticket context menu opens).
    expect(markup).toContain(
      'class="app-shell__work-area" data-key="app-shell-work-area" data-has-composer="true" data-focus-ring="true" tabindex="0" aria-label="Ticket work area"',
    );
    expect(markup).toContain('data-key="app-shell-workspace"');
    expect(markup).toContain('data-ticket-scroll-owner="workspace"');
    expect(markup).toContain('class="app-shell__composer">compose');
    expect(markup.indexOf('app-shell__composer')).toBeLessThan(markup.indexOf('Ticket Workspace'));
    expect(markup).toContain('role="heading" aria-level="1"');
    expect(markup).toContain('class="kui-toolbar__leading" data-toolbar-zone="leading">head');
    expect(markup).toContain('class="kui-toolbar__trailing" data-toolbar-zone="trailing">actions');
    expect(markup).toContain('aria-label="Add Project"');
    expect(markup).toContain('kui-tab-bar__end"><span class="quick-ticket-composer__launcher"');
    expect(markup).toContain('tab-action');
    expect(markup).toContain('data-component="toolbar"');
    // The popup overlay follows the tab strip inside the main column, before the right rail (the
    // rails' own `data-*-overlay*` attributes also contain "overlay", so search from the strip).
    const overlayAt = markup.indexOf('overlay', markup.indexOf('data-component="tab-bar"'));
    expect(markup.indexOf('data-component="tab-bar"')).toBeLessThan(overlayAt);
    expect(overlayAt).toBeLessThan(markup.indexOf('data-region-id="app-right-rail"'));
    expect(markup.indexOf('head')).toBeLessThan(markup.indexOf('data-component="tab-bar"'));
    expect(markup.indexOf('data-component="tab-bar"')).toBeLessThan(markup.indexOf('id="all-tickets-title"'));
    const globalMarkup = String(
      AppShell({
        mode: 'stats',
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
      }),
    );
    expect(globalMarkup).toContain('data-mode="stats"');
    // Wide stats keeps both rails as the user left them (HS2-MGQDY2); a phone shows stats alone.
    expect(globalMarkup).toContain('data-region-id="app-left-rail"');
    expect(globalMarkup).toContain('data-region-id="app-right-rail"');
    const phoneStats = String(
      AppShell({
        mode: 'stats',
        mobile: true,
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
      }),
    );
    expect(phoneStats).not.toContain('data-region-id="app-left-rail"');
    expect(phoneStats).not.toContain('data-region-id="app-right-rail"');
    const terminalMarkup = String(
      AppShell({
        mode: 'terminals',
        tabs: [],
        sidebar: sidebarParts('Operations Sidebar'),
        header: 'head' as never,
        workspace: 'terminals' as never,
        inspector: inspectorParts('tickets', 'ticket rail'),
      }),
    );
    expect(terminalMarkup).toContain('aria-label="Operations rail"');
    expect(terminalMarkup).toContain('data-region-id="app-left-rail"');
    const collapsedTerminalMarkup = String(
      AppShell({
        mode: 'terminals',
        tabs: [],
        sidebar: sidebarParts('Operations Sidebar'),
        sidebarVisible: false,
        header: 'head' as never,
        workspace: 'terminals' as never,
      }),
    );
    expect(collapsedTerminalMarkup).toContain('aria-label="Show Operations Sidebar"');
    const collapsedMarkup = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        sidebarVisible: false,
        header: 'head' as never,
        workspace: 'work' as never,
      }),
    );
    expect(collapsedMarkup).toContain('data-region-id="app-left-rail"');
    expect(collapsedMarkup).toContain('data-collapsed="true"');
    expect(collapsedMarkup).toContain('aria-label="Show Project Sidebar"');
    expect(collapsedMarkup.indexOf('aria-label="Show Project Sidebar"')).toBeLessThan(
      collapsedMarkup.indexOf('data-component="tab-bar"'),
    );
    const hiddenInspectorMarkup = String(
      AppShell({
        tabs: [],
        sidebar: sidebarParts('Project Sidebar'),
        header: 'head' as never,
        workspace: 'work' as never,
        inspector: inspectorParts('inspect'),
        inspectorVisible: false,
      }),
    );
    expect(hiddenInspectorMarkup).toContain('aria-label="Show Ticket Inspector"');
    // The Workbench relocates the right rail's standard toggle to the trailing edge of the workspace
    // toolbar; the shell composes no Show control of its own (HS2-QQW6CT).
    expect(hiddenInspectorMarkup).not.toContain('open-ticket-inspector');
    expect(hiddenInspectorMarkup.match(/data-action="toggle-ticket-inspector"/g)).toHaveLength(2);
    expect(hiddenInspectorMarkup).toContain('aria-controls="app-right-rail"');
    expect(hiddenInspectorMarkup).toContain('data-region-id="app-right-rail"');
    expect(hiddenInspectorMarkup).toContain('data-collapsed="true"');
  });

  it('walks select, close, add, resize, and post-resize transitions', () => {
    projectTabs.value = [
      { id: 'one', name: 'One', location: 'local', selected: true },
      { id: 'two', name: 'Two', location: 'remote' },
    ];
    shellMode.value = 'stats';
    selectProjectTab('two');
    expect(shellMode.value).toBe('project');
    expect(shellStatsProjectName.value).toBeUndefined();
    expect(projectTabs.value.map((tab) => [tab.id, tab.selected])).toEqual([
      ['one', false],
      ['two', true],
    ]);
    closeProjectTab('two');
    expect(projectTabs.value).toMatchObject([{ id: 'one', selected: true }]);
    addDemoProject();
    expect(projectTabs.value.at(-1)).toMatchObject({ location: 'local', selected: true });
    expect(projectTabs.value.slice(0, -1).every((tab) => !tab.selected)).toBe(true);
    resizeDemoWidth.value = 260;
    setRegionSize('resize-demo-horizontal', 1000);
    expect(resizeDemoWidth.value).toBe(420);
    setRegionSize('resize-demo-horizontal', 240);
    expect(resizeDemoWidth.value).toBe(250);
    resizeDemoCollapsed.value = true;
    expect(resizeDemoWidth.value).toBe(250);
    resizeDemoCollapsed.value = false;
    expect(resizeDemoWidth.value).toBe(250);
  });

  it('keeps project attention visible beside its counts, with a reason (HS2-HJ4D1H)', () => {
    const counted = String(
      ProjectTab({
        id: 'demo',
        name: 'demo',
        location: 'local',
        notificationCount: 1,
        activeTicketCount: 2,
        attention: true,
        attentionLabel: 'An AI session stopped on an error',
      }),
    );
    // Kerf Row lays out the indicator cluster (HS2-TNC9QK).
    expect(counted).toContain('class="kui-row project-tab__indicators"');
    expect(counted).toContain('project-tab__state--attention');
    expect(counted).toContain('aria-label="An AI session stopped on an error"');
    expect(counted.indexOf('project-tab__state--attention')).toBeLessThan(counted.indexOf('project-tab__notification'));
    const calm = String(ProjectTab({ id: 'demo', name: 'demo', location: 'local', notificationCount: 1 }));
    expect(calm).not.toContain('project-tab__state--attention');
  });
});
