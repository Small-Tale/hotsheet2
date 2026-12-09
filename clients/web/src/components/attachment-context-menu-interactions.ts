import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import {
  type ContextMenuPosition,
  type MenuTrigger,
  menuTriggerAnchor,
  viewportSafePointerPosition,
} from '../context-menu-position';
import {
  ATTACHMENTS_AND_GALLERY_ACTIONS,
  ATTACHMENTS_AND_GALLERY_TARGETS,
} from '../interaction-attrs/attachments-and-gallery';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import { type AttachmentContextMenuKind } from './attachment-context-menu';

const ATTACHMENT_MENU_EDGE_INSET = 8;

/** Where an attachment menu was opened: an attachment row, the media gallery, or a Markdown reference. */
export type AttachmentContextMenuOrigin = 'row' | 'gallery' | 'reference';

export interface AttachmentContextMenuRequest extends ContextMenuPosition {
  readonly kind: AttachmentContextMenuKind;
  readonly origin: AttachmentContextMenuOrigin;
  /** The ellipsis/gallery trigger that was clicked, or the right-clicked `[data-attachment-url]` element. */
  readonly target: HTMLElement;
  /**
   * The menu button, or the keyboard-focused element (HS2-PR3HXJ), the menu anchors to; absent for a
   * right-click, which opens at the pointer.
   */
  readonly trigger?: MenuTrigger;
}

export interface AttachmentContextMenuBindings {
  /** Open the menu for `request`; the caller resolves the attachment from `request.target`. */
  readonly open: (request: AttachmentContextMenuRequest) => void;
  /** Whether a right-click may replace the native menu (false on read-only providers). */
  readonly canOpenFromPointer?: (target: HTMLElement) => boolean;
}

/** The menu kind and origin a right-clicked `[data-attachment-url]` element declares. */
export function attachmentContextMenuPointerTarget(target: HTMLElement): {
  kind: AttachmentContextMenuKind;
  origin: AttachmentContextMenuOrigin;
} {
  const kind = target.dataset.attachmentMenuKind;
  if (kind === 'item' || kind === 'remote') return { kind, origin: 'row' };
  return {
    kind: 'host',
    origin: target.closest(ATTACHMENTS_AND_GALLERY_TARGETS.attachmentGallery.selector) ? 'gallery' : 'reference',
  };
}

/**
 * Open/position wiring shared by production and the ticket-metadata UX demo (HS2-1RQA1E): the row
 * ellipsis and gallery menu buttons anchor the menu to themselves, trailing edges aligned and below
 * the button when it fits (HS2-52JZA3); a right-click on any `[data-attachment-url]` (row, gallery
 * media, Markdown reference) opens at the pointer within the attachment menu's viewport inset.
 * Kerf owns the popup's measured placement and size.
 */
export function wireAttachmentContextMenuOpeners(
  root: HTMLElement,
  bindings: AttachmentContextMenuBindings,
): () => void {
  const lifetime = createScope();
  const fromTrigger = (target: Element, kind: AttachmentContextMenuKind, origin: AttachmentContextMenuOrigin) => {
    bindings.open({
      ...menuTriggerAnchor(target as HTMLElement),
      kind,
      origin,
      target: target as HTMLElement,
    });
  };
  lifetime.add(
    delegate(root, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.openGalleryAttachmentMenu.selector, (_event, target) => {
      fromTrigger(target, 'host', 'gallery');
    }),
  );
  lifetime.add(
    delegate(root, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.openAttachmentMenu.selector, (event, target) => {
      event.stopPropagation();
      // A delete-only provider's row declares the reduced `remote` menu (HS2-51ADSG).
      const row = target.closest<HTMLElement>('[data-attachment-menu-kind]');
      fromTrigger(target, row?.dataset.attachmentMenuKind === 'remote' ? 'remote' : 'item', 'row');
    }),
  );
  lifetime.add(
    delegate(root, 'contextmenu', '[data-attachment-url]', (event, target) => {
      const element = target as HTMLElement;
      if (!(bindings.canOpenFromPointer?.(element) ?? true)) return;
      event.preventDefault();
      const pointer = event as MouseEvent;
      bindings.open({
        ...viewportSafePointerPosition(
          pointer.clientX,
          pointer.clientY,
          window.innerWidth,
          window.innerHeight,
          ATTACHMENT_MENU_EDGE_INSET,
        ),
        ...attachmentContextMenuPointerTarget(element),
        target: element,
      });
    }),
  );
  // HS2-PR3HXJ: Shift+F10 or the context-menu key opens the same menu below the focused row, chip or
  // reference, which gets focus back on dismissal; WebKit sends no keyboard `contextmenu` to the path above.
  lifetime.add(
    wireKeyboardContextMenu(root, '[data-attachment-url]', (element, keyboard) => {
      if (!(bindings.canOpenFromPointer?.(element) ?? true)) return false;
      bindings.open({
        ...keyboardMenuTrigger(element, keyboard),
        ...attachmentContextMenuPointerTarget(element),
        target: element,
      });
      return true;
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
