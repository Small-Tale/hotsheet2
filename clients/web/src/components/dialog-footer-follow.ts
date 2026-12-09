/**
 * Keep a following chat dialog's transcript at its end when the dialog's floating footer resizes
 * (HS2-H307VR).
 *
 * In the dialog presentation, Kerf's `DialogSurface` measures its floating footer (the running-turn
 * pill or may-be-stuck banner plus the MessageComposer) and republishes the transcript's block-end
 * clearance on the dialog root's `style`. Each change moves the transcript's scroll end, but no app
 * render follows it: a stuck banner appearing left the last message beneath the composer until the
 * next render. This wiring reacts to those style writes, as the drawer's measured clearance does
 * through `onClearanceChange` (HS2-4J9QFX), and asks the conversation scroll tracker to follow the
 * new end. That never moves a reader who scrolled back.
 *
 * The callback runs from the mutation record, not a frame or timer, so the end is followed before the
 * next paint.
 */

export interface DialogFooterFollowOptions {
  /** The dialog roots to follow, matched on a mutated element or its ancestors. */
  selector: string;
  /** Follow the given dialog's transcript end. */
  follow: (dialog: Element) => void;
  createMutationObserver?: (
    callback: (records: readonly MutationRecord[]) => void,
  ) => Pick<MutationObserver, 'observe' | 'disconnect'>;
}

/** Wire every matching dialog under `root`; the disposer stops observing. */
export function wireDialogFooterFollow(
  root: Node,
  { selector, follow, createMutationObserver }: DialogFooterFollowOptions,
): () => void {
  const create =
    createMutationObserver ??
    (typeof MutationObserver === 'undefined'
      ? undefined
      : (callback: MutationCallback) => new MutationObserver(callback));
  if (!create) return () => {};
  const observer = create((records) => {
    const dialogs = new Set<Element>();
    for (const record of records) {
      const target = record.target as Partial<Element>;
      const dialog = typeof target.closest === 'function' ? target.closest(selector) : null;
      if (dialog) dialogs.add(dialog);
    }
    for (const dialog of dialogs) follow(dialog);
  });
  observer.observe(root, { subtree: true, attributes: true, attributeFilter: ['style'] });
  return () => {
    observer.disconnect();
  };
}
