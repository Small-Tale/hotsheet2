import '@kerfjs/ui/foundation.css';
import '@kerfjs/ui/webawesome.css';
import '@awesome.me/webawesome/dist/components/button/button.js';
import '@awesome.me/webawesome/dist/components/qr-code/qr-code.js';
import '@awesome.me/webawesome/dist/components/checkbox/checkbox.js';
// Kerf's Catalog composes a Workbench of Panes, Toolbars, and Lists and owns only its stage CSS, so
// the demo loads each composed primitive's stylesheet (Kerf 5.0.0-beta.55).
import '@kerfjs/ui/workbench.css';
import '@kerfjs/ui/pane.css';
import '@kerfjs/ui/toolbar.css';
import '@kerfjs/ui/text.css';
import '@kerfjs/ui/row.css';
import '@kerfjs/ui/list.css';
import '@kerfjs/ui/list-item.css';
import '@kerfjs/ui/list-header.css';
import '@kerfjs/ui/list-inset-text.css';
import '@kerfjs/ui/catalog.css';
import '@kerfjs/ui/floating-toolbar.css';
import '@kerfjs/ui/tab-bar.css';
import '@kerfjs/ui/select/register';
import '@kerfjs/ui/popup-menu/register';
// DialogSurface close requests and chrome measurement, from the browser entry only: the register
// touches the document as it loads (Kerf UI 5.0.0-beta.106), which node-environment unit tests lack.
import '@kerfjs/ui/surface-scaffold/register';
import '@kerfjs/ui/document.css';
import '../hot-sheet-tokens.css';
import './style.css';

import { closedPopupMenuRoot, isPopupMenuOpen } from '@kerfjs/ui/popup-menu';
import { wirePinnablePopover } from '@kerfjs/ui/surface-scaffold';
import { revealCatalogEntry, wireCatalog } from '@kerfjs/ui/wire-catalog';
import { wireChoiceChips } from '@kerfjs/ui/wire-choice-chips';
import { wireColumnTracks } from '@kerfjs/ui/wire-column-tracks';
import { wireForms } from '@kerfjs/ui/wire-forms';
import { wireOverlaySheets } from '@kerfjs/ui/wire-overlay-sheets';
import { wireScrollDividers } from '@kerfjs/ui/wire-scroll-dividers';
import { wireTextFields } from '@kerfjs/ui/wire-text-fields';
import { wireToolbarVisibility } from '@kerfjs/ui/wire-toolbar-visibility';
import { delegate, mount } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { TERMINAL_VISIBILITY_SCROLL_TARGET } from '../components/terminal-visibility-dialog';
import { eventTargetsContextMenu } from '../components/ticket-row-context-menu';
import { type ContextPopupMenuElement, openContextPopupMenu } from '../context-menu-position';
import { withControlledOpen } from '../controlled-open';
import { allFeaturesOn, featureSettings } from '../feature-areas';
import { wireTopLayerOverlays } from '../top-layer-overlay';
import { wireTicketRailToolbarVisibility, wireWorkspaceToolbarVisibility } from '../workspace-toolbar-visibility';
import { wireActionLog } from './action-log';
import { DemoApp } from './components/demo-app';
import {
  applyDisplayPreferences,
  backgroundStyle,
  collapsed,
  contextMenu,
  increasedContrast,
  reducedMotion,
  saveDisplayPreferences,
  selectDemo,
  selectedId,
  settingsCollapsed,
  tabContextMenu,
  theme,
  uxReviewProject,
} from './components/demo-state';
import { DEMO_ACTIONS } from './demo-actions';
import { listen } from './demo-module';
import { demoEntry, wireDemoModules } from './registry';
import { repositoryDemoFileMenu } from './repository-status-demo';
import { terminalDashboardContextMenu } from './terminal-components-demo';
import { ticketGroupSettings } from './ticket-group-demo';
import { attachmentDemoMenu } from './ticket-metadata-demo';

// The catalog reviews every production component, so every feature area is on here (HS2-3GJZGG); the
// Features demo shows the defaults and the quiet workspace.
featureSettings.value = allFeaturesOn();

const root = document.querySelector<HTMLElement>('#ux-demo')!;
// Every delegated demo listener on `root` registers its disposer here, so the catalog's wiring has one
// teardown (`demoListeners.dispose()`) instead of hundreds of discarded disposers (HS2-G838PZ).
const demoListeners = createScope();
applyDisplayPreferences();
mount(root, withControlledOpen(root, DemoApp));
demoListeners.add(wireToolbarVisibility(root));
demoListeners.add(wireScrollDividers(root, { targets: [TERMINAL_VISIBILITY_SCROLL_TARGET] }));
demoListeners.add(wireChoiceChips(root));
demoListeners.add(wireColumnTracks(root));
demoListeners.add(wireForms(root));
demoListeners.add(wireOverlaySheets(root));
for (const surface of root.querySelectorAll<HTMLElement>('[data-component="pinnable-popover-surface"]'))
  demoListeners.add(wirePinnablePopover(surface));
demoListeners.add(wireTextFields(root));
demoListeners.add(wireWorkspaceToolbarVisibility(root));
demoListeners.add(wireTicketRailToolbarVisibility(root));
// Every demo module installs its own interactions, in their original registration order.
demoListeners.add(wireDemoModules(root));
// The catalog-wide Action Log records the selected entry's actions and reports (HS2-89692E).
demoListeners.add(wireActionLog(root));
// Demo stages render context-mode PopupMenus statically; keep every one open so the catalog shows
// the menu itself (the app opens them from its own signals, HS2-2EHD8R).
// A menu a demo opened from a button carries that button as its trigger, so it anchors there as in
// the app (HS2-52JZA3).
const triggeredDemoMenus: readonly (readonly [string, () => unknown])[] = [
  ['ticket', () => contextMenu.value],
  ['ticket', () => ticketGroupSettings.menu.value],
  ['terminal', () => terminalDashboardContextMenu.value],
  ['attachment', () => attachmentDemoMenu.value],
  ['repository-file', () => repositoryDemoFileMenu.value],
];
const triggeredDemoMenuState = (surface: string | undefined) =>
  triggeredDemoMenus
    .filter(([id]) => id === surface)
    .map(([, state]) => state())
    .find((state) => typeof state === 'object' && state !== null && 'trigger' in state && Boolean(state.trigger));
const demoMenuRequest = (surface: string | undefined) =>
  triggeredDemoMenus
    .filter(([id]) => id === surface)
    .map(([, state]) => state())
    .find((state) => typeof state === 'object' && state !== null);
// A signal-owned menu opens once per request, as production's opener does (HS2-S1EE53). Escape or a
// selection hides it before the deferred state clear unmounts it; reopening it for an unrelated render
// in that gap would coalesce the popover's queued closing `toggle` into open->open, so the close never
// reaches the dismissal helper and the menu stays open (HS2-SP5Q1W). Static specimens stay open.
const openedDemoMenuRequests = new WeakMap<ContextPopupMenuElement, unknown>();
const openStagedContextMenus = () => {
  for (const menu of root.querySelectorAll<ContextPopupMenuElement>('[data-context-menu]')) {
    if (isPopupMenuOpen(menu)) continue;
    const request = demoMenuRequest(menu.dataset.contextMenu);
    if (request !== undefined && openedDemoMenuRequests.get(menu) === request) continue;
    openContextPopupMenu(menu, triggeredDemoMenuState(menu.dataset.contextMenu));
    if (request !== undefined && isPopupMenuOpen(menu)) openedDemoMenuRequests.set(menu, request);
  }
};
new MutationObserver(openStagedContextMenus).observe(root, { childList: true, subtree: true });
// Magnified terminals are manual popovers in the top layer, as in the app (HS2-Z9PQSC).
demoListeners.add(wireTopLayerOverlays(root));
openStagedContextMenus();
// The app clears its menu signals through capture-phase Escape and outside-press listeners; the
// demo's bubble-phase handlers run after Kerf's menu has consumed the key, so mirror the menu's own
// close (its top-level panel's popover `toggle`, not a closing submenu) into the demo state.
demoListeners.add(
  listen(
    root,
    'toggle',
    (event) => {
      const surface = closedPopupMenuRoot(event)?.dataset.contextMenu;
      if (!surface) return;
      // A selection hides the menu before its item click reaches the delegated handlers (microtasks flush
      // between listeners), so clear the state in a later task, after that click has finished dispatching.
      window.setTimeout(() => {
        if (surface === 'ticket') contextMenu.value = undefined;
        else if (surface === 'app-tab') tabContextMenu.value = undefined;
      }, 0);
    },
    // A popover's `toggle` does not bubble.
    { capture: true },
  ),
);
// Kerf owns the catalog chrome: selection (mirrored into `?component=` by `selectDemo` alone), the sidebar
// (a transient overlay on a small screen through the app-owned `collapsed` flag), and the theme,
// contrast, reduced-motion, and preview-background controls (HS2-HMVBZW).
demoListeners.add(
  wireCatalog(root, {
    collapsed,
    settingsCollapsed,
    toggleSettingsAction: 'toggle-settings',
    onSelect: selectDemo,
    onUxReviewProject: (directory) => (uxReviewProject.value = directory),
    onToggleSidebar: () => {
      collapsed.value = !collapsed.value;
      saveDisplayPreferences();
    },
    onToggleTheme: () => {
      theme.value = theme.value === 'dark' ? 'light' : 'dark';
      applyDisplayPreferences();
      saveDisplayPreferences();
    },
    onToggleContrast: () => {
      increasedContrast.value = !increasedContrast.value;
      applyDisplayPreferences();
      saveDisplayPreferences();
    },
    onToggleMotion: () => {
      reducedMotion.value = !reducedMotion.value;
      applyDisplayPreferences();
      saveDisplayPreferences();
    },
    onSelectBackground: (style) => {
      backgroundStyle.value = style;
      saveDisplayPreferences();
    },
    // No `urlParam`: `selectDemo` already mirrors the selection, and a second replaceState per
    // selection hits WebKit's 100-per-10-seconds history limit in a fast catalog walk (HS2-Y45SRZ).
    revealSelection: true,
  }),
);
revealCatalogEntry(root, selectedId.value, { block: 'center' });
demoListeners.add(
  delegate(root, 'click', DEMO_ACTIONS.resetSettings.selector, () => {
    demoEntry(selectedId.value)?.reset?.(root);
  }),
);
demoListeners.add(
  listen(
    window,
    'pointerdown',
    (event) => {
      if (contextMenu.value && !eventTargetsContextMenu(event)) contextMenu.value = undefined;
      if (tabContextMenu.value && !eventTargetsContextMenu(event, '[data-context-menu="app-tab"]'))
        tabContextMenu.value = undefined;
    },
    { capture: true },
  ),
);
demoListeners.add(
  listen(window, 'keydown', (event) => {
    if (event.key === 'Escape') contextMenu.value = undefined;
  }),
);
