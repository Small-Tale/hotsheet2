import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { wireTerminalBulkInput } from './terminal-bulk-input-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => {
  const register = (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  };
  return { ...(await original<typeof import('kerfjs')>()), delegate: register, delegateCapture: register };
});
const handler = (event: string, selector: string) =>
  registrations.find((item) => item.event === event && item.selector.includes(selector))!.handle;

// A textarea the handler accepts: `instanceof HTMLTextAreaElement` in a DOM-less unit run.
class FakeTextArea {
  value = '';
}

describe('wireTerminalBulkInput text coalescing (HS2-VX4PW6)', () => {
  const calls: string[] = [];
  const bindings = {
    open: vi.fn(() => calls.push('open')),
    change: vi.fn((text: string) => calls.push(`change ${text}`)),
    finish: vi.fn((action: string) => calls.push(`finish ${action}`)),
    close: vi.fn(() => {
      calls.push('close');
      return true;
    }),
  };
  let dispose: () => void;
  const field = new FakeTextArea();
  const type = (value: string) => {
    field.value = value;
    handler('input', '[name="terminal-bulk-input"]')(new Event('input'), field as unknown as Element);
  };
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('HTMLTextAreaElement', FakeTextArea);
    registrations.length = 0;
    calls.length = 0;
    dispose = wireTerminalBulkInput({} as HTMLElement, bindings);
    handler('click', '[data-action="prepare-terminal-text"]')(new Event('click'), {} as Element);
  });
  afterEach(() => {
    dispose();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it('publishes the first key and an emptying key at once, the rest at the typing pause', () => {
    type('e');
    type('ec');
    type('ech');
    expect(calls).toEqual(['open', 'change e']);
    vi.advanceTimersByTime(150);
    expect(calls).toEqual(['open', 'change e', 'change ech']);
    type('');
    expect(calls.at(-1)).toBe('change ');
    type('x');
    expect(calls.at(-1)).toBe('change x');
  });

  it('lands pending text before every action, a close request and focus loss', () => {
    type('a');
    type('ab');
    handler('click', '[data-action="send-terminal-bulk-input"]')(new Event('click'), {} as Element);
    type('abc');
    handler('click', '[data-action="save-terminal-bulk-input"]')(new Event('click'), {} as Element);
    type('abcd');
    handler('kui-request-close', '[data-dialog-component="terminal-bulk-input-dialog"]')(
      { preventDefault: vi.fn() } as unknown as Event,
      {} as Element,
    );
    type('abcde');
    handler('focusout', '[name="terminal-bulk-input"]')(new Event('focusout'), {} as Element);
    type('abcdef');
    dispose();
    expect(calls).toEqual([
      'open',
      'change a',
      'change ab',
      'finish send',
      'change abc',
      'finish save',
      'change abcd',
      'close',
      'change abcde',
      'change abcdef',
    ]);
  });

  it('treats the first key after reopening as unknown, so a saved draft never hides Send', () => {
    type('saved');
    vi.advanceTimersByTime(150);
    handler('click', '[data-action="discard-terminal-bulk-input"]')(new Event('click'), {} as Element);
    handler('click', '[data-action="prepare-terminal-text"]')(new Event('click'), {} as Element);
    calls.length = 0;
    type('saved draft');
    expect(calls).toEqual(['change saved draft']);
  });
});
