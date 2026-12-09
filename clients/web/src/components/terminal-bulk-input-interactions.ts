import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { coalescedDraft, scheduleDraft } from '../draft-input-coalescing';
import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';

export type TerminalBulkInputAction = 'discard' | 'save' | 'send';

interface TerminalBulkInputBindings {
  open: (trigger: Element) => void;
  /**
   * The text changed. It reaches the app at a typing pause, focus loss, an action or a close request,
   * not per keystroke, except a key that empties or fills the field, which enables the actions at once
   * (HS2-VX4PW6).
   */
  change: (text: string) => void;
  finish: (action: TerminalBulkInputAction) => void;
  close: () => boolean;
  closed?: () => void;
}

export function wireTerminalBulkInput(root: HTMLElement, bindings: TerminalBulkInputBindings): () => void {
  const lifetime = createScope();
  // Writing the text re-renders the whole app (HS2-VX4PW6); the textarea keeps the live text.
  const textInput = coalescedDraft<string>((text) => {
      bindings.change(text);
    }),
    // Whether the last text the app saw was empty; unknown after opening, so the first key publishes.
    published: { empty?: boolean } = {};
  lifetime.add(() => {
    textInput.flush();
  });
  lifetime.add(
    delegate(root, 'click', TERMINALS_ACTIONS.prepareTerminalText.selector, (_, target) => {
      textInput.flush();
      published.empty = undefined;
      bindings.open(target);
    }),
  );
  lifetime.add(
    delegate(root, 'input', TERMINALS_TARGETS.terminalBulkInputField.selector, (_, target) => {
      if (!(target instanceof HTMLTextAreaElement)) return;
      const empty = !target.value;
      scheduleDraft(textInput, target.value, empty !== published.empty);
      published.empty = empty;
    }),
  );
  lifetime.add(
    delegate(root, 'focusout', TERMINALS_TARGETS.terminalBulkInputField.selector, () => {
      textInput.flush();
    }),
  );
  for (const [action, control] of [
    ['discard', TERMINALS_ACTIONS.discardTerminalBulkInput],
    ['save', TERMINALS_ACTIONS.saveTerminalBulkInput],
    ['send', TERMINALS_ACTIONS.sendTerminalBulkInput],
  ] as const) {
    lifetime.add(
      delegate(root, 'click', control.selector, () => {
        textInput.flush();
        bindings.finish(action);
      }),
    );
  }
  lifetime.add(
    delegate(root, 'kui-request-close', TERMINALS_TARGETS.terminalBulkInputDialog.selector, (event) => {
      textInput.flush();
      if (!bindings.close()) event.preventDefault();
    }),
  );
  lifetime.add(
    delegateCapture(root, 'close', TERMINALS_TARGETS.terminalBulkInputDialog.selector, (event, target) => {
      if (event.target === target) bindings.closed?.();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
