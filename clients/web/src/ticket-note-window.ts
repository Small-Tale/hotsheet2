import { delegate, type Signal, signal } from 'kerfjs';

import { INSPECTOR_AND_EDITOR_ACTIONS } from './interaction-attrs/inspector-and-editor';

const initialNoteCount = 10;
const earlierNoteBatch = 50;

interface NoteWindowData {
  revealed?: readonly string[];
  target?: string;
}

export interface TicketNoteWindow {
  scope: string;
  ticket: string;
  data: Signal<NoteWindowData>;
}

export function scopedTicketNoteKey(checkout: string, ticket: string): string {
  return JSON.stringify([checkout, ticket]);
}

/** Expansion belongs to an inspector or reader frame on the current qualified ticket. */
export class TicketNoteWindows {
  #windows = new Map<string, TicketNoteWindow>();

  current(scope: string, ticket: string): TicketNoteWindow | undefined {
    const window = this.#windows.get(scope);
    return window?.ticket === ticket ? window : undefined;
  }

  open(scope: string, ticket: string): TicketNoteWindow {
    const existing = this.current(scope, ticket);
    if (existing) return existing;
    const window = { scope, ticket, data: signal<NoteWindowData>({}) };
    this.#windows.set(scope, window);
    return window;
  }

  reveal(scope: string, ticket: string, target: string) {
    const window = this.open(scope, ticket);
    window.data.value = { ...window.data.peek(), target };
  }

  move(from: string, to: string, ticket: string) {
    const window = this.current(from, ticket);
    if (!window) return;
    this.#windows.delete(from);
    this.#windows.set(to, { ...window, scope: to });
  }

  close(scope: string) {
    this.#windows.delete(scope);
  }

  reset() {
    this.#windows.clear();
  }
}

/** Grouped children travel with their note. Explicit targets can be shown outside the tail. */
export function ticketNotePage<T extends { id: string; aiFeedback?: readonly { id: string }[] }>(
  notes: readonly T[],
  revealed: readonly string[] | undefined,
  targets: ReadonlySet<string>,
) {
  const revealedIds = new Set(revealed),
    anchoredIndex = notes.findIndex((note) => revealedIds.has(note.id));
  const newestStart = Math.max(0, notes.length - initialNoteCount);
  const start = anchoredIndex >= 0 ? Math.min(newestStart, anchoredIndex) : newestStart;
  const shown: T[] = [],
    hidden: string[] = [];

  for (const [index, note] of notes.entries()) {
    if (index >= start || targets.has(note.id) || note.aiFeedback?.some((child) => targets.has(child.id))) {
      shown.push(note);
    } else {
      hidden.push(note.id);
    }
  }

  return { shown, earlier: hidden.slice(-earlierNoteBatch) };
}

function earlierNoteIds(encoded: string): string[] {
  try {
    const ids: unknown = JSON.parse(encoded);
    if (Array.isArray(ids) && ids.length <= earlierNoteBatch && ids.every((id) => typeof id === 'string')) return ids;
  } catch {
    // A detached or altered control can no longer identify a valid note window.
  }
  return [];
}

/** Share the same declarative continuation between the real app and its reader specimen. */
export function wireTicketNoteWindows(root: HTMLElement, windows: TicketNoteWindows) {
  return delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.showEarlierTicketNotes.selector, (_event, target) => {
    const button = target as HTMLElement;
    const { noteWindowScope, noteWindowTicket, earlierNotes } = button.dataset;
    if (!noteWindowScope || !noteWindowTicket || !earlierNotes) return;
    const window = windows.current(noteWindowScope, noteWindowTicket);
    if (!window) return;
    const ids = earlierNoteIds(earlierNotes);
    const earliestNote = ids[0];
    if (!earliestNote) return;

    const notesSection = button.closest('[data-component="ticket-notes"]');
    const doc = button.ownerDocument;
    const restoreFocus = doc.activeElement === button;
    const current = window.data.peek();
    window.data.value = { ...current, revealed: [...new Set([...ids, ...(current.revealed ?? [])])] };

    if (restoreFocus && notesSection) {
      queueMicrotask(() => {
        if (button.isConnected || doc.activeElement !== doc.body) return;
        const firstNew = notesSection.querySelector<HTMLElement>(
          `[data-component="note-card"][data-note-id="${CSS.escape(earliestNote)}"]`,
        );
        if (firstNew) {
          if (!firstNew.hasAttribute('tabindex')) firstNew.tabIndex = -1;
          firstNew.focus({ preventScroll: true });
        }
      });
    }
  });
}
