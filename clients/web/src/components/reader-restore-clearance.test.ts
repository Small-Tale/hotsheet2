import { describe, expect, it, vi } from 'vitest';

import {
  type ClearanceBox,
  RESTORE_CLEARANCE_PROPERTY,
  restoreClearance,
  type RestoreClearanceEnvironment,
  wireReaderRestoreClearance,
} from './reader-restore-clearance';

const scrollport: ClearanceBox = { top: 100, bottom: 844, left: 0, right: 390 };

describe('restoreClearance (HS2-7D85SD)', () => {
  it('clears a control that covers the scrollport block end, rounded up', () => {
    expect(restoreClearance(scrollport, { top: 783.5, bottom: 828, left: 330, right: 374 })).toBe(61);
  });

  it('needs none without a scrollport or control, beside it, below it, above it, or with an empty box', () => {
    const control = { top: 784, bottom: 828, left: 330, right: 374 };
    expect(restoreClearance(undefined, control)).toBe(0);
    expect(restoreClearance(scrollport, undefined)).toBe(0);
    expect(restoreClearance(scrollport, { ...control, left: 400, right: 444 })).toBe(0);
    expect(restoreClearance(scrollport, { ...control, left: -50, right: 0 })).toBe(0);
    expect(restoreClearance(scrollport, { ...control, top: 844, bottom: 888 })).toBe(0);
    expect(restoreClearance(scrollport, { ...control, top: 40, bottom: 100 })).toBe(0);
    expect(restoreClearance(scrollport, { top: 0, bottom: 0, left: 0, right: 0 })).toBe(0);
  });
});

/** An element as far as the wiring reads it: its box, inline style, and whether a dialog holds it. */
function element(initial: ClearanceBox, inDialog = false) {
  const box: { -readonly [K in keyof ClearanceBox]: number } = { ...initial };
  const style = new Map<string, string>();
  return {
    box,
    getBoundingClientRect: () => box,
    closest: (selector: string) => (selector === 'dialog' && inDialog ? {} : null),
    style: {
      getPropertyValue: (name: string) => style.get(name) ?? '',
      setProperty: vi.fn((name: string, value: string) => style.set(name, value)),
      removeProperty: (name: string) => style.delete(name),
    },
  };
}
type Fake = ReturnType<typeof element>;

function harness(shell: Fake, columns: Fake[], initialControl?: Fake) {
  let control = initialControl;
  let resize: () => void = () => undefined;
  let mutate: () => void = () => undefined;
  const frames: (() => void)[] = [];
  const observe = vi.fn(),
    unobserve = vi.fn();
  const environment: RestoreClearanceEnvironment = {
    createResizeObserver: (callback) => {
      resize = callback;
      return { observe, unobserve, disconnect: vi.fn() };
    },
    createMutationObserver: (callback) => {
      mutate = callback;
      return { observe: vi.fn(), disconnect: vi.fn() };
    },
    requestFrame: (callback) => frames.push(callback),
    cancelFrame: vi.fn(),
    // Each fake column is its own scrollport.
    scrollportOf: (column) => column,
  };
  const root = {
    querySelectorAll: () => columns,
    querySelector: (selector: string) => (selector === '.app-shell' ? shell : (control ?? null)),
  } as unknown as HTMLElement;
  const dispose = wireReaderRestoreClearance(root, environment);
  return {
    observe,
    unobserve,
    rerender: (next: Fake | undefined) => {
      control = next;
      mutate();
      frames.splice(0).forEach((run) => {
        run();
      });
    },
    resize: () => {
      resize();
    },
    dispose,
  };
}

const value = (node: Fake) => node.style.getPropertyValue(RESTORE_CLEARANCE_PROPERTY);

describe('wireReaderRestoreClearance (HS2-7D85SD)', () => {
  it('publishes the cover of the phone reader on the shell, follows the control and size, and cleans up', () => {
    const shell = element({ top: 0, bottom: 844, left: 0, right: 390 }),
      dialogReader = element({ ...scrollport }, true),
      phoneReader = element({ ...scrollport }),
      toolbar = element({ top: 784, bottom: 828, left: 330, right: 374 }),
      wiring = harness(shell, [dialogReader, phoneReader], toolbar);
    // The desktop dialog reader is skipped; the phone reader's scrollport is measured.
    expect(value(shell)).toBe('60px');
    expect(wiring.observe).toHaveBeenCalledWith(phoneReader);
    expect(wiring.observe).toHaveBeenCalledWith(toolbar);
    expect(wiring.observe).not.toHaveBeenCalledWith(dialogReader);
    // Opening the drawer removes its restore control.
    wiring.rerender(undefined);
    expect(value(shell)).toBe('0px');
    expect(wiring.unobserve).toHaveBeenCalledWith(toolbar);
    // Collapsing it again brings the control back.
    wiring.rerender(toolbar);
    expect(value(shell)).toBe('60px');
    // A shorter viewport moves both edges; the size change re-measures.
    phoneReader.box.bottom = 700;
    toolbar.box.top = 660;
    toolbar.box.bottom = 704;
    wiring.resize();
    expect(value(shell)).toBe('40px');
    // An unchanged value is never rewritten, so a publish cannot feed the style observer.
    const writes = shell.style.setProperty.mock.calls.length;
    wiring.resize();
    expect(shell.style.setProperty.mock.calls.length).toBe(writes);
    wiring.dispose();
    expect(value(shell)).toBe('');
  });

  it('publishes nothing without a reader', () => {
    const shell = element({ top: 0, bottom: 844, left: 0, right: 390 }),
      toolbar = element({ top: 784, bottom: 828, left: 330, right: 374 });
    harness(shell, [], toolbar);
    expect(value(shell)).toBe('0px');
  });
});
