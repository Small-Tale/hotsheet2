import { attr, delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { INSPECTOR_AND_EDITOR_ACTIONS, INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import {
  clickBeginsMarkdownEdit,
  clickCompletingShiftedPress,
  type EditSurfacePress,
  type FirstPress,
  firstPressOf,
  keyBeginsMarkdownEdit,
  pressOnEditSurface,
  repeatPressOfOpenedEditor,
  repeatPressWouldLeaveNewEditor,
} from '../markdown-click-edit';

/** MarkdownEditor's default expand toggle (`expandAction`). */
const TOGGLE_MARKDOWN_EXPANDED = attr('data-action', 'toggle-markdown-expanded');

/**
 * Begin editing a click-to-edit surface whose release missed it because closing another editor
 * re-flowed the panel between press and release (HS2-628K80). A click inside the surface keeps the
 * ordinary delegated path; this handles only a click the browser retargeted to an ancestor.
 */
function wireShiftedPressEdit(root: HTMLElement, selector: string, begin: (surface: HTMLElement) => void): () => void {
  const lifetime = createScope();
  let press: EditSurfacePress | undefined;
  lifetime.add(
    delegateCapture(root, 'mousedown', '*', (event) => {
      press = pressOnEditSurface(event as MouseEvent, selector);
    }),
  );
  lifetime.add(
    delegate(root, 'click', '*', (event) => {
      const surface = clickCompletingShiftedPress(event as MouseEvent, press);
      press = undefined;
      if (surface) begin(surface as HTMLElement);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

/**
 * Side effects for the ticket content editors (HS2-KM3DNM): the NoteComposer, NoteCard inline note
 * editing, and the MarkdownEditor details editor. Production passes the inspector, reader, and linked
 * reader-frame state with their autosaves; the UX demo passes fixture callbacks, so both resolve the
 * same edit entry, draft, focus-leave, and submit gestures.
 */
export interface NoteComposerBindings {
  /** Each gesture receives the composer element it came from, so a linked reader frame owns its own composer. */
  readonly open: (target: HTMLElement) => void;
  readonly setDraft: (value: string, target: HTMLElement) => void;
  readonly cancel: (target: HTMLElement) => void;
  /** Focus left the composer for another surface. */
  readonly finish?: (target: HTMLElement) => void;
  /** The composer form was submitted; the helper has already prevented navigation. */
  readonly submit: (target: HTMLElement) => void;
}

/** Wire every NoteComposer under `root`. */
export function wireNoteComposer(root: HTMLElement, bindings: NoteComposerBindings): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.addTicketNote.selector, (_event, target) => {
      bindings.open(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'input', INSPECTOR_AND_EDITOR_TARGETS.newNoteBodyField.selector, (_event, target) => {
      bindings.setDraft((target as HTMLTextAreaElement).value, target as HTMLElement);
    }),
  );
  if (bindings.finish)
    lifetime.add(
      delegate(root, 'focusout', INSPECTOR_AND_EDITOR_TARGETS.newNoteBodyField.selector, (event, target) => {
        const next = (event as FocusEvent).relatedTarget;
        if (next instanceof Node && target.closest('[data-component="note-composer"]')?.contains(next)) return;
        // Minimizing keeps the reader's unsent note as a draft instead of finishing it (HS2-Q8WF64).
        if (
          next instanceof Node &&
          'closest' in next &&
          (next as Element).closest(INSPECTOR_AND_EDITOR_ACTIONS.minimizeTicketReader.selector)
        )
          return;
        bindings.finish?.(target as HTMLElement);
      }),
    );
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.cancelNewNote.selector, (_event, target) => {
      bindings.cancel(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'submit', INSPECTOR_AND_EDITOR_ACTIONS.createNoteForm.selector, (event, target) => {
      event.preventDefault();
      bindings.submit(target as HTMLElement);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

export interface NoteEditorBindings {
  /** A click or Enter/Space on a rendered note body began editing note `noteId`. */
  readonly begin: (noteId: string, target: HTMLElement) => void;
  /**
   * The explicit Edit Note action, or a double-click on the prompt body, opened a FEEDBACK NEEDED
   * prompt for editing (HS2-ZXGEFE). Replies still go through the response editor.
   */
  readonly beginPrompt: (noteId: string, target: HTMLElement) => void;
  /** A keystroke in a note editor; `response` marks a feedback reply rather than an edit. */
  readonly input: (field: HTMLTextAreaElement, noteId: string | undefined, response: boolean) => void;
  /** Focus left a note edit (never a feedback reply): write it once and close it. */
  readonly finish: (field: HTMLTextAreaElement) => void;
  /** The explicit save of a note edit or feedback reply. */
  readonly save: (button: HTMLElement) => void;
}

/** Whether `element` is a note edit field (not a reply) for note `id` other than `field`. */
function sameNoteEdit(element: Element | null, field: HTMLTextAreaElement, id: string): boolean {
  const other = element as HTMLElement | null;
  return (
    other !== null &&
    other !== field &&
    other.getAttribute('name') === 'note-body' &&
    other.dataset.noteId === id &&
    other.dataset.noteResponse !== 'true'
  );
}

/**
 * Whether the edit `field` held continues in a redrawn field: focus moved into the same note's
 * redrawn edit, or a redraw removed `field` and drew that edit again (it takes focus next).
 */
function editContinuesElsewhere(field: HTMLTextAreaElement): boolean {
  const id = field.dataset.noteId;
  if (!id) return false;
  const document = field.ownerDocument;
  if (sameNoteEdit(document.activeElement, field, id)) return true;
  if (field.isConnected) return false;
  for (const other of document.querySelectorAll(INSPECTOR_AND_EDITOR_TARGETS.noteBodyField.selector))
    if (sameNoteEdit(other, field, id)) return true;
  return false;
}

/** Wire NoteCard inline edit entry, drafting, focus-leave autosave, and save under `root`. */
export function wireNoteEditor(root: HTMLElement, bindings: NoteEditorBindings): () => void {
  const lifetime = createScope(),
    begin = (target: Element) => {
      const note = target.closest<HTMLElement>('[data-note-id]');
      if (note?.dataset.noteId) bindings.begin(note.dataset.noteId, target as HTMLElement);
    };
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_TARGETS.editOnClick.selector, (event, target) => {
      if (clickBeginsMarkdownEdit(event as MouseEvent, target)) begin(target);
    }),
  );
  lifetime.add(wireShiftedPressEdit(root, INSPECTOR_AND_EDITOR_TARGETS.editOnClick.selector, begin));
  lifetime.add(
    delegate(root, 'keydown', INSPECTOR_AND_EDITOR_TARGETS.editOnClick.selector, (event, target) => {
      if (!keyBeginsMarkdownEdit(event as KeyboardEvent, target)) return;
      event.preventDefault();
      begin(target);
    }),
  );
  const beginPrompt = (target: Element) => {
    const note = target.closest<HTMLElement>('[data-note-id]');
    if (note?.dataset.noteId) bindings.beginPrompt(note.dataset.noteId, target as HTMLElement);
  };
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.editFeedbackPrompt.selector, (_event, target) => {
      beginPrompt(target);
    }),
  );
  lifetime.add(
    delegate(root, 'dblclick', INSPECTOR_AND_EDITOR_TARGETS.feedbackPromptBody.selector, (event, target) => {
      // A link or control inside the rendered prompt keeps its own action, and a sidebar choice option
      // toggles on each click rather than opening the editor on a double toggle (HS2-08EAH1).
      // A double-click whose first click opened another editor opens no prompt (HS2-JFWZPR).
      if (event.defaultPrevented) return;
      if ((event.target as Element).closest('a, button, input, textarea, [role="button"], [data-choice-id]')) return;
      beginPrompt(target);
    }),
  );
  lifetime.add(
    delegate(root, 'input', INSPECTOR_AND_EDITOR_TARGETS.noteBodyField.selector, (_event, target) => {
      const field = target as HTMLTextAreaElement;
      bindings.input(field, field.dataset.noteId, field.dataset.noteResponse === 'true');
    }),
  );
  lifetime.add(
    delegate(root, 'focusout', INSPECTOR_AND_EDITOR_TARGETS.noteBodyField.selector, (_event, target) => {
      const field = target as HTMLTextAreaElement;
      if (field.dataset.noteResponse === 'true') return;
      // HS2-H9ZB5N: a layout crossing redraws the reader (a pushed phone view, or the wide reader
      // dialog), and Chromium reports the redraw removing the focused field, or the new surface taking
      // focus, as focus leaving it. Once the redraw settles, an edit that continues in the redrawn field
      // is still the person's edit; only a real leave finishes it.
      queueMicrotask(() => {
        if (!editContinuesElsewhere(field)) bindings.finish(field);
      });
    }),
  );
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.saveNoteEdit.selector, (_event, target) => {
      bindings.save(target as HTMLElement);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

export interface MarkdownDetailsEditorBindings {
  /** A click or Enter/Space on the rendered Markdown began editing it. */
  readonly begin: (target: HTMLElement) => void;
  readonly input: (field: HTMLTextAreaElement) => void;
  /**
   * Focus left the Markdown source. `insideEditor` is true when it moved to another control of the
   * same MarkdownEditor, which keeps the edit open.
   */
  readonly focusLeave: (field: HTMLTextAreaElement, next: EventTarget | null, insideEditor: boolean) => void;
  /** The expand toggle, when the host shows it. */
  readonly toggleExpanded?: () => void;
}

/**
 * Wire MarkdownEditor edit entry, drafting, and focus-leave under `root`, plus the guard that keeps a
 * habitual double-click's repeat press inside the editor its first click opened.
 */
export function wireMarkdownDetailsEditor(root: HTMLElement, bindings: MarkdownDetailsEditorBindings): () => void {
  const lifetime = createScope();
  lifetime.add(wireShiftedPressEdit(root, INSPECTOR_AND_EDITOR_ACTIONS.editMarkdown.selector, bindings.begin));
  // The repeat press of a double-click whose first click opened an editor stays in that editor even
  // when the editor's re-flow moved other content under the pointer (HS2-JFWZPR): its press keeps
  // focus, and its click and dblclick start no other edit.
  let first: FirstPress | undefined,
    repeat = false;
  lifetime.add(
    delegateCapture(root, 'mousedown', '*', (event) => {
      const press = event as MouseEvent,
        active = document.activeElement;
      repeat = repeatPressOfOpenedEditor(press, first, active);
      if (press.detail <= 1) first = firstPressOf(press, active);
      if (repeat || repeatPressWouldLeaveNewEditor(press, active)) event.preventDefault();
    }),
  );
  for (const type of ['click', 'dblclick'])
    lifetime.add(
      delegateCapture(root, type, '*', (event) => {
        if (repeat && (event as MouseEvent).detail >= 2) event.preventDefault();
      }),
    );
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.editMarkdown.selector, (event, target) => {
      if (clickBeginsMarkdownEdit(event as MouseEvent, target)) bindings.begin(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', INSPECTOR_AND_EDITOR_ACTIONS.editMarkdown.selector, (event, target) => {
      if (!keyBeginsMarkdownEdit(event as KeyboardEvent, target)) return;
      event.preventDefault();
      bindings.begin(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'input', INSPECTOR_AND_EDITOR_TARGETS.markdownSourceField.selector, (_event, target) => {
      bindings.input(target as HTMLTextAreaElement);
    }),
  );
  lifetime.add(
    delegate(root, 'focusout', INSPECTOR_AND_EDITOR_TARGETS.markdownSourceField.selector, (event, target) => {
      const next = (event as FocusEvent).relatedTarget,
        insideEditor =
          next instanceof Node && Boolean(target.closest('[data-component="markdown-editor"]')?.contains(next));
      bindings.focusLeave(target as HTMLTextAreaElement, next, insideEditor);
    }),
  );
  if (bindings.toggleExpanded) {
    const toggle = bindings.toggleExpanded;
    // A pointer press on the toggle keeps focus in the source, so expanding never ends the edit.
    // WebKit never focuses a pressed button, so the blur would otherwise leave the editor (HS2-628K80).
    lifetime.add(
      delegate(root, 'mousedown', TOGGLE_MARKDOWN_EXPANDED.selector, (event) => {
        event.preventDefault();
      }),
    );
    lifetime.add(
      delegate(root, 'click', TOGGLE_MARKDOWN_EXPANDED.selector, () => {
        toggle();
      }),
    );
  }
  return () => {
    lifetime.dispose();
  };
}
