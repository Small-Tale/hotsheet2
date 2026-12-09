/**
 * Controlled `open` for custom elements and Kerf dialogs (HS2-KMDJRH, HS2-BH7NZ4).
 *
 * Since kerfjs 5.0.0-beta.51 (KF-900A8V) the morph treats `open` on a custom element as
 * user-agent-owned: a template can set it, but omitting it no longer removes it, so a controlled
 * `<wa-dialog open={state}>` could open but never close. A controlled element also renders
 * `data-controlled-open={String(state)}`, and one post-render pass drives the live `open` to that
 * state. Uncontrolled popups carry no marker and keep Kerf's protection.
 *
 * A Kerf `DialogSurface` (a native `<dialog class="kui-dialog-surface">` since Kerf UI
 * 5.0.0-beta.106) must not have its `open` toggled, which would show it without modality: the pass
 * opens it with `openDialog` (modal, top layer, enter motion) and closes it with `closeDialog` (exit
 * motion). Both are idempotent, and opening a closing dialog reverses its exit, so the pass is safe
 * after every render. A user's close request (`kui-request-close`) must therefore clear the app
 * state in the same turn, or the next render would reopen the dialog. Every app dialog is a
 * DialogSurface since HS2-9HDSJB, so no raw Web Awesome dialog needs a reopen-after-hide workaround.
 */
import { closeDialog, openDialog, syncDialogStack } from '@kerfjs/ui/surface-scaffold';

export const CONTROLLED_OPEN_ATTRIBUTE = 'data-controlled-open';

type OpenableElement = Element & { open?: boolean };

const isDialogSurface = (element: Element): element is HTMLDialogElement =>
  element.localName === 'dialog' && element.getAttribute('data-component') === 'dialog-surface';

/** Drive every marked element under `root` to its declared open state. */
export function syncControlledOpen(root: ParentNode): void {
  for (const element of root.querySelectorAll<OpenableElement>(`[${CONTROLLED_OPEN_ATTRIBUTE}]`)) {
    const desired = element.getAttribute(CONTROLLED_OPEN_ATTRIBUTE) === 'true';
    if (isDialogSurface(element)) {
      // A detached dialog cannot open modally; the next render after it connects retries.
      if (!desired) closeDialog(element);
      else if (element.isConnected) {
        openDialog(element);
        // App morphs can remove Kerf's live aria-value* attributes from an unchanged resize
        // handle. Replacing that handle makes Kerf's own child observer rewire and restore them.
        if (element.getAttribute('data-presentation') === 'bottom-sheet' && element.hasAttribute('data-resizable')) {
          // Kerf exposes no public hook for the sheet handle yet (KF-MWMMTW, allowlisted by HS2-HJNN9T).
          const handle = element.querySelector<HTMLElement>(':scope > .kui-dialog-surface__sheet-handle');
          if (handle && !handle.hasAttribute('aria-valuenow')) {
            const focused = element.ownerDocument.activeElement === handle;
            const replacement = handle.cloneNode(true) as HTMLElement;
            handle.replaceWith(replacement);
            if (focused) replacement.focus({ preventScroll: true });
          }
        }
      }
    } else if (typeof element.open === 'boolean') {
      if (element.open !== desired) element.open = desired;
    } else if (element.hasAttribute('open') !== desired) element.toggleAttribute('open', desired);
  }
}

/** Wrap a `mount` render function so each render is followed by a controlled-open sync of `root`. */
export function withControlledOpen<Result>(root: ParentNode, render: () => Result): () => Result {
  return () => {
    const result = render();
    // `mount` morphs synchronously after render returns; sync once the DOM matches the template.
    queueMicrotask(() => {
      // On resize a reader can remount with an open child dialog. Put the parent in the top layer
      // before its controlled child so the child stays interactive (HS2-AZTESX).
      syncDialogStack(root);
      syncControlledOpen(root);
    });
    return result;
  };
}
