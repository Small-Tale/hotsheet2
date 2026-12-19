import {
  type ResizableRegionAxis,
  type ResizableRegionEdge,
  resizeRegionFromPointer,
} from '@kerfjs/ui/resizable-region';
import { delegate, delegateCapture, effect, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type TicketRow as WireTicketRow } from '../api';
import { type AppRegionId, normalizeAppRegionSize, terminalDrawerDragDecision } from '../app-region-resize';
import { boardColumnHolds } from '../board-pagination';
import { createCommandHold } from '../command-hold';
import { type DismissibleContextMenu, wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { type ProjectTabBarMode } from '../components/project-tab-bar';
import { type AppTabMenuState } from '../components/project-tab-context-menu';
import { type RepositoryFileMenu } from '../components/repository-status-popover';
import { type SavedViewContextMenuState } from '../components/saved-view-context-menu';
import { type TerminalEditMenuState } from '../components/terminal-edit-menu';
import { type TerminalVisibilityMenuState } from '../components/terminal-visibility-dialog';
import { groupMemberKeys, ticketRowKey } from '../components/ticket-collection-interactions';
import { type WorkspaceViewMode } from '../components/workspace-header';
import {
  type ContextPopupMenuElement,
  reanchorReplacedContextPopupMenus,
  revealContextPopupMenu,
} from '../context-menu-position';
import { dragLeftElement } from '../drag-leave';
import type { TicketGroupsController } from '../features/ticket-groups';
import { INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import { SEARCH_AND_COMPOSER_TARGETS } from '../interaction-attrs/search-and-composer';
import { SHELL_AND_GLOBAL_ACTIONS, SHELL_AND_GLOBAL_TARGETS } from '../interaction-attrs/shell-and-global';
import { TICKET_GROUP_TARGETS } from '../interaction-attrs/ticket-groups';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { matchesShortcut, type ShortcutChord } from '../keyboard-shortcuts';
import { type OvernightWindow } from '../overnight-timeline';
import {
  acceptsProjectTabFileDrag,
  clearProjectTabDropTarget,
  markProjectTabDropTarget,
  projectTabDroppedFiles,
} from '../project-tab-file-drop';
import { requireData } from '../required-data';
import { SETTINGS_SELECTION_MENU_SURFACE, settingsSelectionMenu } from '../settings-selection-state';
import { cycleTabId } from '../tab-cycle';
import { terminalClearKeyTarget } from '../terminal-clear';
import { TERMINAL_DRAWER_RESIZE_END_EVENT, TERMINAL_RAIL_RESIZE_END_EVENT } from '../terminal-viewport';
import { type BulkTicketAction } from '../ticket-bulk-operations';
import { ticketClipboardAction } from '../ticket-clipboard-shortcuts';
import { clearTicketDropTarget, markTicketDropTarget } from '../ticket-drop-target';
import { ticketGroupDropTarget } from '../ticket-group-state';
import { ticketGroupKey, ticketGroupValue } from '../ticket-groups';
import { type ClipboardTicket, type TicketHistory } from '../ticket-operations';
import { data } from './dom';
import { type AttachmentMenu, type Project } from './types';

/** Let the focused editor own its keys while the media gallery is open. */
export function galleryKeyTargetsTextField(event: Event): boolean {
  return event
    .composedPath()
    .some(
      (target) =>
        target instanceof HTMLElement &&
        target.matches(
          'input, textarea, select, kui-select, [role="textbox"], [contenteditable]:not([contenteditable="false"])',
        ),
    );
}

/** Live application bindings used by this handler group. */
export interface ShellAndGlobalInteractionsDependencies {
  /**
   * The keyboard command that minimizes the active ticket reader or the open new-ticket composer, or
   * restores a minimized one (HS2-Q8WF64, HS2-3JR0ZH).
   */
  readonly minimizedReaderControls: {
    toggle: (activeReaderId: string | undefined, composerOpen?: boolean) => void;
  };
  /** The rails' Workbench `collapsed` signals, driven by `wireWorkbench` on a phone (HS2-Y1B1Y1). */
  readonly sidebarCollapsed: Signal<boolean>;
  readonly inspectorCollapsed: Signal<boolean>;
  readonly setInspectorVisible: (visible: boolean) => void;
  readonly setSidebarVisible: (visible: boolean) => void;
  readonly sidebarVisible: Signal<boolean>;
  appRegionResizeDrag:
    | {
        id: AppRegionId;
        axis: ResizableRegionAxis;
        edge: ResizableRegionEdge;
        startPoint: number;
        startSize: number;
        pendingSize: number;
        collapseRequested?: boolean;
        region: HTMLElement;
        handle: HTMLElement;
        frame?: number;
      }
    | undefined;
  readonly appRegionSize: (id: AppRegionId) => number;
  readonly setTerminalDrawerVisible: (visible: boolean, refresh?: boolean) => void;
  readonly setAppRegionSize: (id: AppRegionId, size: number) => void;
  readonly terminalDrawerMax: Signal<number>;
  readonly terminalDrawerMin: Signal<number>;
  readonly syncTerminalDrawerMaximum: () => void;
  readonly updateTerminalDrawerBounds: (target: HTMLElement, rect?: Pick<DOMRectReadOnly, 'width' | 'height'>) => void;
  /** A ticket drag in progress; `wholeGroup` marks a dragged board group (HS2-4AYKJK). */
  draggedTickets: { keys: string[]; source: Project; wholeGroup?: boolean } | undefined;
  readonly project: () => Project | undefined;
  readonly selectedTicketKeys: Signal<string[]>;
  readonly tickets: Signal<WireTicketRow[]>;
  readonly history: (projectId?: string) => TicketHistory;
  readonly executeBulkTicketAction: (action: BulkTicketAction, targetSlugs?: string[]) => Promise<boolean>;
  readonly copyDraggedTickets: (destination: Project, drag: { keys: string[]; source: Project }) => Promise<void>;
  /** Group membership changes made by drag and drop (HS2-PRXD39). */
  readonly ticketGroups: Pick<TicketGroupsController, 'disabledReason' | 'setGroup'>;
  readonly projects: Signal<Project[]>;
  readonly capturingShortcutId: Signal<string | undefined>;
  readonly keyboardShortcutOverrides: Signal<Record<string, ShortcutChord>>;
  readonly isEditableEvent: (event: Event) => boolean;
  readonly appleShortcutPlatform: boolean;
  readonly openWorkspaceSearchShortcut: () => Promise<void>;
  readonly inspectorVisible: Signal<boolean>;
  readonly terminalDrawerVisible: Signal<boolean>;
  readonly switchWorkspaceView: (mode: WorkspaceViewMode) => void;
  readonly setShellMode: (mode: ProjectTabBarMode) => void;
  readonly shellMode: Signal<ProjectTabBarMode>;
  readonly statsProjectId: Signal<string | undefined>;
  readonly selectedProjectId: Signal<string>;
  readonly selectProjectTab: (next: string) => void;
  readonly currentDrawerTabIds: (projectId: string) => string[];
  readonly terminalDrawerSelected: Signal<string>;
  readonly selectDrawerItem: (id: string) => void;
  readonly openTicketComposer: (trigger?: HTMLElement) => void;
  readonly addNewTicketFiles: (files: FileList | File[]) => Promise<void>;
  readonly ticketWorkAreaFocused: () => boolean;
  readonly ordinaryTextSelected: () => boolean;
  clipboard: { tickets: ClipboardTicket[]; cut: boolean; source: Project } | undefined;
  readonly copySelection: (cut: boolean) => void;
  readonly pasteSelection: () => Promise<void>;
  readonly ticketContextMenu: Signal<
    { x: number; y: number; ticketKey: string; hideUpNext?: boolean; group?: string } | undefined
  >;
  readonly appTabContextMenu: Signal<AppTabMenuState | undefined>;
  readonly terminalContextMenu: Signal<{ key: string; x: number; y: number } | undefined>;
  /** Long-press terminal edit menu (HS2-KKP8YJ). */
  readonly terminalEditMenu: Signal<TerminalEditMenuState | undefined>;
  readonly terminalVisibilityContextMenu: Signal<TerminalVisibilityMenuState | undefined>;
  readonly savedViewMenu: Signal<SavedViewContextMenuState | undefined>;
  readonly driveOptionsOpen: Signal<boolean>;
  readonly repositoryFileMenu: Signal<RepositoryFileMenu | undefined>;
  readonly attachmentMenu: Signal<AttachmentMenu | undefined>;
  commandLongPressFired: boolean;
  readonly openCommandHistory: (commandId: string) => Promise<void>;
  readonly attachmentGalleryUrl: Signal<string | undefined>;
  readonly shiftGallery: (delta: number) => void;
  readonly resetAttachmentGallery: (url?: string) => void;
  readonly magnifiedTerminalKey: Signal<string | undefined>;
  readonly completePointerDetailsFinish: () => void;
  readonly schedulePointerDetailsFinish: () => void;
  /** App Settings › Features (HS2-3GJZGG): a switch saves its feature at once; Restore Defaults clears all. */
  readonly features?: {
    setFeature: (id: string, on: boolean, restore: (checked: boolean) => void) => void;
    restoreDefaults: () => void;
  };
  /** Standby (HS2-EQVZTZ): forced entry from the moon button, exit by click or tap, and its settings. */
  readonly standby?: {
    enter: () => void;
    exit: () => void;
    saveSettings: (form: HTMLElement) => void;
    /** The away digest (HS2-JJ9RYN): Dismiss or its close button, "Show What Needs Me", and a row's action. */
    dismissAwayDigest?: () => void;
    showWhatNeedsMe?: () => void;
    openAwayEvent?: (projectId: string, slug: string) => void;
    /** Stats' Overnight window select (HS2-9AN4DN). */
    setOvernightWindow?: (window: OvernightWindow) => void;
    /** Include or ignore a detected disk in host health (HS2-NHK8V8). */
    chooseHostDisk?: (id: string, monitor: boolean, restore?: () => void) => void;
    /** Forget a saved disk, and the Add Disk dialog (HS2-KBVZV1). */
    forgetHostDisk?: (id: string) => void;
    addHostDisk?: { open: () => void; input: (value: string) => void; submit: () => void; cancel: () => void };
  };
}

/** Register this group only when the application wiring owner invokes it. */
export function wireShellAndGlobalInteractions(dependencies: ShellAndGlobalInteractionsDependencies) {
  const lifetime = createScope();
  const {
    sidebarCollapsed,
    inspectorCollapsed,
    setInspectorVisible,
    setSidebarVisible,
    appRegionSize,
    setTerminalDrawerVisible,
    setAppRegionSize,
    terminalDrawerMax,
    terminalDrawerMin,
    syncTerminalDrawerMaximum,
    updateTerminalDrawerBounds,
    project,
    selectedTicketKeys,
    tickets,
    history,
    executeBulkTicketAction,
    copyDraggedTickets,
    projects,
    capturingShortcutId,
    keyboardShortcutOverrides,
    isEditableEvent,
    appleShortcutPlatform,
    openWorkspaceSearchShortcut,
    terminalDrawerVisible,
    switchWorkspaceView,
    setShellMode,
    shellMode,
    statsProjectId,
    selectedProjectId,
    selectProjectTab,
    currentDrawerTabIds,
    terminalDrawerSelected,
    selectDrawerItem,
    openTicketComposer,
    addNewTicketFiles,
    ticketWorkAreaFocused,
    ordinaryTextSelected,
    copySelection,
    pasteSelection,
    ticketContextMenu,
    ticketGroups,
    appTabContextMenu,
    terminalContextMenu,
    terminalEditMenu,
    terminalVisibilityContextMenu,
    savedViewMenu,
    driveOptionsOpen,
    repositoryFileMenu,
    attachmentMenu,
    openCommandHistory,
    attachmentGalleryUrl,
    shiftGallery,
    resetAttachmentGallery,
    magnifiedTerminalKey,
    completePointerDetailsFinish,
    schedulePointerDetailsFinish,
    standby,
    minimizedReaderControls,
    features,
  } = dependencies;
  // Every right-rail surface shares the Workbench's standard toggle, in the open rail's toolbar or
  // relocated to the workspace toolbar while the rail is collapsed (HS2-QQW6CT).
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.toggleTicketInspector.selector, () => {
      setInspectorVisible(inspectorCollapsed.value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.toggleProjectSidebar.selector, () => {
      setSidebarVisible(sidebarCollapsed.value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.enterStandby.selector, () => {
      standby?.enter();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.exitStandby.selector, (event) => {
      event.preventDefault();
      standby?.exit();
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', SHELL_AND_GLOBAL_ACTIONS.saveStandbySettings.selector, (_event, target) => {
      standby?.saveSettings(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', SHELL_AND_GLOBAL_ACTIONS.setFeature.selector, (_event, target) => {
      // Each switch submits its feature id as its value.
      const input = target as HTMLInputElement;
      if (input.value)
        features?.setFeature(input.value, input.checked, (checked) => {
          // Restore the live property even if the confirmed value's attribute did not change.
          if (input.isConnected) input.checked = checked;
        });
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.restoreFeatureDefaults.selector, () => {
      features?.restoreDefaults();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.dismissAwayDigest.selector, () => {
      standby?.dismissAwayDigest?.();
    }),
  );
  // The close button and Escape ask to close; clear the state in the same turn (controlled-open).
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-away-digest]', () => {
      standby?.dismissAwayDigest?.();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.showWhatNeedsMe.selector, () => {
      standby?.showWhatNeedsMe?.();
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', 'kui-select[name="stats-overnight-window"]', (_event, target) => {
      const value = (target as HTMLElement & { value: string }).value;
      if (value === 'standby' || value === '12h' || value === '24h') standby?.setOvernightWindow?.(value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.chooseHostDisk.selector, (_event, target) => {
      const { diskId, diskMonitor } = data(target);
      if (diskId) standby?.chooseHostDisk?.(diskId, diskMonitor === 'true');
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', SHELL_AND_GLOBAL_ACTIONS.toggleHostDisk.selector, (_event, target) => {
      const name = target.getAttribute('name') ?? '';
      if (!name.startsWith('host-disk:')) return;
      const control = target as HTMLInputElement;
      standby?.chooseHostDisk?.(name.slice('host-disk:'.length), control.checked, () => {
        // A rendered checked attribute does not reset a native input after the user edits it.
        if (control.isConnected) control.checked = control.defaultChecked;
      });
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.openAddHostDisk.selector, () => {
      standby?.addHostDisk?.open();
    }),
  );
  lifetime.add(
    delegate(document.body, 'input', SHELL_AND_GLOBAL_TARGETS.hostDiskPath.selector, (_event, field) => {
      standby?.addHostDisk?.input((field as HTMLInputElement).value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', SHELL_AND_GLOBAL_ACTIONS.submitAddHostDisk.selector, (event) => {
      event.preventDefault();
      standby?.addHostDisk?.submit();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.cancelAddHostDisk.selector, () => {
      standby?.addHostDisk?.cancel();
    }),
  );
  // The close button and Escape ask to close; clear the state in the same turn (controlled-open).
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-add-host-disk-dialog]', () => {
      standby?.addHostDisk?.cancel();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.forgetHostDisk.selector, (_event, target) => {
      const { diskId } = data(target);
      if (diskId) standby?.forgetHostDisk?.(diskId);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', SHELL_AND_GLOBAL_ACTIONS.openAwayEvent.selector, (_event, target) => {
      const { projectId, ticketSlug } = data(target);
      if (projectId && ticketSlug) standby?.openAwayEvent?.(projectId, ticketSlug);
    }),
  );
  lifetime.add(
    delegate(document.body, 'pointerdown', '[data-kui-resize-handle]', (event, target) => {
      const handle = target as HTMLElement,
        region = handle.closest<HTMLElement>('[data-workbench-rail], [data-workbench-drawer]'),
        id = handle.dataset.regionId;
      if (!region || region.dataset.collapsed === 'true') return;
      // The rails are driven by Kerf's `wireWorkbench`; only the terminal drawer keeps the app's own drag
      // (its measured maximum and drag-past-minimum collapse, HS2-P289N2). A rail drag is only recorded,
      // so terminals hold their geometry until it ends instead of refitting every frame (HS2-85Y420).
      if (id !== 'app-bottom-drawer') {
        if ((event as PointerEvent).button === 0) document.body.dataset.resizingRegion = 'horizontal';
        return;
      }
      event.preventDefault();
      const axis = (region.dataset.axis ?? 'horizontal') as ResizableRegionAxis;
      dependencies.appRegionResizeDrag = {
        id,
        axis,
        edge: (region.dataset.edge ?? 'end') as ResizableRegionEdge,
        startPoint: axis === 'horizontal' ? (event as PointerEvent).clientX : (event as PointerEvent).clientY,
        startSize: appRegionSize(id),
        pendingSize: appRegionSize(id),
        region,
        handle,
      };
      region.dataset.resizing = 'true';
      document.body.dataset.resizingRegion = axis;
    }),
  );
  lifetime.add(
    delegate(document.body, 'keydown', '[data-kui-resize-handle]', (event, target) => {
      const keyboard = event as KeyboardEvent,
        handle = target as HTMLElement,
        region = handle.closest<HTMLElement>('[data-workbench-rail], [data-workbench-drawer]'),
        id = handle.dataset.regionId;
      if (!region || id !== 'app-bottom-drawer') return;
      const axis = (region.dataset.axis ?? 'horizontal') as ResizableRegionAxis;
      if (
        (axis === 'horizontal' && !['ArrowLeft', 'ArrowRight'].includes(keyboard.key)) ||
        (axis === 'vertical' && !['ArrowUp', 'ArrowDown'].includes(keyboard.key))
      )
        return;
      event.preventDefault();
      const direction = ['ArrowRight', 'ArrowDown'].includes(keyboard.key) ? 1 : -1,
        edge = (region.dataset.edge ?? 'end') as ResizableRegionEdge,
        raw = resizeRegionFromPointer(appRegionSize(id), direction * 16, edge);
      if (appRegionSize(id) <= terminalDrawerMin.value && raw < terminalDrawerMin.value) {
        setTerminalDrawerVisible(false);
        return;
      }
      setAppRegionSize(id, raw);
    }),
  );
  window.addEventListener(
    'pointermove',
    (event) => {
      const drag = dependencies.appRegionResizeDrag;
      if (!drag) return;
      const point = drag.axis === 'horizontal' ? event.clientX : event.clientY,
        raw = resizeRegionFromPointer(drag.startSize, point - drag.startPoint, drag.edge);
      if (drag.id === 'app-bottom-drawer') {
        const decision = terminalDrawerDragDecision(raw, terminalDrawerMax.value, terminalDrawerMin.value);
        drag.pendingSize = decision.size;
        drag.collapseRequested = decision.collapse;
      } else drag.pendingSize = normalizeAppRegionSize(drag.id, raw);
      if (drag.frame !== undefined) return;
      drag.frame = requestAnimationFrame(() => {
        drag.frame = undefined;
        drag.region.style.setProperty('--kui-resizable-region-size', `${drag.pendingSize}px`);
        drag.handle.setAttribute('aria-valuenow', String(drag.pendingSize));
      });
    },
    { signal: lifetime.signal },
  );
  window.addEventListener('resize', syncTerminalDrawerMaximum, { signal: lifetime.signal });
  function finishAppRegionResize() {
    const drag = dependencies.appRegionResizeDrag;
    if (!drag && document.body.dataset.resizingRegion === 'horizontal') {
      // Kerf's own pointerup on the app root has already applied the rail's final size (HS2-85Y420).
      delete document.body.dataset.resizingRegion;
      requestAnimationFrame(() => window.dispatchEvent(new CustomEvent(TERMINAL_RAIL_RESIZE_END_EVENT)));
      return;
    }
    if (!drag) return;
    if (drag.frame !== undefined) cancelAnimationFrame(drag.frame);
    dependencies.appRegionResizeDrag = undefined;
    delete drag.region.dataset.resizing;
    delete document.body.dataset.resizingRegion;
    setAppRegionSize(drag.id, drag.pendingSize);
    if (drag.id === 'app-bottom-drawer' && drag.collapseRequested) {
      setTerminalDrawerVisible(false);
      return;
    }
    if (drag.id === 'app-bottom-drawer')
      requestAnimationFrame(() => {
        const target = document.querySelector<HTMLElement>(
          '[data-terminal-drawer-measure="true"] .terminal-drawer__content',
        );
        if (target) updateTerminalDrawerBounds(target);
        window.dispatchEvent(new CustomEvent(TERMINAL_DRAWER_RESIZE_END_EVENT));
      });
  }
  window.addEventListener('pointerup', finishAppRegionResize, { signal: lifetime.signal });
  window.addEventListener('pointercancel', finishAppRegionResize, { signal: lifetime.signal });
  // Every ticket drop target renders its highlight from state, so the shell's next render cannot morph
  // it away mid-drag: project tabs from `projectTabDropTarget` through Kerf's `dropTarget` prop
  // (HS2-6KNWYT), and sidebar views, board columns, and the new-ticket targets from `ticketDropTarget`,
  // keyed by their `data-ticket-drop-key` (HS2-G8EK08).
  function markDragTarget(target: HTMLElement) {
    const { ticketDropProject: tabProject, ticketDropKey: key } = data(target);
    if (tabProject) markProjectTabDropTarget(tabProject, 'ticket');
    else if (key) markTicketDropTarget(key);
  }
  function clearDragTarget(target: HTMLElement) {
    const { ticketDropProject: tabProject, ticketDropKey: key } = data(target);
    if (tabProject) clearProjectTabDropTarget(tabProject, 'ticket');
    else if (key) clearTicketDropTarget(key);
  }
  function clearTicketDrag() {
    dependencies.draggedTickets = undefined;
    ticketGroupDropTarget.value = undefined;
    clearProjectTabDropTarget(undefined, 'ticket');
    clearTicketDropTarget();
  }
  // A drag can end without `dragend` reaching the document: the dragged row is removed mid-drag,
  // so `dragend` fires on a detached node, or the drag is cancelled outside the window. Pointer and
  // key events do not reach the page during a native drag, so one arriving while a ticket drag is
  // recorded means that drag is over; so does the window losing focus (HS2-43A1Y8).
  function endStaleTicketDrag(event: Event) {
    if (!dependencies.draggedTickets) return;
    if (event instanceof KeyboardEvent && event.key !== 'Escape') return;
    clearTicketDrag();
  }
  window.addEventListener('blur', endStaleTicketDrag, { signal: lifetime.signal });
  window.addEventListener('pointerdown', endStaleTicketDrag, { capture: true, signal: lifetime.signal });
  window.addEventListener('keydown', endStaleTicketDrag, { capture: true, signal: lifetime.signal });
  lifetime.add(
    delegate(document.body, 'dragstart', TICKET_SELECTION_ACTIONS.selectTicketRow.selector, (event, target) => {
      const source = project(),
        key = ticketRowKey(target);
      if (!source || !key) return;
      // A drag carries selection keys (source-qualified ids), never bare slugs (HS2-0SB96H).
      const keys = selectedTicketKeys.value.includes(key) ? [...selectedTicketKeys.value] : [key];
      dependencies.draggedTickets = { keys, source };
      // The source row hears its own `dragend` even after a render removes it (HS2-43A1Y8).
      target.addEventListener('dragend', clearTicketDrag, { once: true });
      const transfer = (event as DragEvent).dataTransfer;
      if (transfer) {
        transfer.effectAllowed = 'copyMove';
        transfer.setData('application/x-hotsheet-tickets', keys.join(','));
      }
    }),
  );
  // HS2-4AYKJK: a group in a board status column drags as a whole, collapsed members included; a
  // drag that starts on one of its rows stays that row's drag.
  lifetime.add(
    delegate(document.body, 'dragstart', '[data-component="ticket-group"][draggable="true"]', (event, target) => {
      if ((event.target as Element).closest(TICKET_SELECTION_ACTIONS.selectTicketRow.selector)) return;
      const source = project(),
        keys = groupMemberKeys(target);
      if (!source || keys.length === 0) return;
      dependencies.draggedTickets = { keys, source, wholeGroup: true };
      target.addEventListener('dragend', clearTicketDrag, { once: true });
      const transfer = (event as DragEvent).dataTransfer;
      if (transfer) {
        transfer.effectAllowed = 'copyMove';
        transfer.setData('application/x-hotsheet-tickets', keys.join(','));
      }
    }),
  );
  function overTicketDropTarget(event: Event, target: Element) {
    const drag = dependencies.draggedTickets;
    if (!drag) return;
    const destinationProject = data(target).ticketDropProject;
    if (destinationProject === drag.source.id) return;
    event.preventDefault();
    // Over a group inside a column, the group alone shows as the target (HS2-PRXD39), but only
    // for tickets already in that column; from another column the whole column is the target.
    if (columnGroupDropElement(event, target)) {
      clearDragTarget(target as HTMLElement);
      return;
    }
    markDragTarget(target as HTMLElement);
    if ((event as DragEvent).dataTransfer)
      (event as DragEvent).dataTransfer!.dropEffect =
        destinationProject || data(target).ticketDropAction ? 'copy' : 'move';
  }
  // WebKit sends only `dragenter` for a move that crosses onto a new element and takes that move's
  // drop operation from it, so a target that cancels only `dragover` refuses a release right after
  // the pointer crosses onto one of its children, such as a group label in a board column (HS2-SSD28G).
  lifetime.add(
    delegate(
      document.body,
      'dragenter',
      '[data-ticket-drop-status], [data-ticket-drop-action], [data-ticket-drop-project]',
      overTicketDropTarget,
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'dragover',
      '[data-ticket-drop-status], [data-ticket-drop-action], [data-ticket-drop-project]',
      overTicketDropTarget,
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'dragleave',
      '[data-ticket-drop-status], [data-ticket-drop-action], [data-ticket-drop-project]',
      (event, target) => {
        // Moving between a column's children, such as from a group header's label onto its
        // toggle's padding, fires dragleave on the child left behind; only leaving the column
        // itself clears its highlight (HS2-1BBXER).
        if (dragLeftElement(event as DragEvent, target)) clearDragTarget(target as HTMLElement);
      },
    ),
  );
  // Ticket groups (HS2-PRXD39): dragging over a group outlines the whole group, and dropping sets
  // the group on the dragged tickets. There is no insertion line, since order follows the sort.
  /** The group container under the pointer, when it belongs to `within` (or anywhere when absent). */
  function groupDropElement(event: Event, within?: Element) {
    const group = (event.target as Element | null)?.closest<HTMLElement>('[data-ticket-drop-group]');
    return group && (!within || within.contains(group)) ? group : undefined;
  }
  const groupableDrag = () => {
    const drag = dependencies.draggedTickets?.wholeGroup ? undefined : dependencies.draggedTickets,
      // The handler-transition tests wire this module with partial dependencies, so the controller may be absent.
      groups = ticketGroups as typeof ticketGroups | undefined;
    return drag && groups && project()?.id === drag.source.id && !groups.disabledReason(drag.keys) ? drag : undefined;
  };
  const draggedRows = (keys: readonly string[]) => tickets.value.filter((ticket) => keys.includes(ticket.qualified_id));
  /**
   * HS2-K2QA1J: a drag from another board column is a status change, so a group in a column takes
   * the drop only when every dragged ticket is already in that column. A list group always does.
   */
  function acceptsGroupDrop(group: Element) {
    const drag = groupableDrag();
    if (!drag) return false;
    const column = group.closest<HTMLElement>('[data-component="ticket-board-column"]');
    if (!column) return true;
    const held = data(column);
    return draggedRows(drag.keys).every((ticket) => boardColumnHolds(held, ticket.status));
  }
  /** The group under the pointer inside the board column `column`, when it accepts this drag. */
  function columnGroupDropElement(event: Event, column: Element) {
    const group = groupDropElement(event, column);
    return group && acceptsGroupDrop(group) ? group : undefined;
  }
  function overTicketGroup(event: Event, target: Element) {
    if (!acceptsGroupDrop(target)) {
      if (ticketGroupDropTarget.value) ticketGroupDropTarget.value = undefined;
      return;
    }
    event.preventDefault();
    // Only the group shows as the target, from the enter on, rather than after the column's next
    // dragover (HS2-1BBXER): a move between the column's children no longer clears the column.
    const column = target.closest<HTMLElement>('[data-ticket-drop-status]');
    if (column) clearDragTarget(column);
    const { ticketGroup = '', ticketGroupScope = '' } = data(target),
      key = ticketGroupKey(ticketGroup),
      current = ticketGroupDropTarget.value;
    if (current?.scope !== ticketGroupScope || current.key !== key)
      ticketGroupDropTarget.value = { scope: ticketGroupScope, key };
    if ((event as DragEvent).dataTransfer) (event as DragEvent).dataTransfer!.dropEffect = 'move';
  }
  // Entering outlines the group at once; a browser's first dragover can trail the enter.
  lifetime.add(delegate(document.body, 'dragenter', '[data-ticket-drop-group]', overTicketGroup));
  lifetime.add(delegate(document.body, 'dragover', '[data-ticket-drop-group]', overTicketGroup));
  lifetime.add(
    delegate(document.body, 'dragleave', '[data-ticket-drop-group]', (event, target) => {
      // Moving between a group's children also fires dragleave; only leaving the group clears it.
      if (dragLeftElement(event as DragEvent, target)) ticketGroupDropTarget.value = undefined;
    }),
  );
  // A list has no status targets, so its groups take the drop directly; a group inside a board
  // column is handled with the column's status below, as one update.
  lifetime.add(
    delegate(document.body, 'drop', '[data-ticket-drop-group]', (event, target) => {
      if (target.closest('[data-ticket-drop-status]')) return;
      const drag = groupableDrag(),
        group = data(target).ticketGroup;
      if (!drag || !group) return;
      event.preventDefault();
      event.stopPropagation();
      clearTicketDrag();
      void ticketGroups.setGroup(drag.keys, group);
    }),
  );
  // Dropping a grouped ticket on the list outside every group removes its group.
  function overUngroupDropZone(event: Event) {
    const drag = groupableDrag();
    if (!drag || groupDropElement(event) || !draggedRows(drag.keys).some(ticketGroupValue)) return;
    event.preventDefault();
    if ((event as DragEvent).dataTransfer) (event as DragEvent).dataTransfer!.dropEffect = 'move';
  }
  // Entering accepts the drop as well, for WebKit's enter-only move (HS2-SSD28G).
  lifetime.add(
    delegate(document.body, 'dragenter', TICKET_GROUP_TARGETS.ungroupDropZone.selector, overUngroupDropZone),
  );
  lifetime.add(delegate(document.body, 'dragover', TICKET_GROUP_TARGETS.ungroupDropZone.selector, overUngroupDropZone));
  lifetime.add(
    delegate(document.body, 'drop', TICKET_GROUP_TARGETS.ungroupDropZone.selector, (event) => {
      const drag = groupableDrag();
      if (!drag || groupDropElement(event)) return;
      const grouped = draggedRows(drag.keys)
        .filter(ticketGroupValue)
        .map((ticket) => ticket.qualified_id);
      if (!grouped.length) return;
      event.preventDefault();
      event.stopPropagation();
      clearTicketDrag();
      void ticketGroups.setGroup(grouped, null);
    }),
  );
  lifetime.add(
    delegate(document.body, 'drop', '[data-ticket-drop-status]', (event, target) => {
      const drag = dependencies.draggedTickets;
      if (!drag || project()?.id !== drag.source.id) return;
      event.preventDefault();
      event.stopPropagation();
      const dropGroup = columnGroupDropElement(event, target)?.dataset.ticketGroup;
      if (dropGroup) {
        // Only tickets already in this column reach here, so the drop changes just the group and
        // never a status: a verified ticket in the merged Completed column stays verified (HS2-Z5Y2DS).
        clearTicketDrag();
        void ticketGroups.setGroup(drag.keys, dropGroup);
        return;
      }
      // Dropped in its own board column outside every group, a grouped ticket leaves its group;
      // a drop in another column, even over one of its groups, changes only the status and keeps
      // the group (HS2-K2QA1J).
      const leaving =
        target.matches('[data-component="ticket-board-column"]') && groupableDrag() && !groupDropElement(event, target)
          ? draggedRows(drag.keys)
              .filter((ticket) => boardColumnHolds(data(target), ticket.status) && ticketGroupValue(ticket))
              .map((ticket) => ticket.qualified_id)
          : [];
      if (leaving.length) void ticketGroups.setGroup(leaving, null);
      const nextStatus = data(target).ticketDropStatus,
        itemId = data(target).itemId,
        rows = draggedRows(drag.keys),
        eligible = rows.filter((ticket) =>
          nextStatus === 'not_started' && itemId === 'all'
            ? ['backlog', 'archive', 'deleted', 'moved'].includes(ticket.status ?? '')
            : !boardColumnHolds(data(target), ticket.status),
        );
      clearTicketDrag();
      const [only] = eligible;
      if (eligible.length === 1 && only) void history().execute(only.qualified_id, { status: nextStatus });
      else if (eligible.length > 1)
        void executeBulkTicketAction(
          { kind: 'field', field: 'status', value: nextStatus! },
          eligible.map((ticket) => ticket.qualified_id),
        );
    }),
  );
  lifetime.add(
    delegate(document.body, 'drop', SHELL_AND_GLOBAL_TARGETS.duplicateTicketDropAction.selector, (event) => {
      const drag = dependencies.draggedTickets,
        destination = project();
      if (!drag || !destination) return;
      event.preventDefault();
      event.stopPropagation();
      clearTicketDrag();
      void copyDraggedTickets(destination, drag);
    }),
  );
  lifetime.add(
    delegate(document.body, 'drop', '[data-ticket-drop-project]', (event, target) => {
      const drag = dependencies.draggedTickets,
        destination = projects.value.find((item) => item.id === data(target).ticketDropProject);
      if (!drag || !destination || destination.id === drag.source.id) return;
      event.preventDefault();
      event.stopPropagation();
      clearTicketDrag();
      void copyDraggedTickets(destination, drag);
    }),
  );
  // OS file drops use the same project tab target as ticket-copy drags, but stage the
  // files in that project's new-ticket composer (HS2-Z2KY20).
  function overProjectTabWithFiles(event: Event, target: Element) {
    const transfer = (event as DragEvent).dataTransfer;
    if (
      !acceptsProjectTabFileDrag(
        Boolean(dependencies.draggedTickets),
        projects.value.some((item) => item.id === data(target).ticketDropProject),
        transfer,
      )
    )
      return;
    event.preventDefault();
    markProjectTabDropTarget(data(target).ticketDropProject!, 'file');
    if (transfer) transfer.dropEffect = 'copy';
  }
  // HS2-1CW64N: entering accepts too, for WebKit's enter-only move onto a child (as HS2-SSD28G).
  lifetime.add(delegate(document.body, 'dragenter', '[data-ticket-drop-project]', overProjectTabWithFiles));
  lifetime.add(delegate(document.body, 'dragover', '[data-ticket-drop-project]', overProjectTabWithFiles));
  lifetime.add(
    delegate(document.body, 'dragleave', '[data-ticket-drop-project]', (_event, target) => {
      clearProjectTabDropTarget(data(target).ticketDropProject, 'file');
    }),
  );
  lifetime.add(
    delegate(document.body, 'drop', '[data-ticket-drop-project]', (event, target) => {
      const destination = projects.value.find((item) => item.id === data(target).ticketDropProject),
        files = projectTabDroppedFiles(
          Boolean(dependencies.draggedTickets),
          Boolean(destination),
          (event as DragEvent).dataTransfer,
        );
      if (!files.length || !destination) return;
      event.preventDefault();
      event.stopPropagation();
      clearProjectTabDropTarget(destination.id, 'file');
      selectProjectTab(destination.id);
      void addNewTicketFiles(files);
    }),
  );
  lifetime.add(
    delegate(document.body, 'dragend', TICKET_SELECTION_ACTIONS.selectTicketRow.selector, () => {
      clearTicketDrag();
    }),
  );
  document.addEventListener(
    'pointerdown',
    (event) => {
      const area = document.querySelector<HTMLElement>('.app-shell__work-area'),
        active = document.activeElement;
      if (
        area &&
        active instanceof HTMLElement &&
        (active === area || area.contains(active)) &&
        !event.composedPath().includes(area)
      )
        active.blur();
    },
    { capture: true, signal: lifetime.signal },
  );
  document.addEventListener(
    'keydown',
    (event) => {
      if (capturingShortcutId.value !== undefined) return;
      // Minimizing works from inside a ticket reader or the new-ticket composer, so it runs before the
      // modal guard below, but only while every open modal is one of those (HS2-Q8WF64, HS2-3JR0ZH).
      if (matchesShortcut('minimize-ticket-reader', event, keyboardShortcutOverrides.value, appleShortcutPlatform)) {
        const modals = [...document.querySelectorAll<HTMLElement>('wa-dialog[open], dialog:modal')],
          isComposer = (modal: HTMLElement) => modal.matches(SEARCH_AND_COMPOSER_TARGETS.quickTicketComposer.selector);
        if (
          modals.some(
            (modal) => !modal.matches(INSPECTOR_AND_EDITOR_TARGETS.ticketReaderDialog.selector) && !isComposer(modal),
          )
        )
          return;
        event.preventDefault();
        const active = modals.find((modal) => modal.dataset.readerActive === 'true');
        minimizedReaderControls.toggle(active?.dataset.readerFrameId, modals.some(isComposer));
        return;
      }
      // While a modal dialog is open these app-level shortcuts (search focus, ticket undo/redo/clipboard)
      // would reach the workspace behind the modal — suppress them so e.g. Cmd-K cannot focus the background
      // search from inside a dialog (HS2-FW4PYZ). The modal keeps its own text-field editing and shortcuts.
      if (document.querySelector('wa-dialog[open], dialog:modal')) return;
      // Command-K inside a terminal clears it (HS2-N2AG8V, handled by the terminal interactions) instead of
      // opening search, as in macOS Terminal.
      if (terminalClearKeyTarget(event)) return;
      const overrides = keyboardShortcutOverrides.value,
        editable = isEditableEvent(event);
      if (matchesShortcut('open-search', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        void openWorkspaceSearchShortcut();
        return;
      }
      if (!editable && matchesShortcut('redo', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        void history().redo();
        return;
      }
      if (!editable && matchesShortcut('undo', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        void history().undo();
        return;
      }
      if (matchesShortcut('toggle-left-sidebar', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        setSidebarVisible(sidebarCollapsed.value);
        return;
      }
      if (matchesShortcut('toggle-right-sidebar', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        setInspectorVisible(inspectorCollapsed.value);
        return;
      }
      if (matchesShortcut('toggle-bottom-drawer', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        setTerminalDrawerVisible(!terminalDrawerVisible.value);
        return;
      }
      if (matchesShortcut('view-list', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        switchWorkspaceView('list');
        return;
      }
      if (matchesShortcut('view-board', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        switchWorkspaceView('board');
        return;
      }
      if (matchesShortcut('view-notifications', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        switchWorkspaceView('notifications');
        return;
      }
      if (matchesShortcut('view-settings', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        switchWorkspaceView('settings');
        return;
      }
      if (matchesShortcut('view-workspace-grid', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        setShellMode(shellMode.value === 'terminals' ? 'project' : 'terminals');
        return;
      }
      if (matchesShortcut('view-all-stats', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        if (shellMode.value === 'stats' && statsProjectId.value === undefined) setShellMode('project');
        else {
          statsProjectId.value = undefined;
          setShellMode('stats');
        }
        return;
      }
      if (
        matchesShortcut('project-tab-next', event, overrides, appleShortcutPlatform) ||
        matchesShortcut('project-tab-previous', event, overrides, appleShortcutPlatform)
      ) {
        event.preventDefault();
        const next = cycleTabId(
          projects.value.map((item) => item.id),
          selectedProjectId.value,
          matchesShortcut('project-tab-next', event, overrides, appleShortcutPlatform) ? 1 : -1,
        );
        if (next) selectProjectTab(next);
        return;
      }
      if (
        matchesShortcut('drawer-tab-next', event, overrides, appleShortcutPlatform) ||
        matchesShortcut('drawer-tab-previous', event, overrides, appleShortcutPlatform)
      ) {
        event.preventDefault();
        const drawerProject = project();
        if (drawerProject) {
          const next = cycleTabId(
            ['grid', ...currentDrawerTabIds(drawerProject.id)],
            terminalDrawerSelected.value,
            matchesShortcut('drawer-tab-next', event, overrides, appleShortcutPlatform) ? 1 : -1,
          );
          if (next) {
            setTerminalDrawerVisible(true);
            selectDrawerItem(next);
          }
        }
        return;
      }
      if (!editable && matchesShortcut('new-ticket', event, overrides, appleShortcutPlatform)) {
        event.preventDefault();
        if (project()) {
          setShellMode('project');
          openTicketComposer();
        }
        return;
      }
      const clipboardMatch = matchesShortcut('copy-tickets', event, overrides, appleShortcutPlatform)
        ? 'copy'
        : matchesShortcut('cut-tickets', event, overrides, appleShortcutPlatform)
          ? 'cut'
          : matchesShortcut('paste-tickets', event, overrides, appleShortcutPlatform)
            ? 'paste'
            : undefined;
      const action = ticketClipboardAction({
        action: clipboardMatch,
        ticketWorkAreaFocused: ticketWorkAreaFocused(),
        editable: editable || Boolean(document.querySelector('wa-dialog[open]')),
        textSelected: ordinaryTextSelected(),
        hasTicketSelection: selectedTicketKeys.value.length > 0,
        hasTicketClipboard: Boolean(dependencies.clipboard?.tickets.length),
      });
      if (!action) return;
      event.preventDefault();
      if (action === 'copy' || action === 'cut') copySelection(action === 'cut');
      else void pasteSelection();
    },
    { capture: true, signal: lifetime.signal },
  );
  // Each pointer-positioned menu renders a context-mode Kerf PopupMenu from its signal; open it once
  // it is in the DOM. The signal stays the source of truth for dismissal below (HS2-2EHD8R).
  const contextMenus = [
    ['ticket', ticketContextMenu],
    ['app-tab', appTabContextMenu],
    ['terminal', terminalContextMenu],
    ['terminal-edit', terminalEditMenu],
    ['attachment', attachmentMenu],
    ['terminal-visibility-group', terminalVisibilityContextMenu],
    ['saved-view', savedViewMenu],
    ['drive-options', driveOptionsOpen],
    ['repository-file', repositoryFileMenu],
    // A settings page's selection menu (HS2-CK4088, HS2-D66S3D).
    [SETTINGS_SELECTION_MENU_SURFACE, settingsSelectionMenu],
  ] as const;
  for (const [surface, menu] of contextMenus)
    effect(() => {
      // The handler-transition tests wire this module with partial dependencies, so the signal may be absent.
      const state = (menu as typeof menu | undefined)?.value;
      // A menu opened from a button carries that button as its trigger (HS2-52JZA3).
      if (state) revealContextPopupMenu(surface, state);
    });
  // A ticket update can replace PopupMenu's host or morph away its inline pointer anchor while
  // its menu signal remains unchanged. Restore only a missing or changed anchor.
  if (typeof MutationObserver !== 'undefined') {
    const opened = new Map<string, ContextPopupMenuElement>();
    let active: string[] = [];
    const stateOf = (surface: string): unknown =>
      (contextMenus.find(([id]) => id === surface)?.[1] as { value: unknown } | undefined)?.value;
    const observer = new MutationObserver(() => {
      reanchorReplacedContextPopupMenus(active, opened, document, stateOf);
    });
    effect(() => {
      active = contextMenus
        .filter(([, signal]) => Boolean((signal as typeof ticketContextMenu | undefined)?.value))
        .map(([id]) => id);
      observer.disconnect();
      if (active.length && !lifetime.signal.aborted) {
        observer.observe(document.body, {
          childList: true,
          attributes: true,
          attributeFilter: ['style'],
          subtree: true,
        });
        reanchorReplacedContextPopupMenus(active, opened, document, stateOf);
      } else opened.clear();
    });
    lifetime.add(() => {
      observer.disconnect();
    });
  }
  // Outside presses and Escape close the shell's context menus through the helper the UX demos
  // share (HS2-AFCWNG); the visibility-group menu keeps Escape for its dialog. Kerf's PopupMenu
  // (beta.106) handles Escape and item choice itself and stops the key at the document, so every
  // menu also follows the menu's own close (`hide`) to clear its state, HS2-BH7NZ4.
  const dismissible = (
    surface: string,
    menu: { value: unknown },
    options: { escape?: boolean } = {},
  ): DismissibleContextMenu => ({
    surface,
    isOpen: () => Boolean((menu as typeof menu | undefined)?.value),
    stateToken: () => (menu as typeof menu | undefined)?.value,
    close: () => {
      menu.value = undefined;
    },
    hide: true,
    ...options,
  });
  lifetime.add(
    wireContextMenuDismissal(document.body, [
      dismissible('ticket', ticketContextMenu),
      dismissible('app-tab', appTabContextMenu),
      dismissible('terminal', terminalContextMenu),
      dismissible('terminal-edit', terminalEditMenu),
      dismissible('terminal-visibility-group', terminalVisibilityContextMenu, { escape: false }),
      dismissible('repository-file', repositoryFileMenu),
      dismissible('attachment', attachmentMenu),
      dismissible(SETTINGS_SELECTION_MENU_SURFACE, settingsSelectionMenu),
    ]),
  );
  // A held command button opens its run history. The release's timestamp also counts, so a busy page
  // that runs the hold timer late still opens it (HS2-1TXYXS).
  const commandHold = createCommandHold(
    {
      setTimeout: (callback, ms) => window.setTimeout(callback, ms),
      clearTimeout: (id) => {
        window.clearTimeout(id);
      },
    },
    (commandId) => {
      dependencies.commandLongPressFired = true;
      void openCommandHistory(commandId);
    },
  );
  lifetime.add(() => {
    commandHold.cancel();
  });
  document.addEventListener(
    'pointerdown',
    (event) => {
      const target = (event.target as Element).closest<HTMLElement>('[data-action="run-command"]');
      if (!target) return;
      dependencies.commandLongPressFired = false;
      commandHold.press(requireData(target, 'itemId'), event.timeStamp);
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'pointerup',
    (event) => {
      commandHold.release(event.timeStamp);
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'pointercancel',
    () => {
      commandHold.cancel();
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'keydown',
    (event) => {
      if (attachmentGalleryUrl.value && galleryKeyTargetsTextField(event)) return;
      if (
        !event.defaultPrevented &&
        attachmentGalleryUrl.value &&
        !document.querySelector('.attachment-gallery video') &&
        ['ArrowLeft', 'ArrowRight'].includes(event.key)
      ) {
        event.preventDefault();
        shiftGallery(event.key === 'ArrowLeft' ? -1 : 1);
        return;
      }
      if (event.key === 'Escape') {
        const galleryOpen = Boolean(attachmentGalleryUrl.value);
        resetAttachmentGallery();
        magnifiedTerminalKey.value = undefined;
        if (galleryOpen) {
          event.preventDefault();
          event.stopImmediatePropagation();
        }
      }
    },
    { signal: lifetime.signal },
  );
  lifetime.add(delegate(document.body, 'click', '*', completePointerDetailsFinish));
  lifetime.add(delegateCapture(document.body, 'pointerup', '*', schedulePointerDetailsFinish));
  lifetime.add(delegateCapture(document.body, 'pointercancel', '*', schedulePointerDetailsFinish));
  return () => {
    lifetime.dispose();
  };
}
