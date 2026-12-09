import { batch, delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type MenuTrigger, menuTriggerAnchor, viewportSafePointerPosition } from '../context-menu-position';
import { insideMilestoneSignals } from '../interaction-attrs/milestones';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { isContextMenuKey } from './live-ci-menu-interactions';
import { insideOrchestrationView } from './orchestration-timeline-interactions';
import {
  adjacentTicketSlug,
  collectionTicketSlugs,
  decodeHiddenTicketKeys,
  type DrawnTicketEntry,
  HIDDEN_TICKET_KEYS_ATTRIBUTE,
  type TicketSelectionIntent,
} from './ticket-selection';

/**
 * Cards that are not this workspace's selectable tickets: the Orchestration view's plan cards and the
 * milestone inspector's signal cards, which wire their own activation (HS2-TB9YAR).
 */
function outsideCollection(target: EventTarget | null): boolean {
  return insideOrchestrationView(target) || insideMilestoneSignals(target);
}

/** The ticket a row context menu was opened for, and where. */
export interface TicketCollectionMenu {
  readonly x: number;
  readonly y: number;
  /** The menu ticket's selection key: its source-qualified id (HS2-0SB96H). */
  readonly ticketKey: string;
  /** HS2-9WXBGF: a menu opened on one ticket outside the collection acts on that ticket alone. */
  readonly qualifiedId?: string;
  /** HS2-QF2D1F: a keyboard-opened menu anchors to its row and returns focus to it on dismissal. */
  readonly trigger?: MenuTrigger;
}
/** A field a ticket context menu can set on its targets. */
export type TicketContextField = 'category' | 'priority' | 'status';

/**
 * State and side effects for TicketList/TicketBoard row interactions (HS2-RWY78R). Production
 * passes the workspace selection and bulk actions; the UX demo passes fixture tickets, so both run
 * the same selection, keyboard, column, reader, and context-menu handlers.
 */
export interface TicketCollectionBindings {
  /**
   * The currently selected tickets' keys. A key is the row's `data-ticket-key`: its source-qualified
   * id, so two sources' tickets that share a slug select apart (HS2-0SB96H).
   */
  readonly selectedKeys: () => readonly string[];
  /** The key order arrow keys, plain and toggle selection, and the reader walk: visible rows. */
  readonly selectionOrder: (row: HTMLElement) => string[];
  /**
   * The order a Shift range runs over, with collapsed groups' hidden members where they sit
   * (HS2-XX6HHA); defaults to `selectionOrder`.
   */
  readonly rangeOrder?: (row: HTMLElement) => string[];
  readonly select: (
    key: string,
    intent: TicketSelectionIntent,
    ordered: string[],
    row: HTMLElement,
    event: MouseEvent | KeyboardEvent,
  ) => void;
  /** Whether a row keydown is the select-all shortcut. */
  readonly isSelectAll: (event: KeyboardEvent) => boolean;
  readonly selectAll: (row: HTMLElement) => void;
  /**
   * Select every ticket in one board column, including the members of its collapsed groups
   * (HS2-3SJ5G8). `reachable` holds the drawn rows among them.
   */
  readonly selectColumn: (keys: string[], reachable: string[]) => void;
  readonly openReader: (key: string, ordered: string[], row: HTMLElement) => void;
  readonly contextMenu: () => TicketCollectionMenu | undefined;
  readonly setContextMenu: (menu: TicketCollectionMenu | undefined) => void;
  /** A context-menu field choice for its target tickets (the selection, or the menu's ticket). */
  readonly onContextField: (field: TicketContextField, value: string, keys: string[]) => void;
  /** An Add to Group choice for its target tickets; an empty name asks for a new group (HS2-TX17CM). */
  readonly onContextGroup?: (group: string, keys: string[]) => void;
  /** A context-menu action for its target tickets' keys, plus the key of the ticket the menu was opened on. */
  readonly onContextAction: (action: string, keys: string[], menuKey: string) => void;
}

const rowSelector = TICKET_SELECTION_ACTIONS.selectTicketRow.selector;
/** A row's selection key (HS2-0SB96H); a row drawn without one falls back to its slug. */
export const ticketRowKey = (element: Element) => {
  const { ticketKey, ticketSlug } = (element as HTMLElement).dataset;
  return ticketKey ?? ticketSlug!;
};
const keyOf = ticketRowKey;

/** The tickets a Select All takes from a drawn collection, and the drawn rows among them. */
export interface CollectionSelectAll {
  /** Every ticket's key in drawn order, with each collapsed group's members where the group sits. */
  readonly keys: string[];
  /** The drawn rows a person can reach; a range selection anchors on one of these. */
  readonly reachable: string[];
}

/**
 * Read every ticket a board column or board holds, collapsed groups included (HS2-3SJ5G8): a
 * collapsed group draws no rows, so it carries its members' keys for Select All to find.
 */
export function collectionSelectAll(container: ParentNode): CollectionSelectAll {
  const entries: DrawnTicketEntry[] = [],
    reachable: string[] = [];
  for (const element of container.querySelectorAll(`${rowSelector}, [${HIDDEN_TICKET_KEYS_ATTRIBUTE}]`)) {
    if (element.matches(rowSelector)) {
      const key = keyOf(element);
      entries.push({ slug: key });
      reachable.push(key);
    } else
      entries.push({ hiddenSlugs: decodeHiddenTicketKeys(element.getAttribute(HIDDEN_TICKET_KEYS_ATTRIBUTE) ?? '') });
  }
  return { keys: collectionTicketSlugs(entries), reachable };
}

/**
 * One ticket group container's members (HS2-3GHMPB): its drawn rows, or, when it is collapsed, the
 * members it carries for Select All (HS2-3SJ5G8). Never expands the group.
 */
export function groupMemberKeys(group: Element): string[] {
  const hidden = group.getAttribute(HIDDEN_TICKET_KEYS_ATTRIBUTE);
  if (hidden !== null) return decodeHiddenTicketKeys(hidden);
  return [...group.querySelectorAll(rowSelector)].map(keyOf);
}

/**
 * The selectable row drawn for `key` under `root` (HS2-0SB96H): matched on `data-ticket-key`, or on
 * the slug for a row drawn without a key.
 */
export function ticketRowElement(root: ParentNode, key: string): HTMLElement | null {
  const escaped = CSS.escape(key);
  return (
    root.querySelector<HTMLElement>(`${rowSelector}[data-ticket-key="${escaped}"]`) ??
    root.querySelector<HTMLElement>(`${rowSelector}:not([data-ticket-key])[data-ticket-slug="${escaped}"]`)
  );
}

/** Wire ticket row selection, keyboard navigation, column selection, reader, and context menu under `root`. */
export function wireTicketCollection(root: HTMLElement, bindings: TicketCollectionBindings): () => void {
  const lifetime = createScope();
  const rangeOrder = (row: HTMLElement) => (bindings.rangeOrder ?? bindings.selectionOrder)(row);
  const menuTargets = (menu: TicketCollectionMenu) => {
    if (menu.qualifiedId !== undefined) return [menu.ticketKey];
    const selected = bindings.selectedKeys();
    return selected.length ? [...selected] : [menu.ticketKey];
  };
  lifetime.add(
    delegate(root, 'click', rowSelector, (event, target) => {
      if ((event.target as Element).closest('[data-action="toggle-row-up-next"]')) return;
      // HS2-J89JC7: Orchestration view cards are other projects' tickets; that view selects them.
      if (outsideCollection(target)) return;
      const pointer = event as MouseEvent,
        row = target as HTMLElement;
      bindings.select(
        keyOf(row),
        { range: pointer.shiftKey, toggle: pointer.metaKey || pointer.ctrlKey },
        pointer.shiftKey ? rangeOrder(row) : bindings.selectionOrder(row),
        row,
        pointer,
      );
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_SELECTION_ACTIONS.selectTicketColumn.selector, (event, target) => {
      event.stopImmediatePropagation();
      if (outsideCollection(target)) return;
      const column = target.closest<HTMLElement>('[data-component="ticket-board-column"]');
      if (!column?.dataset.columnId) return;
      const { keys, reachable } = collectionSelectAll(column);
      bindings.selectColumn(keys, reachable);
    }),
  );
  lifetime.add(
    delegate(root, 'dblclick', rowSelector, (event, target) => {
      if (outsideCollection(target)) return;
      if ((event.target as Element).closest('button, input, textarea, select, a, [contenteditable="true"]')) return;
      const row = target as HTMLElement;
      bindings.openReader(keyOf(row), bindings.selectionOrder(row), row);
    }),
  );
  // A row's menu opens like a secondary click: an unselected row is selected first (HS2-RWY78R).
  const openRowMenu = (
    row: HTMLElement,
    event: MouseEvent | KeyboardEvent,
    anchor: Omit<TicketCollectionMenu, 'ticketKey'>,
  ) => {
    const key = keyOf(row);
    if (!bindings.selectedKeys().includes(key)) bindings.select(key, {}, bindings.selectionOrder(row), row, event);
    bindings.setContextMenu({ ...anchor, ticketKey: key });
  };
  const ownsRowMenu = (target: Element) => !target.closest('[data-worker-view]') && !outsideCollection(target);
  // HS2-QF2D1F: WebKit on macOS (and so the Mac app) fires no `contextmenu` for a key, so Shift+F10 and the
  // context-menu key open the focused row's menu from `keydown`, anchored to the row. Chromium also sends a
  // `contextmenu` for the key; until the key comes back up, that event only suppresses the browser menu.
  // Interim app-side handler until Kerf ships a shared keyboard context-menu trigger (KF-0EKJS5).
  let keyed = false;
  const release = () => {
    keyed = false;
  };
  root.addEventListener('keyup', release);
  lifetime.add(() => {
    root.removeEventListener('keyup', release);
  });
  lifetime.add(
    delegate(root, 'contextmenu', rowSelector, (event, target) => {
      if (!ownsRowMenu(target)) return;
      event.preventDefault();
      if (keyed) {
        keyed = false;
        return;
      }
      const pointer = event as MouseEvent;
      openRowMenu(
        target as HTMLElement,
        pointer,
        viewportSafePointerPosition(pointer.clientX, pointer.clientY, window.innerWidth, window.innerHeight),
      );
    }),
  );
  lifetime.add(
    delegate(root, 'click', '[data-context-field]', (event, target) => {
      event.stopPropagation();
      const menu = bindings.contextMenu(),
        { contextField, contextValue } = (target as HTMLElement).dataset;
      if (!menu || !contextField || !contextValue) return;
      const keys = menuTargets(menu);
      batch(() => {
        bindings.setContextMenu(undefined);
        bindings.onContextField(contextField as TicketContextField, contextValue, keys);
      });
    }),
  );
  lifetime.add(
    delegate(root, 'click', '[data-context-group]', (event, target) => {
      event.stopPropagation();
      const menu = bindings.contextMenu(),
        group = (target as HTMLElement).dataset.contextGroup;
      if (!menu || group === undefined) return;
      const keys = menuTargets(menu);
      batch(() => {
        bindings.setContextMenu(undefined);
        bindings.onContextGroup?.(group, keys);
      });
    }),
  );
  lifetime.add(
    delegate(root, 'click', '[data-context-action]', (_event, target) => {
      const menu = bindings.contextMenu();
      if (!menu) return;
      const keys = menuTargets(menu);
      bindings.setContextMenu(undefined);
      bindings.onContextAction((target as HTMLElement).dataset.contextAction!, keys, menu.ticketKey);
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', rowSelector, (event, target) => {
      if (outsideCollection(target)) return;
      const keyboard = event as KeyboardEvent,
        row = target as HTMLElement,
        key = keyOf(row);
      if (isContextMenuKey(keyboard)) {
        if (!ownsRowMenu(row)) return;
        event.preventDefault();
        keyed = true;
        openRowMenu(row, keyboard, menuTriggerAnchor(row, 'start'));
        return;
      }
      if (bindings.isSelectAll(keyboard)) {
        event.preventDefault();
        bindings.selectAll(row);
        return;
      }
      if (keyboard.key === 'ArrowUp' || keyboard.key === 'ArrowDown') {
        event.preventDefault();
        const ordered = bindings.selectionOrder(row),
          next = adjacentTicketSlug(ordered, key, keyboard.key === 'ArrowDown' ? 1 : -1);
        if (!next) return;
        const nextRow = ticketRowElement(root, next);
        nextRow?.focus();
        bindings.select(
          next,
          { range: keyboard.shiftKey },
          keyboard.shiftKey ? rangeOrder(nextRow ?? row) : ordered,
          nextRow ?? row,
          keyboard,
        );
        return;
      }
      if (keyboard.key === 'Enter' || keyboard.key === ' ') {
        event.preventDefault();
        bindings.select(
          key,
          { range: keyboard.shiftKey, toggle: keyboard.metaKey || keyboard.ctrlKey },
          keyboard.shiftKey ? rangeOrder(row) : bindings.selectionOrder(row),
          row,
          keyboard,
        );
      }
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

/**
 * Wire the TicketRow Up Next star under `root` (HS2-NRW5ZR). The handlers run in the capture phase and
 * stop propagation so the row's own click and Enter/Space selection never see the star, which keeps the
 * star keyboard-operable inside a selectable row. `toggle` receives the star's row; a disabled star
 * (HS2-Y32T8A) is still kept from selecting its row but never toggles.
 */
export function wireTicketRowUpNextToggle(root: HTMLElement, toggle: (row: HTMLElement) => void): () => void {
  const lifetime = createScope(),
    selector = '[data-action="toggle-row-up-next"]',
    run = (target: Element) => {
      // A provider without Up Next disables the star (HS2-Y32T8A); a disabled star never toggles.
      if ((target as HTMLButtonElement).disabled) return;
      const row = target.closest<HTMLElement>('[data-ticket-slug]');
      if (row) toggle(row);
    };
  lifetime.add(
    delegateCapture(root, 'click', selector, (event, target) => {
      event.stopPropagation();
      run(target);
    }),
  );
  lifetime.add(
    delegateCapture(root, 'keydown', selector, (event, target) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'Enter' && key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      run(target);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
