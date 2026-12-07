import '@kerfjs/ui/nav-stack.css';
import './terminal-ticket-rail.css';

import { px } from '@kerfjs/ui/css-values';
import { NavStack, type NavStackView } from '@kerfjs/ui/nav-stack';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import { MINIMIZED_PROJECTS_LABEL, partitionMinimizedProjects } from '../project-minimization';
import { type MinimizedProjectChoice, minimizedProjectMenuItem } from './add-project-action';
import { PanelCollapseControl } from './panel-collapse-control';
import { SearchScopeToolbar } from './search-scope-toolbar';
import { inspectorToggle, type NavigationPanelParts, type SidebarPanelParts } from './sidebar-panel';
import { TicketViewAction, type TicketViewActionSpec } from './ticket-view-action';

/** The NavStack id of the workspace grid's ticket rail (`wireNavStack` finds it by this). */
export const TERMINAL_TICKET_RAIL_STACK_ID = 'terminal-ticket-rail-stack';
/** The rail's root view key; a pushed ticket's key is `ticket:<slug>`. */
export const TERMINAL_TICKET_RAIL_ROOT_KEY = 'root';

export interface TerminalTicketRailProps {
  /** Every open project, in tab order; minimized ones move into the Minimized Projects submenu. */
  projects: readonly { id: string; name: string }[];
  selectedProjectId: string;
  /**
   * The minimized projects with their tab status (HS2-2609BW). They leave the switcher's top level
   * and are listed under a final Minimized Projects submenu, drawn like Restore Project rows.
   */
  minimizedProjects?: readonly MinimizedProjectChoice[];
  views?: readonly { id: string; label: string }[];
  selectedViewId?: string;
  controls: SafeHtml;
  content: SafeHtml;
  /** The active search may widen from the selected view to every non-trashed ticket. */
  searchScope?: { allTickets: boolean; viewLabel: string };
  /**
   * The pushed ticket detail, when one is open: a stable view key and the detail surface's panel
   * parts (its toolbar `center`/`leading` and `trailing` zones, fixed `header`, and `content`).
   */
  detail?: { key: string; parts: SidebarPanelParts };
  title?: string;
  /** The rail view's primary action, rendered as literal Toolbar `trailing` content (HS2-F4P7ZA). */
  action?: TicketViewActionSpec;
}

/**
 * The rail's project switcher entries (HS2-2609BW): every open, non-minimized project as a checked
 * choice, then, only while any project is minimized, a final Minimized Projects item whose submenu
 * lists them with the Restore Project row presentation (HS2-R64JXA). Every row switches the rail to
 * its project; a minimized project stays minimized, as the switcher always treated it.
 */
export function terminalRailProjectMenuItems(
  projects: readonly { id: string; name: string }[],
  selectedProjectId: string,
  minimizedProjects: readonly MinimizedProjectChoice[] = [],
): PopupMenuEntry[] {
  const minimizedIds = minimizedProjects.map((item) => item.id),
    select = NAVIGATION_AND_TABS_ACTIONS.selectTerminalRailProject.value;
  const open: PopupMenuEntry[] = partitionMinimizedProjects(projects, (project) => project.id, minimizedIds).open.map(
    (project) => ({
      label: project.name,
      checked: project.id === selectedProjectId,
      action: select,
      attributes: { 'data-project-id': project.id },
    }),
  );
  if (minimizedProjects.length === 0) return open;
  return [
    ...open,
    ...(open.length > 0 ? [{ kind: 'divider' } as const] : []),
    {
      label: MINIMIZED_PROJECTS_LABEL,
      checked: minimizedIds.includes(selectedProjectId),
      attributes: { 'data-rail-minimized-projects': 'true' },
      submenu: minimizedProjects.map((item) => ({
        ...minimizedProjectMenuItem(item),
        checked: item.id === selectedProjectId,
        action: select,
      })),
    },
  ];
}

/** A static surface's panel parts as one pushed NavStack view (HS2-FY06N4). */
function detailView(key: string, parts: SidebarPanelParts): NavStackView {
  return {
    key,
    toolbar: {
      leading: parts.toolbar.leading,
      center: parts.toolbar.center,
      trailing: parts.toolbar.trailing,
    },
    header: parts.header,
    content: parts.content,
  };
}

/**
 * The workspace grid's ticket rail as a Workbench **navigation** panel (HS2-FY06N4, Kerf
 * `KF-WW33YJ`): a controlled NavStack whose root view lists the project's tickets and whose pushed
 * view is the selected ticket's detail. The active view's toolbar is the rail's only toolbar row —
 * Kerf's back control, the view's groups, then the panel's standard toggle, which relocates to the
 * workspace toolbar while the rail is collapsed — above that view's pinned header and its one
 * scrolling content. The app owns the view array; `wireNavStack` animates push and pop.
 */
export function terminalTicketRailPanel({
  projects,
  selectedProjectId,
  minimizedProjects = [],
  views = [],
  selectedViewId = 'all',
  controls,
  content,
  searchScope,
  detail,
  title = 'Queue',
  action,
}: TerminalTicketRailProps): NavigationPanelParts {
  const heading = searchScope?.allTickets ? (
    <ToolbarText text="All Tickets" size="xlarge-fixed" />
  ) : views.length ? (
    <>
      {/* Kerf's view-title Select: a 36px trigger flush with the list below, its caret beside the
          label, and an inset focus ring the rail's clipping ancestors never crop (HS2-HEYASQ,
          HS2-DAMHD1). */}
      <Select
        className="terminal-ticket-rail__view"
        presentation="title"
        focusRingInset
        maxTriggerWidth={px(192)}
        name="terminal-rail-view"
        value={selectedViewId}
        ariaLabel="Ticket Rail View"
        choices={views.map((view) => ({ value: view.id, label: view.label }))}
        renderSelected={(choice) => <span>{choice.label}</span>}
      />
    </>
  ) : (
    <ToolbarText text={title} size="xlarge-fixed" />
  );
  const root: NavStackView = {
    key: TERMINAL_TICKET_RAIL_ROOT_KEY,
    toolbar: {
      leading: (
        // The switcher is a PopupMenu rather than a Select so minimized projects can sit in a nested
        // submenu (HS2-2609BW); Kerf Select has no submenu. Each row is a checked choice.
        <ToolbarControlGroup single nestedDropdown appearance="borderless" content="text">
          <PopupMenu
            text={projects.find((project) => project.id === selectedProjectId)?.name ?? 'Projects'}
            rootAttributes={{ 'data-terminal-rail-project': selectedProjectId }}
            items={terminalRailProjectMenuItems(projects, selectedProjectId, minimizedProjects)}
          />
        </ToolbarControlGroup>
      ),
    },
    header: (
      <div class="terminal-ticket-rail__header" data-component="terminal-ticket-rail-header">
        {/* The shared WorkspaceControls fill the rail's leading zone, so they align with the chrome's
            project Select at the toolbar's inline inset; the center zone added a second zone gap
            (HS2-5BE8NE). The app-owned flex wrapper wraps the closed full-width view group and
            keeps open search inline as space allows. */}
        <Toolbar
          className="terminal-ticket-rail__controls"
          label="Ticket Rail Controls"
          dividerSides=""
          responsive="none"
          leading={
            <Row wrap flex className="terminal-ticket-rail__groups">
              {controls}
            </Row>
          }
        />
        {/* The Pane's header divider already draws the line under the pinned header; a toolbar divider
            here stacked a second line and read darker than every other separator (HS2-2703EK). */}
        <Toolbar
          className="terminal-ticket-rail__heading"
          dividerSides=""
          leading={heading}
          trailing={action && <TicketViewAction action={action} />}
        />
      </div>
    ),
    // The view's Pane owns the one scroller. In the sidebar it keeps the sidebar's normal surface,
    // not the sunken work surface (HS2-ZJX00P); `always` keeps the single line under the pinned
    // header that the sunken appearance used to draw by default (HS2-2703EK, HS2-VYJQZV).
    pane: { chromeDividers: 'always' },
    content: (
      <section
        class="terminal-ticket-rail__list"
        data-component="terminal-ticket-rail-list"
        aria-label="Project Tickets"
      >
        {content}
        {searchScope && <SearchScopeToolbar {...searchScope} />}
      </section>
    ),
  };
  return {
    label: 'Ticket rail',
    toolbar: { label: 'Ticket rail toolbar', dividerSides: '' },
    toggle: inspectorToggle('ticket rail'),
    navStack: {
      id: TERMINAL_TICKET_RAIL_STACK_ID,
      label: 'Ticket navigation',
      backLabel: 'Back to ticket list',
      // The pushed detail's ticket number follows Kerf's back control in the leading zone, so the back
      // control, the number, the actions, and the toggle share one row at the rail's narrowest width.
      toolbarConfig: { label: 'Ticket rail toolbar', dividerSides: '' },
      // The pinned header ends with the Pane's own line; the stack's chrome line under the project
      // toolbar doubled it (HS2-VYJQZV).
      separator: 'hidden',
      views: detail ? [root, detailView(detail.key, detail.parts)] : [root],
    },
  };
}

/**
 * The ticket rail rendered standalone from its navigation parts (the UX catalog): the same NavStack,
 * with the rail's collapse control as its persistent last toolbar group when `collapseControl` is set.
 */
export function TerminalTicketRail({
  collapseControl = false,
  ...props
}: TerminalTicketRailProps & { collapseControl?: boolean }) {
  const parts = terminalTicketRailPanel(props);
  return (
    <aside class="terminal-ticket-rail" data-component="terminal-ticket-rail" aria-label={parts.label}>
      <NavStack
        {...parts.navStack}
        panelToggle={collapseControl ? <PanelCollapseControl toggle={parts.toggle} side="right" /> : undefined}
      />
    </aside>
  );
}
