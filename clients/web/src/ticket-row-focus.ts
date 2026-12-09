/**
 * Ticket row focus continuity (HS2-Z974RD).
 *
 * Milestone lanes (HS2-HC6CVE) and Columns View columns are separate keyed lists, and Kerf's morph
 * matches keys within one parent only. A ticket that changes lanes is therefore drawn as a new row
 * node, and the focused old node is removed, which drops keyboard focus to `body`. The same happens
 * when the dialog that moved it closes: the browser returns focus to the dialog's opener, a menu
 * item that no longer exists. Kerf's grammar keeps focus where the person put it across renders
 * and returns it to the opener when a dialog closes, so the app follows the focused row by its
 * selection key and puts focus back on the row drawn for that key.
 *
 * The follow ends as soon as the person focuses or presses anything other than a ticket row or a
 * transient surface (a dialog, popover, or menu) opened from it, so a later render never takes
 * focus back from somewhere they chose.
 */
import { TICKET_SELECTION_ACTIONS } from './interaction-attrs/ticket-selection';
import { waitForTicketMotionSettled } from './ticket-motion';

const ROW_SELECTOR = TICKET_SELECTION_ACTIONS.selectTicketRow.selector;
/** Surfaces a row's own commands open: the row menu, its dialogs, and their popovers. */
const TRANSIENT_SELECTOR = 'dialog, [popover], [role="menu"]';

/** The followed row: its selection key and the node that had focus. */
export interface FollowedTicketRow {
  readonly key: string;
  readonly row: HTMLElement;
}

/** A row's selection key (HS2-0SB96H): its source-qualified id, or its slug where none is drawn. */
function rowKey(row: HTMLElement): string | undefined {
  return row.dataset.ticketKey ?? row.dataset.ticketSlug;
}

/**
 * What a focus or press on `target` does to the follow: a ticket row starts following that row,
 * a transient surface keeps the current follow, and anything else ends it.
 */
export function nextFollowedTicketRow(
  current: FollowedTicketRow | undefined,
  target: EventTarget | null,
): FollowedTicketRow | undefined {
  if (!(target instanceof Element)) return current;
  const row = target.closest<HTMLElement>(ROW_SELECTOR),
    key = row && rowKey(row);
  if (row && key) return { key, row };
  return target.closest(TRANSIENT_SELECTOR) ? current : undefined;
}

/**
 * The drawn row to give focus back to, or undefined. Focus moves only when it has fallen to the
 * page (`body` or nothing), and, after a render, only when the followed node itself was removed;
 * `returning` (a dialog closed) also restores it onto a row that stayed in place.
 */
export function ticketRowFocusTarget(
  document: Pick<Document, 'activeElement' | 'body' | 'querySelectorAll'>,
  followed: FollowedTicketRow | undefined,
  returning = false,
): HTMLElement | undefined {
  if (!followed) return undefined;
  const active = document.activeElement;
  if (active && active !== document.body) return undefined;
  if (!returning && followed.row.isConnected) return undefined;
  for (const row of document.querySelectorAll<HTMLElement>(ROW_SELECTOR)) if (rowKey(row) === followed.key) return row;
  return undefined;
}

/**
 * Scroll `row` into its own scroller's view, vertically and by the least distance. The page and a
 * phone's lane pager stay where they are: only the lane or list that holds the row scrolls, unlike
 * `scrollIntoView`, which also turns the pager part of the way to the row's lane.
 */
export function revealRowInScroller(row: HTMLElement): void {
  const scroller = row.closest<HTMLElement>('[data-ticket-scroll-owner]');
  if (!scroller) return;
  const view = scroller.getBoundingClientRect(),
    rect = row.getBoundingClientRect();
  if (rect.top < view.top) scroller.scrollTop -= view.top - rect.top;
  else if (rect.bottom > view.bottom) scroller.scrollTop += Math.min(rect.bottom - view.bottom, rect.top - view.top);
}

export interface TicketRowFocusContinuity {
  /** Follow row focus under `root`'s document; returns the disposer. */
  wire(root: HTMLElement): () => void;
  /** After a render: put focus back on the followed row if the render removed its node. */
  sync(): void;
}

/**
 * `settled` resolves once ticket motion has finished: a row that moves columns stays hidden behind
 * its moving copy until then, and a hidden row cannot take focus (`waitForTicketMotionSettled`).
 */
export function createTicketRowFocusContinuity(
  document: Document,
  settled: () => Promise<void> = waitForTicketMotionSettled,
): TicketRowFocusContinuity {
  let followed: FollowedTicketRow | undefined;
  const focus = (row: HTMLElement) => {
    row.focus({ preventScroll: true });
    if (document.activeElement !== row) return false;
    revealRowInScroller(row);
    return true;
  };
  const restore = (returning: boolean) => {
    const row = ticketRowFocusTarget(document, followed, returning);
    if (!row || focus(row)) return;
    const waiting = followed;
    void settled().then(() => {
      // The person may have moved on, or a later render may have drawn the row again, meanwhile.
      if (followed !== waiting) return;
      const current = ticketRowFocusTarget(document, followed, true);
      if (current) focus(current);
    });
  };
  return {
    wire(root) {
      const owner = root.ownerDocument,
        follow = (event: Event) => {
          followed = nextFollowedTicketRow(followed, event.target);
        },
        // The browser has already returned focus to the dialog's opener when `close` fires.
        closed = (event: Event) => {
          if (event.target instanceof HTMLDialogElement) restore(true);
        };
      owner.addEventListener('focusin', follow, true);
      owner.addEventListener('pointerdown', follow, true);
      owner.addEventListener('close', closed, true);
      return () => {
        owner.removeEventListener('focusin', follow, true);
        owner.removeEventListener('pointerdown', follow, true);
        owner.removeEventListener('close', closed, true);
        followed = undefined;
      };
    },
    sync() {
      restore(false);
    },
  };
}
