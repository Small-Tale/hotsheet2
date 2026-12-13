import { closedPopupMenuRoot, closePopupMenu, openPopupMenuAt } from '@kerfjs/ui/popup-menu';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { coalescedDraft } from '../draft-input-coalescing';
import { routeFilePicker } from '../file-picker-routes';
import { SEARCH_AND_COMPOSER_ACTIONS, SEARCH_AND_COMPOSER_TARGETS } from '../interaction-attrs/search-and-composer';
import { type NewTicketDestination, newTicketDestinationValue } from './new-ticket-destination';
import { NEW_TICKET_ATTACHMENT_PICKER } from './quick-ticket-composer';

const COMPOSER = SEARCH_AND_COMPOSER_TARGETS.quickTicketComposer.selector;
const DESTINATION_MENU = SEARCH_AND_COMPOSER_TARGETS.newTicketDestinationMenu.selector;
const DESTINATION_OPTIONS = SEARCH_AND_COMPOSER_ACTIONS.toggleNewTicketDestinationOptions.selector;
const OPEN_POPUP = ':scope > [popover]:popover-open';
/** Kerf's FileDropZone stages its own drops through `wireFilePickers` (see `routeFilePicker`). */
const FILE_DROP_ZONE = '[data-component="file-drop-zone"]';
const DROP_TARGET = SEARCH_AND_COMPOSER_TARGETS.newTicketDropTarget.selector;
type Control = HTMLElement & { value: string };

/**
 * Side effects for the QuickTicketComposer (HS2-NRW5ZR). Production passes the composer draft signals,
 * session persistence, draft-file staging, and ticket creation; the UX demo passes fixture callbacks,
 * so both resolve the same expand, dismissal, field, attachment, drop, and submit gestures.
 */
export interface QuickTicketComposerBindings {
  /** Open the composer from its collapsed trigger (or a drop on a collapsed composer). */
  readonly expand: (trigger: HTMLElement) => void;
  readonly expanded: () => boolean;
  /** Minimize the open composer, keeping its draft (HS2-3JR0ZH); absent where nothing minimizes. */
  readonly minimize?: () => void;
  /** False while a submission is in flight, so the popup refuses to hide. */
  readonly canHide: () => boolean;
  /**
   * A close request was accepted: clear the open state at once, keeping the draft so the form stays
   * on screen through Kerf's exit motion, and mark the composer closing (HS2-CR912H).
   */
  readonly closeRequested: () => void;
  /** Whether an accepted close request is still running; reopening clears it. */
  readonly closing: () => boolean;
  /** The closing composer finished closing. */
  readonly closed: () => void;
  /** The composer closed after a close request and was not reopened: reset the draft. */
  readonly dismissed: () => void;
  /**
   * The title and details reach the app at typing pauses, not per keystroke (HS2-458QGG): the
   * native field shows each key at once, and the draft catches up when typing pauses, the field
   * loses focus, or the composer submits, minimizes, or closes. `flushDraftInputs()` publishes a
   * pending draft for any other reader (session persistence, page hide).
   */
  readonly setTitle: (title: string) => void;
  readonly setDetails: (details: string) => void;
  readonly setCategory: (category: string) => void;
  /** The destination source pick; an empty pick is undefined. */
  readonly setSource: (source: string | undefined) => void;
  /** The destination toggle was pressed (HS2-SMH0K5). */
  readonly toggleDestination: () => void;
  readonly setDestinationOptionsOpen: (open: boolean) => void;
  readonly setPriority: (priority: string) => void;
  readonly setMilestone: (milestone: string) => void;
  /** The destination menu chose Up Next or Backlog (HS2-SMH0K5). */
  readonly chooseDestination: (destination: NewTicketDestination) => void;
  /** Stage picked or dropped files on the new ticket. */
  readonly addFiles: (files: FileList | File[]) => void;
  readonly removeAttachment: (id: string | undefined) => void;
  readonly clearAttachments: () => void;
  /** True while tickets (not files) are being dragged, so the drop target ignores them. */
  readonly draggingTickets?: () => boolean;
  readonly submit: () => void;
}

/** Wire every QuickTicketComposer under `root`. */
export function wireQuickTicketComposer(root: HTMLElement, bindings: QuickTicketComposerBindings): () => void {
  const lifetime = createScope(),
    draggingTickets = () => bindings.draggingTickets?.() ?? false,
    // Writing a draft re-renders the app, which cost about 10 ms per keystroke (HS2-458QGG).
    titleInput = coalescedDraft<string>((title) => {
      bindings.setTitle(title);
    }),
    detailsInput = coalescedDraft<string>((details) => {
      bindings.setDetails(details);
    }),
    flushText = () => {
      titleInput.flush();
      detailsInput.flush();
    };
  let activeDestinationMenu: HTMLElement | undefined;
  let dismissedByOptionsPress: Element | undefined;
  const closeDestinationOptions = () => {
    if (activeDestinationMenu?.querySelector(OPEN_POPUP)) closePopupMenu(activeDestinationMenu);
    activeDestinationMenu = undefined;
    bindings.setDestinationOptionsOpen(false);
  };
  const openDestinationOptions = (opener: HTMLButtonElement, last = false) => {
    const menu = opener.closest(COMPOSER)?.querySelector<HTMLElement>(DESTINATION_MENU);
    if (!menu || opener.disabled) return;
    const anchor = opener.getBoundingClientRect();
    openPopupMenuAt(menu, anchor.right, anchor.bottom, { opener, anchorTo: 'opener' });
    const panel = menu.querySelector(OPEN_POPUP);
    if (!panel) return;
    activeDestinationMenu = menu;
    bindings.setDestinationOptionsOpen(true);
    if (last)
      Array.from(panel.querySelectorAll<HTMLElement>('[role="menuitemradio"]:not([aria-disabled="true"])'))
        .at(-1)
        ?.focus({ preventScroll: true });
  };
  lifetime.add(flushText);
  lifetime.add(closeDestinationOptions);
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.expandTicketComposer.selector, (_event, target) => {
      bindings.expand(target as HTMLElement);
    }),
  );
  // Like the reader's Minimize, a press keeps focus where it was so no field commits on its way out.
  lifetime.add(
    delegate(root, 'mousedown', SEARCH_AND_COMPOSER_ACTIONS.minimizeTicketComposer.selector, (event) => {
      event.preventDefault();
    }),
  );
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.minimizeTicketComposer.selector, () => {
      closeDestinationOptions();
      flushText();
      bindings.minimize?.();
    }),
  );
  // Close, Cancel (`data-dialog-close`), and Escape ask Kerf's DialogSurface to close (HS2-CR912H). A
  // submit in flight refuses, so the panel pulses. Otherwise the open state clears in this turn, since
  // the controlled-open pass would reopen a dialog whose state still says open, and the draft resets
  // once the native dialog has closed. A reopen meanwhile clears `closing`, so a previous project's
  // closing composer never discards a later draft (HS2-791W19). Typed text still waiting for its
  // pause lands before a close request, and the dismissed draft drops any typed during the exit
  // motion, so it never refills the reset draft (HS2-458QGG).
  lifetime.add(
    delegateCapture(root, 'kui-request-close', COMPOSER, (event, target) => {
      if (event.target !== target) return;
      if (!bindings.canHide()) {
        event.preventDefault();
        return;
      }
      closeDestinationOptions();
      flushText();
      if (bindings.expanded()) bindings.closeRequested();
    }),
  );
  lifetime.add(
    delegateCapture(root, 'close', COMPOSER, (event, target) => {
      if (event.target !== target) return;
      closeDestinationOptions();
      if (!bindings.closing()) return;
      bindings.closed();
      if (bindings.expanded()) return;
      titleInput.cancel();
      detailsInput.cancel();
      bindings.dismissed();
    }),
  );
  lifetime.add(
    delegate(root, 'input', SEARCH_AND_COMPOSER_TARGETS.newTicketTitleField.selector, (_event, target) => {
      titleInput.schedule((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(root, 'input', SEARCH_AND_COMPOSER_TARGETS.newTicketDetailsField.selector, (_event, target) => {
      detailsInput.schedule((target as Control).value);
    }),
  );
  // A field that loses focus is no longer protected from a re-render, so its draft lands first.
  for (const field of [
    SEARCH_AND_COMPOSER_TARGETS.newTicketTitleField,
    SEARCH_AND_COMPOSER_TARGETS.newTicketDetailsField,
  ])
    lifetime.add(delegate(root, 'focusout', field.selector, flushText));
  lifetime.add(
    delegate(root, 'change', SEARCH_AND_COMPOSER_TARGETS.newTicketCategoryField.selector, (_event, target) => {
      bindings.setCategory((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(root, 'change', SEARCH_AND_COMPOSER_TARGETS.newTicketPriorityField.selector, (_event, target) => {
      bindings.setPriority((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(root, 'change', SEARCH_AND_COMPOSER_TARGETS.newTicketMilestoneField.selector, (_event, target) => {
      bindings.setMilestone((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(root, 'change', SEARCH_AND_COMPOSER_TARGETS.newTicketSourceField.selector, (_event, target) => {
      bindings.setSource((target as Control).value || undefined);
    }),
  );
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.toggleNewTicketDestination.selector, () => {
      bindings.toggleDestination();
    }),
  );
  // PopupMenu dismisses an outside pointerdown before the split's sibling trigger receives click.
  // Its native toggle is queued, so the trigger still reports open during the same pointerdown.
  lifetime.add(
    delegate(root, 'pointerdown', DESTINATION_OPTIONS, (_event, target) => {
      dismissedByOptionsPress = target.getAttribute('aria-expanded') === 'true' ? target : undefined;
    }),
  );
  lifetime.add(
    delegate(root, 'click', DESTINATION_OPTIONS, (event, target) => {
      const dismissed = (event as MouseEvent).detail > 0 && dismissedByOptionsPress === target;
      dismissedByOptionsPress = undefined;
      if (dismissed || activeDestinationMenu?.querySelector(OPEN_POPUP)) closeDestinationOptions();
      else openDestinationOptions(target as HTMLButtonElement);
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', DESTINATION_OPTIONS, (event, target) => {
      const { key } = event as KeyboardEvent;
      if (key !== 'ArrowDown' && key !== 'ArrowUp') return;
      event.preventDefault();
      openDestinationOptions(target as HTMLButtonElement, key === 'ArrowUp');
    }),
  );
  lifetime.add(
    delegateCapture(root, 'toggle', DESTINATION_MENU, (event) => {
      const menu = closedPopupMenuRoot(event);
      if (menu && menu === activeDestinationMenu && !menu.querySelector(OPEN_POPUP)) closeDestinationOptions();
    }),
  );
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.chooseNewTicketDestination.selector, (_event, target) => {
      const destination = newTicketDestinationValue((target as HTMLElement).getAttribute('value') ?? undefined);
      if (!destination) return;
      closeDestinationOptions();
      bindings.chooseDestination(destination);
    }),
  );
  // The header's Kerf FilePickerTrigger and the FileDropZone report through Kerf's wiring contract
  // (HS2-ZWRCAZ, HS2-RB7KXZ); the zone's own drops are left to it so files are staged once.
  lifetime.add(
    routeFilePicker(root, NEW_TICKET_ATTACHMENT_PICKER, (files) => {
      bindings.addFiles([...files]);
    }),
  );
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.removeNewTicketAttachment.selector, (_event, target) => {
      bindings.removeAttachment((target as HTMLElement).dataset.pendingAttachmentId);
    }),
  );
  lifetime.add(
    delegate(root, 'click', SEARCH_AND_COMPOSER_ACTIONS.clearNewTicketAttachments.selector, () => {
      bindings.clearAttachments();
    }),
  );
  const overComposer = (event: Event, target: Element) => {
    if (draggingTickets()) return;
    event.preventDefault();
    (target as HTMLElement).dataset.dragging = 'true';
  };
  // HS2-1CW64N: entering accepts too, for WebKit's enter-only move onto a child (as HS2-SSD28G).
  lifetime.add(delegate(root, 'dragenter', DROP_TARGET, overComposer));
  lifetime.add(delegate(root, 'dragover', DROP_TARGET, overComposer));
  lifetime.add(
    delegate(root, 'dragleave', DROP_TARGET, (_event, target) => {
      delete (target as HTMLElement).dataset.dragging;
    }),
  );
  lifetime.add(
    delegate(root, 'drop', DROP_TARGET, (event, target) => {
      if (draggingTickets() || (event.target as Element).closest(FILE_DROP_ZONE)) return;
      event.preventDefault();
      event.stopPropagation();
      delete (target as HTMLElement).dataset.dragging;
      const files = (event as DragEvent).dataTransfer?.files;
      if (!files?.length) return;
      if (!bindings.expanded()) bindings.expand(target as HTMLElement);
      bindings.addFiles(files);
    }),
  );
  lifetime.add(
    delegate(root, 'submit', SEARCH_AND_COMPOSER_ACTIONS.createTicketForm.selector, (event) => {
      event.preventDefault();
      closeDestinationOptions();
      flushText();
      bindings.submit();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
