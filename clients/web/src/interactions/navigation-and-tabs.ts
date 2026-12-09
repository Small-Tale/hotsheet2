import { type TabBarFit, wireTabBars } from '@kerfjs/ui/wire-tab-bars';
import { delegate, delegateCapture, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type CorruptTicket, type FullTicket } from '../api';
import { corruptTicketKey } from '../components/corrupt-ticket-row';
import { PROJECT_TAB_BAR_ID, type ProjectTabBarMode } from '../components/project-tab-bar';
import { TERMINAL_DRAWER_TAB_BAR_ID } from '../components/terminal-drawer';
import { reorderDrawerTabIds } from '../drawer-tab-order';
import { statsOpenerEnabled } from '../feature-areas';
import { NAVIGATION_AND_TABS_ACTIONS, NAVIGATION_AND_TABS_TARGETS } from '../interaction-attrs/navigation-and-tabs';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { saveProjectTabOrder } from '../project-tab-order';
import { revealSnapTab } from '../snap-tab-reveal';
import type { TabDropPosition } from '../tab-order';
import { type TicketView } from '../ticket-views';
import { data } from './dom';
import { type Control, type Project } from './types';

/**
 * A tab's close button, found by the close action each app TabBarItem passes as `closeAction` rather than
 * Kerf's private close-button class (HS2-HJNN9T).
 */
const TAB_CLOSE_BUTTON = [
  TERMINALS_ACTIONS.closeProjectTab,
  TERMINALS_ACTIONS.closeTerminalTab,
  TERMINALS_ACTIONS.closeAiChatTab,
]
  .map((spec) => spec.selector)
  .join(', ');

/** Live application bindings used by this handler group. */
export interface NavigationAndTabInteractionsDependencies {
  /**
   * Move one project-strip tab before or after another over the whole shown order, placeholders
   * included, and re-rank every tab; `false` when nothing moved (HS2-76EZFJ).
   */
  readonly reorderProjectTabs: (sourceId: string, targetId: string, position: TabDropPosition) => boolean;
  readonly currentRememberedProjectRoots: () => string[];
  /** Every project tab key in shown order, local and remote together (HS2-NRBWGF). */
  readonly currentProjectTabOrder: () => string[];
  readonly project: () => Project | undefined;
  readonly persistDrawerTabOrder: (projectId: string, ids: readonly string[]) => void;
  readonly currentDrawerTabIds: (projectId: string) => string[];
  readonly focusDrawerTab: (projectId: string, id: string) => void;
  readonly revealCorruptTicket: (key: string) => Promise<void>;
  readonly queueCorruptTicketRepair: (key: string) => Promise<void>;
  readonly corruptTickets: Signal<CorruptTicket[]>;
  readonly selectedCorruptKey: Signal<string | undefined>;
  readonly selectedTicket: Signal<FullTicket | null>;
  readonly selectedTicketKeys: Signal<string[]>;
  ticketSelectionAnchor: string | undefined;
  readonly setInspectorVisible: (visible: boolean) => void;
  readonly error: Signal<string>;
  readonly statsProjectId: Signal<string | undefined>;
  readonly setShellMode: (mode: ProjectTabBarMode) => void;
  /** Show Systems, with one machine selected when named (HS2-DR0ZSQ, HS2-JF3EA3). */
  readonly selectSystemsMachine: (machineId: string | undefined) => void;
  readonly selectTerminalRailProject: (next: string) => void;
  /** Expand or collapse the grid sidebar's Minimized Projects group (HS2-RNW1YT). */
  readonly toggleGridSidebarMinimizedProjects: () => void;
  readonly selectTicketView: (next: TicketView, { refresh }?: { refresh?: boolean }) => void;
  readonly selectProjectTab: (next: string) => void;
  readonly retryProjectRestore: (root: string) => Promise<void>;
  /** Retry a remote placeholder tab's host now (HS2-WNK73S). */
  readonly retryRemoteProject: (projectId: string) => void;
  /** Ask the approving host to renew one remote approval in place (HS2-4B0KSD). */
  readonly renewRemoteApproval: (scope: string) => void;
  /** Hide one approval reminder until its next reminder day (HS2-4B0KSD). */
  readonly dismissRemoteApprovalReminder: (scope: string) => void;
  /** Pair a remote server again after its host revoked this computer (HS2-4B0KSD). */
  readonly reviewRemoteServer: (bindingId: string) => void;
  /** Kerf's public TabBar fit reports, which size the project strip's launcher (HS2-A2CSNB). */
  readonly onTabBarFit: (fit: TabBarFit) => void;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireNavigationAndTabInteractions(dependencies: NavigationAndTabInteractionsDependencies) {
  const lifetime = createScope();
  const {
    reorderProjectTabs,
    currentRememberedProjectRoots,
    currentProjectTabOrder,
    project,
    persistDrawerTabOrder,
    currentDrawerTabIds,
    focusDrawerTab,
    revealCorruptTicket,
    queueCorruptTicketRepair,
    corruptTickets,
    selectedCorruptKey,
    selectedTicket,
    selectedTicketKeys,
    setInspectorVisible,
    error,
    statsProjectId,
    setShellMode,
    selectTerminalRailProject,
    toggleGridSidebarMinimizedProjects,
    selectTicketView,
    selectProjectTab,
    retryProjectRestore,
    retryRemoteProject,
    renewRemoteApproval,
    dismissRemoteApprovalReminder,
    reviewRemoteServer,
    onTabBarFit,
  } = dependencies;
  lifetime.add(
    wireTabBars(document.body, {
      activation: 'manual',
      onReorder: ({ barId, sourceId, targetId, position }) => {
        if (barId === PROJECT_TAB_BAR_ID) {
          if (!reorderProjectTabs(sourceId, targetId, position)) return;
          localStorage.setItem('hotsheet.open-projects', JSON.stringify(currentRememberedProjectRoots()));
          // Remote tabs are not in that list; keep the mixed order across reloads (HS2-NRBWGF).
          saveProjectTabOrder(localStorage, currentProjectTabOrder());
          return;
        }
        if (barId !== TERMINAL_DRAWER_TAB_BAR_ID) return;
        const current = project();
        if (!current) return;
        persistDrawerTabOrder(
          current.id,
          reorderDrawerTabIds(currentDrawerTabIds(current.id), sourceId, targetId, position),
        );
        focusDrawerTab(current.id, sourceId);
      },
      // A narrower drawer (a window resize, or rail actions such as terminal search, HS2-TWZSZF) can
      // scroll the selected drawer tab out of its strip; Kerf reports each fit change, so bring the
      // selected tab back into view without moving focus. The strip snaps to tab starts, so the tab is
      // aligned at its own snap position; a nearest-edge scroll would settle on an earlier tab (HS2-R7ATJS).
      onFitChange: (fit) => {
        // The project strip sizes its launcher from the same public fit report (HS2-A2CSNB).
        onTabBarFit(fit);
        if (fit.barId !== TERMINAL_DRAWER_TAB_BAR_ID) return;
        for (const tab of document.querySelectorAll<HTMLElement>(
          `[data-tab-bar-id="${TERMINAL_DRAWER_TAB_BAR_ID}"] [role="tab"][aria-selected="true"]`,
        ))
          revealSnapTab(tab);
      },
    }),
  );
  lifetime.add(
    delegate(document.body, 'keydown', NAVIGATION_AND_TABS_TARGETS.tabRole.selector, (event, target) => {
      const keyboard = event as KeyboardEvent,
        key = keyboard.key;
      if (event.defaultPrevented) return;
      if ((key === 'Delete' || key === 'Backspace') && target.closest('[data-tab-kind]')) {
        event.preventDefault();
        target.closest<HTMLElement>('[data-tab-kind]')?.querySelector<HTMLButtonElement>(TAB_CLOSE_BUTTON)?.click();
        return;
      }
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(key)) return;
      if (target.closest('[data-component="tab-bar"]')) return;
      const tablist = target.closest<HTMLElement>('[role="tablist"]');
      if (!tablist) return;
      const tabs = [...tablist.querySelectorAll<HTMLElement>('[role="tab"]')].filter(
          (tab) => tab.closest('[role="tablist"]') === tablist && !tab.hasAttribute('disabled'),
        ),
        index = tabs.indexOf(target as HTMLElement);
      if (index < 0 || tabs.length < 2) return;
      event.preventDefault();
      const next =
        key === 'Home'
          ? 0
          : key === 'End'
            ? tabs.length - 1
            : key === 'ArrowLeft'
              ? (index - 1 + tabs.length) % tabs.length
              : (index + 1) % tabs.length;
      tabs[next].focus();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.revealCorruptTicket.selector, (_event, target) => {
      void revealCorruptTicket(data(target).corruptKey!);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.repairCorruptTicket.selector, (_event, target) => {
      void queueCorruptTicketRepair(data(target).corruptKey!);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.selectCorruptTicket.selector, (_event, target) => {
      const key = data(target).corruptKey;
      if (!key || !corruptTickets.value.some((ticket) => corruptTicketKey(ticket) === key)) return;
      selectedCorruptKey.value = key;
      selectedTicket.value = null;
      selectedTicketKeys.value = [];
      dependencies.ticketSelectionAnchor = undefined;
      setInspectorVisible(true);
      error.value = '';
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.setShellMode.selector, (_event, target) => {
      statsProjectId.value = undefined;
      setShellMode(data(target).shellMode as ProjectTabBarMode);
    }),
  );
  lifetime.add(
    // The rail's project PopupMenu rows, including its Minimized Projects submenu (HS2-2609BW).
    delegate(
      document.body,
      'click',
      NAVIGATION_AND_TABS_ACTIONS.selectTerminalRailProject.selector,
      (_event, target) => {
        const id = data(target).projectId;
        if (id) selectTerminalRailProject(id);
      },
    ),
  );
  lifetime.add(
    // The grid sidebar's Minimized Projects header (HS2-RNW1YT).
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.toggleGridSidebarMinimizedProjects.selector, () => {
      toggleGridSidebarMinimizedProjects();
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', 'kui-select[name="terminal-rail-view"]', (_event, target) => {
      selectTicketView((target as Control).value as TicketView);
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', 'kui-select[name="mobile-view"]', (_event, target) => {
      selectTicketView((target as Control).value as TicketView);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.selectSystemsMachine.selector, (_event, target) => {
      // Open in Systems without a known machine opens the screen on its current selection (HS2-JF3EA3).
      const machineId = data(target.closest<HTMLElement>('[data-machine-id]') ?? target).machineId;
      statsProjectId.value = undefined;
      dependencies.selectSystemsMachine(machineId);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.openProjectStats.selector, (_event, target) => {
      const current = project();
      if (!current) return;
      const requested = data(target).projectId;
      // An opener whose statistics feature is off opens nothing and must not switch tabs (HS2-CB0QBX).
      if (!statsOpenerEnabled(requested)) return;
      if (requested && requested !== 'all' && requested !== current.id) selectProjectTab(requested);
      statsProjectId.value = requested === 'all' ? undefined : requested || current.id;
      setShellMode('stats');
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.selectProjectTab.selector, (_event, target) => {
      selectProjectTab(data(target.closest<HTMLElement>('[data-tab-kind="project"]')!).projectId!);
    }),
  );
  // HS2-FBK850 and HS2-BS7N4T, interim until Kerf KF-YNJ6WK ships (remove with HS2-6CJJDB): beta.156
  // reveals a focused snap tab on focusin, so a mouse press on a partly hidden project or terminal
  // drawer tab scrolls it out from under the pointer and the click or context menu lands on the strip
  // instead of the tab. Replay the missed event on the pressed tab, so its own delegates select it or
  // open its menu; a drag never clicks, and a press elsewhere in the strip forgets it.
  let pressedTab: HTMLElement | undefined;
  const missedPressedTab = (event: Event, strip: Element) => {
    const pressed = pressedTab;
    pressedTab = undefined;
    if (!pressed?.isConnected || !strip.contains(pressed)) return undefined;
    return (event.target as Element).closest('[role="tab"], button, a, [role="menuitem"]') ? undefined : pressed;
  };
  lifetime.add(
    delegateCapture(
      document.body,
      'pointerdown',
      `[data-tab-bar-id="${PROJECT_TAB_BAR_ID}"], [data-tab-bar-id="${TERMINAL_DRAWER_TAB_BAR_ID}"]`,
      (event) => {
        pressedTab = (event.target as Element).closest<HTMLElement>('[role="tab"]') ?? undefined;
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      `[data-tab-bar-id="${PROJECT_TAB_BAR_ID}"], [data-tab-bar-id="${TERMINAL_DRAWER_TAB_BAR_ID}"]`,
      (event, strip) => {
        missedPressedTab(event, strip)?.click();
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'contextmenu',
      `[data-tab-bar-id="${PROJECT_TAB_BAR_ID}"], [data-tab-bar-id="${TERMINAL_DRAWER_TAB_BAR_ID}"]`,
      (event, strip) => {
        const pressed = missedPressedTab(event, strip);
        if (!pressed) return;
        event.preventDefault();
        const pointer = event as MouseEvent;
        pressed.dispatchEvent(
          new MouseEvent('contextmenu', {
            bubbles: true,
            cancelable: true,
            composed: true,
            clientX: pointer.clientX,
            clientY: pointer.clientY,
            screenX: pointer.screenX,
            screenY: pointer.screenY,
            button: pointer.button,
            buttons: pointer.buttons,
            altKey: pointer.altKey,
            ctrlKey: pointer.ctrlKey,
            metaKey: pointer.metaKey,
            shiftKey: pointer.shiftKey,
          }),
        );
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'change', 'kui-select[name="mobile-project"]', (_event, target) => {
      selectProjectTab((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.retryProjectRestore.selector, (_event, target) => {
      const root = data(target).projectRoot;
      if (root) void retryProjectRestore(root);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.retryRemoteProject.selector, (_event, target) => {
      const id = data(target).projectId;
      if (id) retryRemoteProject(id);
    }),
  );
  const scopeOf = (target: Element) => target.getAttribute('data-remote-scope') ?? '';
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.renewRemoteApproval.selector, (_event, target) => {
      const scope = scopeOf(target);
      if (scope) renewRemoteApproval(scope);
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      NAVIGATION_AND_TABS_ACTIONS.dismissRemoteApprovalReminder.selector,
      (_event, target) => {
        const scope = scopeOf(target);
        if (scope) dismissRemoteApprovalReminder(scope);
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', NAVIGATION_AND_TABS_ACTIONS.reviewRemoteServer.selector, (_event, target) => {
      const scope = scopeOf(target);
      if (scope) reviewRemoteServer(scope);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
