import { describe, expect, it, vi } from 'vitest';

import { wireTicketGuidanceSettings } from './ticket-guidance-settings-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
}));

/** A target whose `closest` finds an entry element with the given dataset, or a form. */
const target = (dataset?: Record<string, string>, form?: HTMLFormElement) =>
  ({
    closest: (selector: string) => (selector === 'form' ? (form ?? null) : dataset ? { dataset } : null),
  }) as unknown as Element;

describe('wireTicketGuidanceSettings (HS2-6HNKGA)', () => {
  it('routes each action with its entry, ignoring targets without one', () => {
    const bindings = {
      addTag: vi.fn(),
      edit: vi.fn(),
      turnOff: vi.fn(),
      reset: vi.fn(),
      remove: vi.fn(),
      changeDraft: vi.fn(),
      submit: vi.fn(),
      cancel: vi.fn(),
      resetFromDialog: vi.fn(),
      retry: vi.fn(),
    };
    registrations.length = 0;
    const dispose = wireTicketGuidanceSettings({} as HTMLElement, bindings);
    const run = (event: string, fragment: string, element: Element, from = new Event(event)) => {
      const found = registrations.filter((item) => item.event === event && item.selector.includes(fragment));
      expect(found.length, fragment).toBeGreaterThan(0);
      for (const item of found) item.handle(from, element);
    };
    const bug = target({ guidanceType: 'category', guidanceKey: 'bug' });
    const tag = target({ guidanceType: 'tag', guidanceKey: 'security' });
    run('click', 'add-tag-guidance', target());
    run('click', '"edit-ticket-guidance"', bug);
    run('click', '"edit-ticket-guidance"', target({ guidanceType: 'other', guidanceKey: 'x' }));
    run('click', 'turn-off-ticket-guidance', bug);
    run('click', '"reset-ticket-guidance"', tag);
    run('click', 'delete-ticket-guidance', tag);
    run('click', 'delete-ticket-guidance', target());
    run('click', 'cancel-ticket-guidance', target());
    run('click', 'reset-ticket-guidance-from-dialog', target());
    run('click', 'retry-ticket-guidance', target());
    expect(bindings.addTag).toHaveBeenCalledTimes(1);
    expect(bindings.edit.mock.calls).toEqual([['category', 'bug']]);
    expect(bindings.turnOff.mock.calls).toEqual([['category', 'bug']]);
    expect(bindings.reset.mock.calls).toEqual([['tag', 'security']]);
    expect(bindings.remove.mock.calls).toEqual([['security']]);
    expect(bindings.cancel).toHaveBeenCalledTimes(1);
    expect(bindings.resetFromDialog).toHaveBeenCalledTimes(1);
    expect(bindings.retry).toHaveBeenCalledTimes(1);

    // Typing reaches the draft only through Kerf's paused `kui-commit`, Save To through `change`.
    const form = {} as HTMLFormElement;
    vi.stubGlobal(
      'FormData',
      class {
        constructor(readonly source: unknown) {}
      },
    );
    try {
      run('kui-commit', 'ticket-guidance-tag', target(undefined, form));
      run('kui-commit', 'ticket-guidance-text', target(undefined, form));
      run('change', 'ticket-guidance-scope', target(undefined, form));
      run('change', 'ticket-guidance-scope', target());
      expect(bindings.changeDraft).toHaveBeenCalledTimes(3);
      expect(registrations.some((item) => item.event === 'input')).toBe(false);
      const submit = new Event('submit', { cancelable: true });
      run('submit', 'submit-ticket-guidance', form, submit);
      expect(submit.defaultPrevented).toBe(true);
      expect(bindings.submit).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }

    // Only the dialog's own close request cancels.
    const dialog = target();
    run('kui-request-close', 'ticket-guidance-dialog', dialog, Object.assign(new Event('x'), {}));
    const own = new Event('kui-request-close');
    Object.defineProperty(own, 'target', { value: dialog });
    run('kui-request-close', 'ticket-guidance-dialog', dialog, own);
    expect(bindings.cancel).toHaveBeenCalledTimes(2);
    dispose();
  });
});
