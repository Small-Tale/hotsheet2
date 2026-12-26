import '@kerfjs/ui/floating-toolbar.css';
import '@kerfjs/ui/nav-stack.css';
import './app-shell.css';

import { FloatingToolbar } from '@kerfjs/ui/floating-toolbar';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import type { ResizableRegionContentOverflow, ResizableRegionSeparator } from '@kerfjs/ui/resizable-region';
import { Select, type SelectChoice } from '@kerfjs/ui/select';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import {
  Workbench,
  type WorkbenchCompactNavigationView,
  type WorkbenchPanel,
  type WorkbenchStaticPanel,
} from '@kerfjs/ui/workbench';
import type { SafeHtml } from 'kerfjs/jsx-runtime';
import { PanelBottomOpen } from 'lucide';

import { APP_REGION_BOUNDS, TERMINAL_DRAWER_MIN_SIZE } from '../app-region-resize';
import type { RailMotion } from '../breakpoint-rail-motion';
import { featureOn } from '../feature-areas';
import { SHELL_AND_GLOBAL_ACTIONS } from '../interaction-attrs/shell-and-global';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { STANDBY_ICON } from '../live-state-icons';
import { WORKSPACE_TOOLBAR_LABEL } from '../workspace-toolbar-visibility';
import type { MinimizedProjectChoice } from './add-project-action';
import type { ProjectTabProps } from './project-tab';
import type { ProjectTabBarMode } from './project-tab-bar';
import { ProjectTabBar } from './project-tab-bar';
import {
  type RailPanelParts,
  type SidebarPanelParts,
  workbenchRailPanel,
  workbenchSidebarPanel,
} from './sidebar-panel';
import { TicketViewAction, type TicketViewActionSpec } from './ticket-view-action';

/** The Workbench id; Kerf derives the panel ids `app-left-rail`, `app-right-rail`, and `app-bottom-drawer`. */
export const APP_WORKBENCH_ID = 'app';

/** The phone page header's ticket-view switcher (HS2-0SARDD, HS2-T35VN7). */
export interface AppShellMobileView {
  /** The selected ticket view id; the Select is named `mobile-view`. */
  value: string;
  choices: readonly SelectChoice[];
  /** The selected view's action (new ticket or Empty Trash) at the trailing edge (HS2-PNCDAE spec). */
  action?: TicketViewActionSpec;
}

export interface AppShellProps {
  tabs: ProjectTabProps[];
  minimizedProjects?: readonly MinimizedProjectChoice[];
  /** The left rail's panel parts; the Workbench composes its toolbar and collapse toggle. */
  sidebar?: SidebarPanelParts;
  header: SafeHtml;
  headerActions?: SafeHtml;
  /** Announcer toggles from the left sidebar's top controls (HS2-6PZ35D). */
  announcerTrigger?: SafeHtml;
  /** The open announcer (HS2-BS0XFK): docked in the left sidebar's footer while that sidebar shows,
   * otherwise its corner card, so the pressed toggle always has a visible announcer. */
  announcer?: { docked?: SafeHtml; corner?: SafeHtml; floating?: SafeHtml };
  /** Expanded workspace search uses the whole available toolbar row. */
  workspaceSearchOpen?: boolean;
  /** The current ticket view's primary action, rendered in the project strip's far-edge zone (HS2-PNCDAE). */
  projectTabAction?: TicketViewActionSpec;
  /** The project strip's Global Dashboards buttons fold into one menu while its tabs overflow (HS2-B0RJBY). */
  dashboardsFolded?: boolean;
  pageHeader?: SafeHtml;
  /** On a phone, a compact view-switcher page header that replaces `pageHeader`. */
  mobileView?: AppShellMobileView;
  workspace: SafeHtml;
  /** Controls floating over the bottom of the ticket workspace, outside its scroller, such as the search
   * scope toolbar (HS2-4J6764). The workspace's ticket scrollers reserve end space while it is present. */
  workspaceFloating?: SafeHtml;
  /** The minimized ticket readers' control group (HS2-Q8WF64). It joins the terminal drawer's restore
   * corner while that corner shows, and otherwise floats alone at the work area's bottom-end corner.
   * The Workspace Grid passes it to its own floating controls instead (HS2-G5AD9Z). */
  minimizedTickets?: SafeHtml;
  composer?: SafeHtml;
  /** The right rail's panel parts; the Workbench composes its toolbar, header, and collapse toggle and
   * relocates the toggle to the trailing edge of the workspace toolbar while the rail is collapsed. */
  inspector?: RailPanelParts;
  inspectorVisible?: boolean;
  banner?: SafeHtml;
  sidebarSize?: number;
  inspectorSize?: number;
  mode?: ProjectTabBarMode;
  projectStats?: boolean;
  /** Expand the workspace grid by removing the surrounding rails and main toolbar. */
  gridFullscreen?: boolean;
  sidebarVisible?: boolean;
  /** Mobile single-column layout: sidebar/inspector overlay the main column and a click-away
   * scrim dismisses whichever one is open (only one is ever open at a time — HS2-ZK51WP). */
  mobile?: boolean;
  /** The side rails' collapse motion: `none` while the app crosses its phone breakpoint, so a resize
   * never plays the open/close slide (`breakpoint-rail-motion.ts`, HS2-WKFVZ7, HS2-HA9RRG). */
  railMotion?: RailMotion;
  workspacePresentation?: 'inset' | 'edge-to-edge' | 'guidance';
  overlay?: SafeHtml;
  /** Foreground anchored to the viewport, outside the mobile side-panel stacking contexts. A top-layer
   * popup renders here at every width so a resize never remounts it (HS2-7VRFX0). */
  viewportOverlay?: SafeHtml;
  terminalDrawer?: SafeHtml;
  terminalDrawerVisible?: boolean;
  terminalDrawerSize?: number;
  terminalDrawerMax?: number;
  /** The drawer's usable minimum; a phone grows it by the home-indicator inset it pads (HS2-ZEC4QV). */
  terminalDrawerMin?: number;
  terminalDrawerTransitioning?: boolean;
  terminalFocusMode?: boolean;
  /** The selected project is not ready (HS2-H0QGK7): Show Terminal Drawer stays, disabled with this tooltip. */
  terminalDrawerDisabledReason?: string;
  sidePanelSeparator?: ResizableRegionSeparator;
  terminalDrawerContentOverflow?: ResizableRegionContentOverflow;
  /** `framed` (default) draws the shell as a bordered window at a desktop size floor, as the UX demo
   * stages it; `viewport` fills its container edge to edge, as the application root renders it. */
  presentation?: 'framed' | 'viewport';
  /** Show the Standby (moon) button beside the left rail's collapse toggle (HS2-EQVZTZ). */
  standbyControl?: boolean;
  /**
   * The phone navigation stack's pushed views (HS2-AZTESX): while `mobile`, the work area is Kerf's
   * compact NavStack whose root is the workspace and whose pushed views replace the right rail and the
   * reader modal. `backLabel` names the view Back returns to.
   */
  compactNavigation?: { views: readonly WorkbenchCompactNavigationView[]; backLabel: string };
  /** Draw the work area's focus ring. Off while a top-layer overlay that the work area hosts (the
   * magnified terminal) has focus, so the ring never shows through that overlay's scrim. */
  workAreaFocusRing?: boolean;
}

/**
 * The application shell on Kerf's `Workbench` (HS2-P289N2): the project/operations sidebar is the
 * left rail, the ticket inspector or rail is the right rail, and the terminal drawer is the bottom
 * drawer, each collapsible and resizable through Kerf's own panel contract. The main column (shell
 * toolbar, project tab strip, banners, page header, and the ticket work area) stays app-owned. The
 * app keeps its own mobile breakpoint (1024px of viewport, wider than the Workbench's 704px/448px
 * container breakpoints), so side panels present as overlays when `mobile` is set and the Workbench's
 * responsive breakpoints stay off; `wireWorkbench` owns the overlays' exclusivity, Escape and
 * outside-press dismissal, focus trap, and focus return through the rails' `collapsed` signals
 * (HS2-Y1B1Y1). The shell's backdrop only dims the column and swallows the tap, which Kerf reads as an
 * outside press.
 */
export function AppShell({
  tabs,
  minimizedProjects = [],
  sidebar,
  header,
  headerActions,
  announcerTrigger,
  announcer,
  workspaceSearchOpen = false,
  projectTabAction,
  dashboardsFolded = false,
  pageHeader,
  mobileView,
  workspace,
  workspaceFloating,
  minimizedTickets,
  composer,
  inspector,
  inspectorVisible = true,
  banner,
  sidebarSize = APP_REGION_BOUNDS['app-left-rail'].fallback,
  inspectorSize = APP_REGION_BOUNDS['app-right-rail'].fallback,
  mode = 'project',
  projectStats = false,
  gridFullscreen = false,
  sidebarVisible = true,
  mobile = false,
  railMotion = 'slide',
  workspacePresentation = 'inset',
  overlay,
  viewportOverlay,
  terminalDrawer,
  terminalDrawerVisible = false,
  terminalDrawerSize = APP_REGION_BOUNDS['app-bottom-drawer'].fallback,
  terminalDrawerMax = 520,
  terminalDrawerMin = TERMINAL_DRAWER_MIN_SIZE,
  terminalDrawerTransitioning = false,
  terminalFocusMode = false,
  terminalDrawerDisabledReason,
  sidePanelSeparator = 'auto',
  terminalDrawerContentOverflow = 'clip',
  presentation = 'framed',
  workAreaFocusRing = true,
  standbyControl = false,
  compactNavigation,
}: AppShellProps) {
  const sidePanelPresentation = mobile ? 'overlay' : 'inline';
  const terminalDrawerExpanded = mode === 'project' && Boolean(terminalDrawer) && terminalDrawerVisible;
  // Stats keeps both rails as the user left them on wide layouts (HS2-MGQDY2); a phone shows the
  // stats page alone, since its rails are overlays that would cover it.
  const railsAllowed = !gridFullscreen && !(mobile && mode === 'stats');
  const sidebarPanel = sidebar ? workbenchSidebarPanel(sidebar) : undefined;
  // A phone's one-row workspace toolbar has no room to spare (HS2-RDFY4A, HS2-C5Y899), so there the
  // announcer, like Standby, stays in the overlay rail. Switching relocation with search state instead
  // rebuilds the toolbar and drops keyboard focus (HS2-GRAQ2K); Kerf gap KF-ZX9Q0X.
  // The Announcer and Standby are optional feature areas (HS2-3GJZGG).
  const announcerOn = featureOn('announcer');
  const announcerControl = announcerOn && announcerTrigger && (
    <ToolbarControlGroup appearance="borderless" single label="Announcer" relocateOnCollapse={!mobile}>
      {announcerTrigger}
    </ToolbarControlGroup>
  );
  const standbyButton = standbyControl && featureOn('standby') && (
    <ToolbarControlGroup appearance="borderless" single label="Standby" relocateOnCollapse={!mobile}>
      <button
        type="button"
        {...SHELL_AND_GLOBAL_ACTIONS.enterStandby.attrs}
        data-feature="standby"
        aria-label="Enter Standby"
        title="Enter standby"
      >
        <LucideIcon {...STANDBY_ICON} />
      </button>
    </ToolbarControlGroup>
  );
  const leftRail: WorkbenchStaticPanel | undefined =
    railsAllowed && sidebarPanel
      ? {
          ...sidebarPanel,
          // The announcer and moon sit before the collapse toggle and follow it into the workspace
          // toolbar when the rail is hidden; a phone keeps both in the overlay rail.
          toolbar:
            announcerControl || standbyButton
              ? {
                  ...sidebarPanel.toolbar,
                  label: sidebarPanel.toolbar?.label ?? 'Sidebar toolbar',
                  trailing: [sidebarPanel.toolbar?.trailing, announcerControl, standbyButton],
                }
              : sidebarPanel.toolbar,
          // The announcer docks below the rail's own footer (the drive row), under its own separator.
          footer:
            announcerOn && announcer?.docked && sidebarVisible ? (
              <>
                {sidebarPanel.footer}
                {announcer.docked}
              </>
            ) : (
              sidebarPanel.footer
            ),
          // Rail names stay distinct from the landmarks inside them (the panel's content, the inspector).
          label: mode === 'terminals' ? 'Operations rail' : 'Sidebar rail',
          collapsed: !sidebarVisible,
          size: sidebarSize,
          resizable: { min: APP_REGION_BOUNDS['app-left-rail'].min, max: APP_REGION_BOUNDS['app-left-rail'].max },
          separator: sidePanelSeparator,
          collapseMotion: railMotion,
          presentation: sidePanelPresentation,
          responsiveOverlayAt: 'never',
        }
      : undefined;
  const rightRail: WorkbenchPanel | undefined =
    railsAllowed && inspector
      ? {
          // Every right-rail surface exposes panel parts (HS2-QQW6CT): the Workbench composes the
          // toolbar, the fixed header, and the scrolling content in one Pane, which takes the
          // safe-area insets the rail routes to its content. The terminal ticket rail navigates: its
          // NavStack's active view supplies that toolbar row, header, and content (HS2-FY06N4).
          ...workbenchRailPanel(inspector),
          label: mode === 'terminals' ? 'Tickets rail' : 'Inspector rail',
          collapsed: !inspectorVisible,
          size: inspectorSize,
          resizable: { min: APP_REGION_BOUNDS['app-right-rail'].min, max: APP_REGION_BOUNDS['app-right-rail'].max },
          separator: sidePanelSeparator,
          collapseMotion: railMotion,
          presentation: sidePanelPresentation,
          responsiveOverlayAt: 'never',
        }
      : undefined;
  // The phone scrim belongs to an open overlay rail. Modes that compose no rail (stats, a fullscreen
  // grid) keep the rails' remembered visibility, so the scrim must follow the rendered rails, not
  // those flags; otherwise it covers the whole UI with nothing to dismiss it (HS2-S2XQP8).
  // A phone has no right rail at all: its surfaces push onto the compact navigation stack (HS2-AZTESX).
  const scrimVisible = mobile && leftRail !== undefined && sidebarVisible;
  // The restore corner shows while the drawer is collapsed and not animating; the minimized tickets
  // control joins it there and floats alone otherwise, so it never flashes mid-motion either.
  const restoreCornerShown = mode === 'project' && Boolean(terminalDrawer) && !terminalDrawerTransitioning;
  const minimizedTicketsAlone =
    minimizedTickets && !(restoreCornerShown && !terminalDrawerVisible) && !terminalDrawerTransitioning ? (
      <div class="app-shell__restore-control-theme">
        <FloatingToolbar label="Minimized" position="bottom-end">
          {minimizedTickets}
        </FloatingToolbar>
      </div>
    ) : undefined;
  const bottomDrawer: WorkbenchStaticPanel | undefined =
    mode === 'project' && terminalDrawer
      ? {
          content: terminalDrawer,
          label: 'Terminal drawer',
          collapsed: !terminalDrawerVisible,
          size: terminalDrawerSize,
          resizable: { min: terminalDrawerMin, max: Math.max(terminalDrawerMin, terminalDrawerMax) },
          separator: terminalFocusMode ? 'hidden' : 'auto',
          collapseMotion: 'fade-slide',
          contentOverflow: terminalFocusMode ? 'visible' : terminalDrawerContentOverflow,
          presentation: 'inline',
          responsiveOverlayAt: 'never',
          restorePosition: 'bottom-end',
          // The restore corner is Kerf's; the toolbar inside it is the app's control (no inset: the
          // corner owns it). It is withheld while the drawer animates so it never flashes mid-motion.
          restoreControl: restoreCornerShown ? (
            <div class="app-shell__restore-control-theme">
              <FloatingToolbar label="Terminal Drawer Controls" position="bottom-end">
                {minimizedTickets}
                <ToolbarControlGroup single>
                  <button
                    class="app-shell__terminal-drawer-restore"
                    type="button"
                    {...TERMINALS_ACTIONS.toggleTerminalDrawer.attrs}
                    disabled={Boolean(terminalDrawerDisabledReason)}
                    aria-label="Show Terminal Drawer"
                    title={terminalDrawerDisabledReason ?? 'Show terminal drawer'}
                  >
                    <LucideIcon icon={PanelBottomOpen} name="panel-bottom-open" />
                  </button>
                </ToolbarControlGroup>
              </FloatingToolbar>
            </div>
          ) : undefined,
        }
      : undefined;
  return (
    <section
      class="app-shell"
      data-component="app-shell"
      data-presentation={presentation}
      data-mode={mode}
      data-grid-fullscreen={String(gridFullscreen)}
      data-mobile={String(mobile)}
      data-workspace-search-open={String(workspaceSearchOpen)}
      data-sidebar-visible={String(sidebarVisible)}
      data-terminal-focus-mode={String(terminalFocusMode)}
      data-terminal-drawer-transitioning={String(terminalDrawerTransitioning)}
    >
      <Workbench
        id={APP_WORKBENCH_ID}
        label="Hot Sheet Workspace"
        leftRail={leftRail}
        rightRail={rightRail}
        bottomDrawer={bottomDrawer}
        // Always configured, so the workspace keeps its node, scroll, and focus across the breakpoint;
        // only a phone activates it (HS2-AZTESX, KF-CD05D5).
        compactNavigation={{
          active: mobile,
          views: mobile ? [...(compactNavigation?.views ?? [])] : [],
          backLabel: compactNavigation?.backLabel,
          toolbarConfig: { label: 'Ticket Toolbar', dividerSides: '' },
        }}
        // The app sizes its panels itself (the rails through their bounds, the drawer through its
        // measured maximum), so the work area keeps no Workbench-imposed minimum of its own.
        mainMinSize={0}
        mainMinHeight={0}
        // The shell toolbar is the Workbench's main toolbar, so the work area renders in a Kerf Pane
        // whose safe-area edges the app claims itself: on mobile the toolbar sits directly under the
        // (translucent) status bar and claims the top and inline screen edges (its controls clear the
        // unsafe area while its surface reaches the edge), and the ticket scrollers deeper in the
        // column carry the bottom inset as padding inside themselves (HS2-4A29RR). On desktop the
        // shell sits inside a window, where the insets are zero.
        mainPane={{
          appearance: 'sunken',
          // The toolbar and project strip form one header; the work-area border below the strip
          // supplies the content boundary (HS2-090AGV).
          chromeDividers: 'none',
          safeAreaEdges: ['block-start', 'inline-start', 'inline-end'],
          contentLabel: 'Workspace',
        }}
        mainToolbar={
          gridFullscreen
            ? undefined
            : {
                label: WORKSPACE_TOOLBAR_LABEL,
                dividerSides: '',
                // Five view tabs plus both relocated rail toggles exceed a phone row; wrap the
                // trailing controls below the left toggle so every button stays clickable (HS2-P9A21R).
                // Expanded search stays in its measured row.
                responsive: workspaceSearchOpen ? 'none' : mobile ? 'wrap' : 'trailing-priority',
                responsiveAt: 'narrow',
                safeAreaEdges: mobile ? ['block-start', 'inline-start', 'inline-end'] : undefined,
                // The collapsed left rail's toggle leads this zone and the collapsed right rail's toggle
                // trails it; the Workbench relocates both here.
                leading: header,
                trailing: headerActions,
              }
        }
        main={
          <main class="app-shell__main" data-work-area-focus-owner tabIndex={-1}>
            {/* The tab strip shares the main column's surface; in terminals mode no page header sits
                between it and the work area, so it draws the separator itself (HS2-WH6CCR). */}
            <ProjectTabBar
              tabs={tabs}
              minimizedProjects={minimizedProjects}
              mode={mode}
              projectStats={projectStats}
              workspaceAction={projectTabAction}
              dashboardsFolded={dashboardsFolded}
              mobile={mobile}
              surface="default"
              divider={mode === 'terminals'}
            />
            {overlay}
            {/* State banners belong to the header: they sit on its default surface and keep a gap above
                the work-area separator (HS2-STTE4M). */}
            {/* The banner and page-header slots render at every width, hidden when empty: Kerf's morph
                moves the keyed work area below when a sibling above it disappears, and without
                `moveBefore` (WebKit) that move closes any open popover inside it, such as Edit
                Command on a narrow-to-wide resize (HS2-FMKC4Q, KF-WDQE0R). */}
            <div class="app-shell__banner" hidden={!banner}>
              {banner}
            </div>
            {/* The page header belongs to the header area, so it sits on the header's default surface
                rather than the sunken main pane (HS2-YKB7HS). */}
            <div class="app-shell__page-header" hidden={!(mobileView || pageHeader)}>
              {mobileView ? <AppShellMobileViewHeader {...mobileView} /> : pageHeader}
            </div>
            {/* Stable data-keys so the morph matches the scroll container by identity, not position.
          The overlay/banner/pageHeader siblings above are conditional (HS2-H4MWDB: opening the
          ticket context menu toggles the overlay); without a key the shift rebuilds this subtree
          and the workspace loses its scrollTop. */}
            <div
              class="app-shell__work-area"
              data-key="app-shell-work-area"
              data-has-composer={String(Boolean(composer))}
              data-focus-ring={String(workAreaFocusRing)}
              tabIndex={0}
              aria-label="Ticket work area"
            >
              {composer && <div class="app-shell__composer">{composer}</div>}
              <section
                class="app-shell__workspace"
                data-key="app-shell-workspace"
                data-ticket-scroll-owner="workspace"
                data-presentation={workspacePresentation}
                // A phone column reaches the screen's bottom edge unless the expanded terminal drawer
                // owns that edge; its ticket scrollers then inset their content (HS2-4A29RR).
                data-bottom-edge={String(mobile && !terminalDrawerExpanded)}
                data-floating-controls={workspaceFloating ? 'true' : undefined}
                aria-label="Ticket Workspace"
              >
                {workspace}
              </section>
              {workspaceFloating}
              {minimizedTicketsAlone}
            </div>
            {/* Passive backdrop inside the Workbench's stacking context, so it paints under its overlay
            rails (z 41) and over everything else in the main column; Kerf's Workbench overlays have no
            backdrop of their own, so this dims the column and keeps a tap from reaching the control
            beneath it while `wireWorkbench` treats that tap as the outside press that closes the rail. */}
            {scrimVisible && <div class="app-shell__scrim" aria-hidden="true" />}
          </main>
        }
      />
      {announcerOn && announcer?.corner && !(leftRail && sidebarVisible) && announcer.corner}
      {/* Detached, the announcer floats in the top layer whatever the rails show (HS2-51X25Z). */}
      {announcerOn && announcer?.floating}
      {/* One keyed slot at every width: a top-layer popup here keeps its node, and so its presentation,
          when the layout crosses between phone and desktop or the corner announcer above it toggles
          (HS2-7VRFX0). Moving a node, even within the DOM, closes an open popover. */}
      <div class="app-shell__viewport-overlay" data-key="app-shell-viewport-overlay">
        {viewportOverlay}
      </div>
    </section>
  );
}

/**
 * The phone page header: Kerf's compact borderless toolbar Select switches the ticket view, sized to
 * the selected view name, beside the view's action (HS2-0SARDD). AppShell owns its markup; the Select
 * sizes itself inside its group (HS2-T35VN7, HS2-170JC3).
 */
function AppShellMobileViewHeader({ value, choices, action }: AppShellMobileView) {
  return (
    <Toolbar
      className="app-shell__mobile-view-header"
      dividerSides=""
      leading={
        <ToolbarControlGroup single appearance="borderless">
          <Select
            presentation="toolbar-borderless"
            size="compact"
            name="mobile-view"
            value={value}
            ariaLabel="Ticket View"
            choices={choices}
            renderSelected={(choice) => <span>{choice.label}</span>}
          />
        </ToolbarControlGroup>
      }
      // Kerf Toolbar accepts one standalone primary wa-button in `trailing` (KF-9N7K8S, HS2-F4P7ZA).
      trailing={action && <TicketViewAction action={action} />}
    />
  );
}
