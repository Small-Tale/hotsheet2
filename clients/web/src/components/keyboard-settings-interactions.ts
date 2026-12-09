import { delegate, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { chordFromEvent, type ShortcutChord, shortcutDef } from '../keyboard-shortcuts';

/** One shortcut-editor gesture, reported after its state change (HS2-60YA8A). */
export type KeyboardSettingsEvent =
  | { readonly kind: 'capture'; readonly id: string }
  | { readonly kind: 'cancel'; readonly id: string }
  /** A modifier-only keystroke: recording keeps waiting for a non-modifier key. */
  | { readonly kind: 'waiting'; readonly id: string }
  | { readonly kind: 'commit'; readonly id: string; readonly chord: ShortcutChord }
  | { readonly kind: 'reset'; readonly id: string }
  | { readonly kind: 'reset-all' };

/**
 * State and side effects for KeyboardSettings (HS2-60YA8A). Production passes the runtime's
 * shortcut signals and a `localStorage` writer; the UX demo passes its own in-memory signals and
 * no storage, so both resolve the same record, commit, cancel, and reset gestures.
 */
export interface KeyboardSettingsBindings {
  /** Device-local rebindings; the helper assigns the next value before calling `persist`. */
  readonly overrides: Signal<Record<string, ShortcutChord>>;
  /** The shortcut currently recording a new chord. */
  readonly capturingId: Signal<string | undefined>;
  /** Whether Cmd (Apple) or Ctrl is the primary command modifier when recording. */
  readonly apple: () => boolean;
  /** Save the next overrides (production: `saveShortcutOverrides`). */
  readonly persist: (next: Record<string, ShortcutChord>) => void;
  /** Observe each gesture (the demo's event line); production omits it. */
  readonly report?: (event: KeyboardSettingsEvent) => void;
  /** Only handle editors inside this ancestor selector (the demo's own specimen); default: all under `root`. */
  readonly within?: string;
}

/** Wire every KeyboardSettings shortcut editor under `root`. */
export function wireKeyboardSettings(root: HTMLElement, bindings: KeyboardSettingsBindings): () => void {
  const lifetime = createScope();
  const { overrides, capturingId } = bindings;
  const report = (event: KeyboardSettingsEvent) => bindings.report?.(event);
  const shortcutId = (target: Element) => (target as HTMLElement).dataset.shortcutId;
  const scoped = (selector: string) => (bindings.within ? `${bindings.within} ${selector}` : selector);

  function setCapturing(id: string | undefined) {
    capturingId.value = id;
    if (id === undefined) return;
    // Escape now: the frames below can run after the root (or a test's DOM) is gone.
    const selector = scoped(`[data-shortcut-capture="${CSS.escape(id)}"]`);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (root.isConnected) root.querySelector<HTMLElement>(selector)?.focus();
      }),
    );
  }
  function save(next: Record<string, ShortcutChord>) {
    overrides.value = next;
    bindings.persist(next);
  }

  lifetime.add(
    delegate(root, 'click', scoped(COMMANDS_AND_AI_ACTIONS.editShortcut.selector), (_event, target) => {
      const id = shortcutId(target);
      if (!id || !shortcutDef(id)?.editable) return;
      setCapturing(id);
      report({ kind: 'capture', id });
    }),
  );
  lifetime.add(
    delegate(root, 'click', scoped(COMMANDS_AND_AI_ACTIONS.cancelShortcutCapture.selector), () => {
      const id = capturingId.value;
      setCapturing(undefined);
      if (id !== undefined) report({ kind: 'cancel', id });
    }),
  );
  lifetime.add(
    delegate(root, 'click', scoped(COMMANDS_AND_AI_ACTIONS.resetShortcut.selector), (_event, target) => {
      const id = shortcutId(target);
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      if (!id || !overrides.value[id]) return;
      save(Object.fromEntries(Object.entries(overrides.value).filter(([entryId]) => entryId !== id)));
      if (capturingId.value === id) setCapturing(undefined);
      report({ kind: 'reset', id });
    }),
  );
  lifetime.add(
    delegate(root, 'click', scoped(COMMANDS_AND_AI_ACTIONS.resetAllShortcuts.selector), () => {
      save({});
      setCapturing(undefined);
      report({ kind: 'reset-all' });
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', scoped('[data-shortcut-capture]'), (event, target) => {
      const keyboard = event as KeyboardEvent,
        id = (target as HTMLElement).dataset.shortcutCapture;
      if (!id || capturingId.value !== id || !shortcutDef(id)?.editable) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (keyboard.key === 'Escape') {
        setCapturing(undefined);
        report({ kind: 'cancel', id });
        return;
      }
      const chord = chordFromEvent(keyboard, bindings.apple());
      if (!chord) {
        report({ kind: 'waiting', id });
        return;
      }
      save({ ...overrides.value, [id]: chord });
      setCapturing(undefined);
      report({ kind: 'commit', id, chord });
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
