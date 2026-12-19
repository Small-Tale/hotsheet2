import { describe, expect, it } from 'vitest';

import { wireDialogFooterFollow } from './dialog-footer-follow';

const SELECTOR = '[data-dialog-component="ai-conversation"]';

/** An element whose `closest` answers from a fixed ancestor chain. */
function element(name: string, ancestors: Element[] = [], isDialog = false): Element {
  const self = {
    name,
    closest: (selector: string) => {
      if (selector !== SELECTOR) return null;
      if (isDialog) return self;
      return ancestors.find((ancestor) => (ancestor as unknown as { dialog: boolean }).dialog) ?? null;
    },
    dialog: isDialog,
  };
  return self as unknown as Element;
}

function harness() {
  let deliver: ((records: readonly MutationRecord[]) => void) | undefined;
  const observed: { root: Node; options: MutationObserverInit }[] = [];
  let disconnected = 0;
  const followed: Element[] = [];
  const root = {} as Node;
  const dispose = wireDialogFooterFollow(root, {
    selector: SELECTOR,
    follow: (dialog) => followed.push(dialog),
    createMutationObserver: (callback) => {
      deliver = callback;
      return {
        observe: (target: Node, options?: MutationObserverInit) =>
          observed.push({ root: target, options: options ?? {} }),
        disconnect: () => {
          disconnected += 1;
        },
      };
    },
  });
  const mutate = (...targets: Element[]) => {
    deliver!(
      targets.map((target) => ({ target, type: 'attributes', attributeName: 'style' }) as unknown as MutationRecord),
    );
  };
  return { observed, followed, dispose, mutate, disconnected: () => disconnected };
}

describe('wireDialogFooterFollow (HS2-H307VR)', () => {
  it('observes style writes under the root, and only those', () => {
    const { observed } = harness();
    expect(observed).toHaveLength(1);
    expect(observed[0]?.options).toEqual({ subtree: true, attributes: true, attributeFilter: ['style'] });
  });

  it('follows the dialog whose style Kerf republished, once per batch of records', () => {
    const { followed, mutate } = harness();
    const dialog = element('dialog', [], true);
    mutate(dialog, dialog);
    expect(followed).toEqual([dialog]);
    mutate(dialog);
    expect(followed).toEqual([dialog, dialog]);
  });

  it('follows the enclosing dialog for a style write inside it, and ignores writes outside any dialog', () => {
    const { followed, mutate } = harness();
    const dialog = element('dialog', [], true),
      footer = element('footer', [dialog]),
      elsewhere = element('ticket-list');
    mutate(elsewhere);
    expect(followed).toEqual([]);
    mutate(footer, elsewhere);
    expect(followed).toEqual([dialog]);
  });

  it('follows each of several dialogs in one batch', () => {
    const { followed, mutate } = harness();
    const first = element('first', [], true),
      second = element('second', [], true);
    mutate(first, second, first);
    expect(followed).toEqual([first, second]);
  });

  it('ignores a non-element target such as a text node', () => {
    const { followed, mutate } = harness();
    mutate({} as Element);
    expect(followed).toEqual([]);
  });

  it('disconnects on dispose', () => {
    const { dispose, disconnected } = harness();
    dispose();
    expect(disconnected()).toBe(1);
  });
});
