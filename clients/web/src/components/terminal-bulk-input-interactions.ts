import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';

export type TerminalBulkInputAction = 'discard' | 'save' | 'send';

interface TerminalBulkInputBindings {
  open: (trigger: Element) => void;
  change: (text: string) => void;
  finish: (action: TerminalBulkInputAction) => void;
  close: () => boolean;
  closed?: () => void;
}

export function wireTerminalBulkInput(root: HTMLElement, bindings: TerminalBulkInputBindings): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', TERMINALS_ACTIONS.prepareTerminalText.selector, (_, target) => {
      bindings.open(target);
    }),
  );
  lifetime.add(
    delegate(root, 'input', TERMINALS_TARGETS.terminalBulkInputField.selector, (_, target) => {
      if (target instanceof HTMLTextAreaElement) bindings.change(target.value);
    }),
  );
  for (const [action, control] of [
    ['discard', TERMINALS_ACTIONS.discardTerminalBulkInput],
    ['save', TERMINALS_ACTIONS.saveTerminalBulkInput],
    ['send', TERMINALS_ACTIONS.sendTerminalBulkInput],
  ] as const) {
    lifetime.add(
      delegate(root, 'click', control.selector, () => {
        bindings.finish(action);
      }),
    );
  }
  lifetime.add(
    delegate(root, 'kui-request-close', TERMINALS_TARGETS.terminalBulkInputDialog.selector, (event) => {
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
