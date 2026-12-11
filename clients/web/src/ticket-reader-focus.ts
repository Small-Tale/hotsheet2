import { INPUT_DIALOG_TARGETS } from './interaction-attrs/input-dialogs';
import { INSPECTOR_AND_EDITOR_TARGETS } from './interaction-attrs/inspector-and-editor';

/** Set initial reader focus after its native dialog has opened (HS2-XBWGP6). */
export function focusTopTicketReader(root: Pick<Document, 'querySelector' | 'activeElement'> = document) {
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      const reader = root.querySelector<HTMLElement>('[data-component="ticket-reader"][data-reader-active="true"]');
      // The user can already be typing by this frame; initial focus must not replace that choice.
      if (!reader || reader.contains(root.activeElement)) return;
      reader.querySelector<HTMLElement>('[data-action="close-ticket-reader"]')?.focus({ preventScroll: true });
    }),
  );
}

export type TicketReaderFocusOpener = HTMLElement | (() => HTMLElement | null);

const READER = '[data-component="ticket-reader"][data-reader-active="true"]';

/** Resolve a nested ticket link even when the reader that owns it is remounted on resize. */
export function rememberTicketReaderOpener(trigger: HTMLElement): TicketReaderFocusOpener {
  const frame = trigger.closest<HTMLElement>(READER);
  const frameId = frame?.dataset.readerFrameId,
    slug = trigger.dataset.ticketSlug;
  if (!slug || !trigger.matches('a[data-action="open-linked-ticket"]')) return trigger;
  const inspector = trigger.closest<HTMLElement>('#app-right-rail [data-component="ticket-inspector-body"]');
  const inspectorSlug = inspector?.dataset.ticketSlug;
  const owner = frame ?? inspector;
  if (!owner || (!frameId && !inspectorSlug)) return trigger;
  const ownerSelector = frameId
    ? `${READER}[data-reader-frame-id="${CSS.escape(frameId)}"]`
    : `#app-right-rail [data-component="ticket-inspector-body"][data-ticket-slug="${CSS.escape(inspectorSlug ?? '')}"]`;
  const project = trigger.dataset.ticketProjectId;
  const link = `a[data-action="open-linked-ticket"][data-ticket-slug="${CSS.escape(slug)}"]${
    project ? `[data-ticket-project-id="${CSS.escape(project)}"]` : ':not([data-ticket-project-id])'
  }`;
  const note = trigger.closest<HTMLElement>('article[data-note-id]');
  const selector = note?.dataset.noteId ? `article[data-note-id="${CSS.escape(note.dataset.noteId)}"] ${link}` : link;
  const index = [...owner.querySelectorAll(selector)].indexOf(trigger);
  return () => {
    if (trigger.isConnected && !trigger.closest('[inert]')) return trigger;
    const replacement = [...trigger.ownerDocument.querySelectorAll(ownerSelector)].find(
      (candidate) => !candidate.closest('[inert]'),
    );
    return replacement?.querySelectorAll<HTMLElement>(selector)[index] ?? null;
  };
}

const movingEdits = new WeakSet<Element>();

export function isReaderEditMoving(field: Element): boolean {
  return movingEdits.has(field);
}

function readerEditSelector(source: HTMLInputElement | HTMLTextAreaElement) {
  if (source instanceof HTMLInputElement) {
    const attachment = source.closest<HTMLElement>('[data-attachment-id]')?.dataset.attachmentId;
    if (attachment && source.matches(INPUT_DIALOG_TARGETS.filename.selector))
      return `[data-attachment-id="${CSS.escape(attachment)}"] input${INPUT_DIALOG_TARGETS.filename.selector}`;
    return;
  }
  const details = INSPECTOR_AND_EDITOR_TARGETS.markdownSourceField.selector;
  if (source.matches(details)) return `textarea${details}`;
  const composer = INSPECTOR_AND_EDITOR_TARGETS.newNoteBodyField.selector;
  if (source.matches(composer)) return `textarea${composer}`;
  const { noteId, noteResponse, offset } = source.dataset;
  if (!noteId) return;
  const note = `[data-note-id="${CSS.escape(noteId)}"]`;
  if (noteResponse === 'true') return `textarea[data-note-response="true"]${note}`;
  if (source.name === 'inline-feedback-response' && offset)
    return `textarea[name="inline-feedback-response"][data-offset="${CSS.escape(offset)}"]${note}`;
}

/** Keep focus and selection when a draft's reader changes presentation. */
export function carryTicketReaderEditFocus(root: Document = document) {
  const source = root.activeElement;
  if (!(source instanceof HTMLTextAreaElement || source instanceof HTMLInputElement)) return;
  const frame = source.closest<HTMLElement>(READER),
    frameId = frame?.dataset.readerFrameId,
    field = readerEditSelector(source);
  if (!frameId || !field || isReaderEditMoving(source)) return;
  // The retiring field can blur when the presentation changes (HS2-70JPMF, HS2-N2Q5VQ).
  movingEdits.add(source);
  const { selectionStart, selectionEnd, selectionDirection } = source;
  const pending = new AbortController();
  const cancel = () => {
    pending.abort();
    movingEdits.delete(source);
  };
  const options = { capture: true, signal: pending.signal };
  root.addEventListener('pointerdown', cancel, options);
  root.addEventListener('keydown', cancel, options);
  requestAnimationFrame(() => {
    if (pending.signal.aborted) return;
    try {
      const candidates = root.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(
        `${READER}[data-reader-frame-id="${CSS.escape(frameId)}"] ${field}`,
      );
      const replacement = [...candidates].find(
        (candidate) => candidate !== source && !candidate.disabled && !candidate.closest('[inert], [hidden]'),
      );
      if (!replacement) return;
      const active = root.activeElement;
      if (
        active &&
        active !== root.body &&
        active !== root.documentElement &&
        active.closest<HTMLElement>('[data-reader-frame-id]')?.dataset.readerFrameId !== frameId &&
        !replacement.closest('[data-nav-key]')?.isSameNode(active)
      )
        return;
      replacement.focus({ preventScroll: true });
      replacement.setSelectionRange(selectionStart, selectionEnd, selectionDirection ?? undefined);
    } finally {
      cancel();
    }
  });
}

/**
 * HS2-FRFPA5: return focus only while no newer visible control owns it. `key` is the closed ticket's
 * source-qualified id: the row fallback matches `data-ticket-key` (or the slug of a row drawn without a
 * key), so two linked sources sharing a slug return focus to the right row (HS2-XQH0MD).
 */
export function restoreTicketReaderFocus(
  trigger: TicketReaderFocusOpener | undefined,
  key: string,
  root: Pick<Document, 'querySelector' | 'querySelectorAll' | 'activeElement' | 'body' | 'documentElement'> = document,
) {
  setTimeout(() => {
    const active = root.activeElement,
      target = typeof trigger === 'function' ? trigger() : trigger;
    // Modal activation can give the restored frame or its Close button temporary focus.
    const defaultReaderFocus =
      typeof trigger === 'function' &&
      target &&
      ((active?.matches('[data-action="close-ticket-reader"]') && target.closest(READER) === active.closest(READER)) ||
        target.closest('dialog[data-reader-dialog]')?.isSameNode(active));
    if (
      active &&
      active !== root.body &&
      active !== root.documentElement &&
      active.isConnected &&
      active.getClientRects().length > 0 &&
      !defaultReaderFocus
    )
      return;
    if (target?.isConnected) {
      target.focus({ preventScroll: true });
      return;
    }
    const escaped = CSS.escape(key),
      row = [
        ...root.querySelectorAll<HTMLElement>(
          `[data-action="select-ticket-row"][data-ticket-key="${escaped}"], [data-action="select-ticket-row"]:not([data-ticket-key])[data-ticket-slug="${escaped}"]`,
        ),
      ].find((item) => item.offsetParent !== null);
    if (row) {
      row.focus({ preventScroll: true });
      return;
    }
    const inspector = root.querySelector<HTMLElement>('#app-right-rail [data-action="open-ticket-reader"]');
    if (inspector) {
      inspector.focus({ preventScroll: true });
      return;
    }
    root.querySelector<HTMLElement>('[data-work-area-focus-owner]')?.focus({ preventScroll: true });
  }, 0);
}
