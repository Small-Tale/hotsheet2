import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { activityGroupExpanded, expandedActivityGroups } from '../conversation-activity-disclosure';
import { conversationContextMenu } from '../conversation-context-menu';
import { wireAiConversation } from './ai-conversation-interactions';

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
const wireMessageComposers = vi.hoisted(() => vi.fn(() => () => undefined));
vi.mock('@kerfjs/ui/wire-message-composers', () => ({ wireMessageComposers }));
vi.mock('./context-menu-dismissal', () => ({ wireContextMenuDismissal: () => () => undefined }));
vi.mock('../context-menu-position', async (original) => ({
  ...(await original<typeof import('../context-menu-position')>()),
  revealContextPopupMenu: vi.fn(),
}));
const handler = (event: string, selector: string) =>
  registrations.find((item) => item.event === event && item.selector === selector)!.handle;
const bindings = () => ({
  onHidden: vi.fn(),
  save: vi.fn(),
  pickMessage: vi.fn(),
  contextMessageIds: vi.fn((_connectionId: string, messageId: string) => [messageId]),
  copyMessages: vi.fn(),
  downloadMessages: vi.fn(),
  setDraft: vi.fn(),
  recallHistory: vi.fn<(direction: string, value: string, connectionId?: string) => string | undefined>(),
  send: vi.fn<(connectionId?: string) => void>(),
  stop: vi.fn(),
  selectProvider: vi.fn(),
  continueElsewhere: vi.fn(),
  selectModel: vi.fn(),
  selectEffort: vi.fn(),
  openManualModel: vi.fn(),
});

beforeEach(() => {
  registrations.length = 0;
  conversationContextMenu.value = undefined;
  vi.stubGlobal('window', { getSelection: () => ({ toString: () => '' }), innerWidth: 800, innerHeight: 600 });
});
afterEach(() => vi.unstubAllGlobals());

describe('wireAiConversation (HS2-RWY78R)', () => {
  it('opens scoped message actions from right-click and routes Copy/Download without changing selection (HS2-YR405B)', () => {
    const state = bindings();
    state.contextMessageIds.mockReturnValue(['first', 'third']);
    wireAiConversation({} as HTMLElement, state);
    const message = {
        dataset: { messageId: 'first' },
        closest: () => ({ dataset: { selectionId: 'chat-a' } }),
      } as unknown as Element,
      preventDefault = vi.fn(),
      event = {
        target: { closest: () => null },
        clientX: 120,
        clientY: 180,
        preventDefault,
      } as unknown as Event;
    handler('contextmenu', '[data-action="pick-conversation-message"]')(event, message);
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(state.contextMessageIds).toHaveBeenCalledWith('chat-a', 'first');
    expect(conversationContextMenu.value).toMatchObject({
      connectionId: 'chat-a',
      messageIds: ['first', 'third'],
      x: 120,
      y: 180,
    });
    handler('click', '[data-conversation-context-action]')(
      {} as Event,
      {
        dataset: { conversationContextAction: 'copy' },
      } as unknown as Element,
    );
    expect(state.copyMessages).toHaveBeenCalledWith('chat-a', ['first', 'third']);
    expect(conversationContextMenu.value).toBeUndefined();
    handler('contextmenu', '[data-action="pick-conversation-message"]')(event, message);
    handler('click', '[data-conversation-context-action]')(
      {} as Event,
      {
        dataset: { conversationContextAction: 'download' },
      } as unknown as Element,
    );
    expect(state.downloadMessages).toHaveBeenCalledWith('chat-a', ['first', 'third']);
  });

  it('preserves native context menus for nested controls and selected text (HS2-YR405B)', () => {
    const state = bindings(),
      message = {
        dataset: { messageId: 'first' },
        closest: () => ({ dataset: { selectionId: 'chat-a' } }),
      } as unknown as Element,
      preventDefault = vi.fn();
    wireAiConversation({} as HTMLElement, state);
    handler('contextmenu', '[data-action="pick-conversation-message"]')(
      { target: { closest: () => ({}) }, preventDefault } as unknown as Event,
      message,
    );
    expect(preventDefault).not.toHaveBeenCalled();
    expect(conversationContextMenu.value).toBeUndefined();
    vi.stubGlobal('window', { getSelection: () => ({ toString: () => 'selected text' }) });
    handler('contextmenu', '[data-action="pick-conversation-message"]')(
      { target: { closest: () => null }, preventDefault } as unknown as Event,
      message,
    );
    expect(preventDefault).not.toHaveBeenCalled();
    expect(state.contextMessageIds).not.toHaveBeenCalled();
  });

  it('opens the message menu over the word a WebKit secondary click selects, never over a prior selection (HS2-FZ4RQN)', () => {
    const state = bindings(),
      message = {
        dataset: { messageId: 'first' },
        closest: () => ({ dataset: { selectionId: 'chat-a' } }),
      } as unknown as Element,
      selection = { text: '' },
      press = (init: Partial<MouseEvent>) =>
        ({
          button: 0,
          ctrlKey: false,
          metaKey: false,
          shiftKey: false,
          ...init,
          target: { closest: () => null },
          preventDefault: vi.fn(),
        }) as unknown as Event,
      menuEvent = () => {
        const preventDefault = vi.fn();
        return {
          preventDefault,
          event: { target: { closest: () => null }, clientX: 10, clientY: 20, preventDefault } as unknown as Event,
        };
      };
    vi.stubGlobal('window', {
      getSelection: () => ({ toString: () => selection.text }),
      innerWidth: 800,
      innerHeight: 600,
    });
    wireAiConversation({} as HTMLElement, state);
    const mousedown = handler('mousedown', '[data-action="pick-conversation-message"]'),
      contextmenu = handler('contextmenu', '[data-action="pick-conversation-message"]'),
      click = handler('click', '[data-action="pick-conversation-message"]');
    // Right press with no prior selection; WebKit then selects the word under the pointer.
    mousedown(press({ button: 2 }), message);
    selection.text = 'remains';
    let menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).toHaveBeenCalledOnce();
    expect(conversationContextMenu.value).toMatchObject({ connectionId: 'chat-a', messageIds: ['first'] });
    conversationContextMenu.value = undefined;
    // The recorded press is consumed: a later contextmenu without a press reads the live selection.
    menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).not.toHaveBeenCalled();
    // A selection the reader made before the right press keeps the native menu.
    mousedown(press({ button: 2 }), message);
    menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).not.toHaveBeenCalled();
    expect(conversationContextMenu.value).toBeUndefined();
    // Ctrl-click (the macOS secondary click) behaves the same way.
    selection.text = '';
    mousedown(press({ ctrlKey: true }), message);
    selection.text = 'remains';
    menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).toHaveBeenCalledOnce();
    conversationContextMenu.value = undefined;
    // A Ctrl-click that ends in a click (off macOS) opened no menu and leaves nothing recorded.
    selection.text = '';
    mousedown(press({ ctrlKey: true }), message);
    click(press({ ctrlKey: true }), message);
    selection.text = 'dragged';
    menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).not.toHaveBeenCalled();
    // A plain left press records nothing.
    mousedown(press({}), message);
    menu = menuEvent();
    contextmenu(menu.event, message);
    expect(menu.preventDefault).not.toHaveBeenCalled();
  });

  it('delegates Enter-to-send to Kerf wireMessageComposers instead of an app keydown handler (HS2-94T958)', () => {
    const root = {} as HTMLElement;
    wireAiConversation(root, bindings());
    expect(wireMessageComposers).toHaveBeenCalledWith(root);
    // Keydown handlers: the message-selection chords and composer history recall, never Enter-to-send.
    expect(registrations.filter((item) => item.event === 'keydown').map((item) => item.selector)).toEqual([
      '[data-action="pick-conversation-message"]',
      '[data-action="pick-conversation-message"]',
      '[name="conversation-draft"]',
    ]);
  });

  describe('composer draft coalescing (HS2-VX4PW6)', () => {
    const composer = (connection: string) => ({
      value: '',
      closest: () => ({ dataset: { selectionId: connection } }),
    });
    const type = (target: { value: string }, value: string) => {
      target.value = value;
      handler('input', '[name="conversation-draft"]')({} as Event, target as unknown as Element);
    };
    /** Bindings whose recorded drafts follow setDraft, like the app's conversationDrafts. */
    const recording = () => {
      const state = bindings(),
        drafts = new Map<string, string>(),
        order: string[] = [];
      state.setDraft.mockImplementation((value: string, connection?: string) => {
        drafts.set(connection ?? '', value);
        order.push(`draft ${connection}:${value}`);
      });
      return {
        state: { ...state, draftIsBlank: (connection?: string) => !(drafts.get(connection ?? '') ?? '').trim() },
        drafts,
        order,
      };
    };
    beforeEach(() => {
      vi.useFakeTimers();
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    it('publishes a key that blanks or fills the draft at once, the rest at the typing pause', () => {
      const { state, order } = recording();
      wireAiConversation({} as HTMLElement, state);
      const field = composer('chat-a');
      type(field, 'H');
      expect(order).toEqual(['draft chat-a:H']);
      for (const value of ['He', 'Hel', 'Hello']) type(field, value);
      expect(order).toHaveLength(1);
      vi.advanceTimersByTime(150);
      expect(order.at(-1)).toBe('draft chat-a:Hello');
      // Clearing the field disables Send at once; filling it again enables it at once.
      type(field, '  ');
      expect(order.at(-1)).toBe('draft chat-a:  ');
      type(field, ' x');
      expect(order.at(-1)).toBe('draft chat-a: x');
      expect(order).toHaveLength(4);
    });

    it('enables Send at once after a send cleared the field directly, and without the predicate', () => {
      const { state, drafts, order } = recording();
      wireAiConversation({} as HTMLElement, state);
      const field = composer('chat-a');
      type(field, 'first turn');
      // Send clears the recorded draft and the field itself, without an input event.
      drafts.set('chat-a', '');
      field.value = '';
      type(field, 'second turn');
      expect(order.at(-1)).toBe('draft chat-a:second turn');
      registrations.length = 0;
      const plain = bindings();
      wireAiConversation({} as HTMLElement, plain);
      type(field, 'every key');
      type(field, 'every key publishes');
      expect(plain.setDraft.mock.calls).toEqual([
        ['every key', 'chat-a'],
        ['every key publishes', 'chat-a'],
      ]);
    });

    it('lands a pending draft before send, history recall and focus loss, in its own conversation', () => {
      const { state, order } = recording();
      state.send.mockImplementation((connection) => order.push(`send ${connection}`));
      state.recallHistory.mockImplementation((_direction, value) => {
        order.push(`recall ${value}`);
        return undefined;
      });
      wireAiConversation({} as HTMLElement, state);
      const first = composer('chat-a'),
        second = composer('chat-b');
      type(first, 'a');
      type(first, 'ab');
      handler('submit', '[data-action="send-conversation-turn"]')(
        { preventDefault: vi.fn() } as unknown as Event,
        composer('chat-a') as unknown as Element,
      );
      type(first, 'abc');
      // Typing in another conversation lands the first one's pending text where it was typed.
      type(second, 'z');
      type(second, 'zy');
      handler('keydown', '[name="conversation-draft"]')(
        {
          key: 'ArrowUp',
          shiftKey: false,
          altKey: false,
          metaKey: false,
          ctrlKey: false,
          isComposing: false,
          preventDefault: vi.fn(),
        } as unknown as Event,
        { ...second, selectionStart: 0, selectionEnd: 0, disabled: false, readOnly: false } as unknown as Element,
      );
      type(second, 'zyx');
      handler('focusout', '[name="conversation-draft"]')({} as Event, second as unknown as Element);
      vi.advanceTimersByTime(500);
      expect(order).toEqual([
        'draft chat-a:a',
        'draft chat-a:ab',
        'send chat-a',
        'draft chat-a:abc',
        'draft chat-b:z',
        'draft chat-b:zy',
        'recall zy',
        'draft chat-b:zyx',
      ]);
    });
  });

  describe('composer conversation routing (HS2-TZ88ZS)', () => {
    const form = (connection: string | undefined) =>
      ({
        closest: () => (connection === undefined ? null : { dataset: { selectionId: connection } }),
      }) as unknown as Element;
    const submit = (target: Element) => {
      const preventDefault = vi.fn();
      handler('submit', '[data-action="send-conversation-turn"]')({ preventDefault } as unknown as Event, target);
      return preventDefault;
    };

    it('sends the conversation whose composer submitted, in any order of submits', () => {
      const state = bindings();
      wireAiConversation({} as HTMLElement, state);
      // The dialog chat sends, then the drawer chat, then the dialog chat again: each keeps its own.
      expect(submit(form('project-chat'))).toHaveBeenCalledOnce();
      submit(form('drawer-chat'));
      submit(form('drawer-chat'));
      submit(form('project-chat'));
      expect(state.send.mock.calls).toEqual([['project-chat'], ['drawer-chat'], ['drawer-chat'], ['project-chat']]);
    });

    it('leaves the choice to the active conversation when the composer names none', () => {
      const state = bindings();
      wireAiConversation({} as HTMLElement, state);
      submit(form(undefined));
      submit(form(''));
      expect(state.send.mock.calls).toEqual([[undefined], [undefined]]);
    });
  });

  describe('composer history recall (HS2-AJQKK0)', () => {
    const field = (value: string, caret = value.length, overrides: Partial<HTMLTextAreaElement> = {}) => {
        const element = {
          value,
          selectionStart: caret,
          selectionEnd: caret,
          disabled: false,
          readOnly: false,
          closest: () => ({ dataset: { selectionId: 'chat-a' } }),
          setSelectionRange: vi.fn((start: number, end: number) => {
            element.selectionStart = start;
            element.selectionEnd = end;
          }),
          ...overrides,
        };
        return element;
      },
      key = (keyName: string, modifiers: Partial<KeyboardEvent> = {}) =>
        ({
          key: keyName,
          shiftKey: false,
          altKey: false,
          metaKey: false,
          ctrlKey: false,
          isComposing: false,
          preventDefault: vi.fn(),
          ...modifiers,
        }) as unknown as KeyboardEvent;
    const keydown = () => handler('keydown', '[name="conversation-draft"]');

    it('replaces the field with the recalled message, moves the caret to its end, and cancels the key', () => {
      const state = bindings();
      state.recallHistory.mockReturnValue('earlier\nmessage');
      wireAiConversation({} as HTMLElement, state);
      const preventDefault = vi.fn(),
        target = field('draft', 0),
        event = key('ArrowUp', { preventDefault });
      keydown()(event, target as unknown as Element);
      expect(state.recallHistory).toHaveBeenCalledWith('previous', 'draft', 'chat-a');
      expect(target.value).toBe('earlier\nmessage');
      expect(target.setSelectionRange).toHaveBeenCalledWith(15, 15);
      expect(preventDefault).toHaveBeenCalled();
    });

    it('keeps the default caret move when there is nothing to recall', () => {
      const state = bindings();
      state.recallHistory.mockReturnValue(undefined);
      wireAiConversation({} as HTMLElement, state);
      const preventDefault = vi.fn(),
        target = field(''),
        event = key('ArrowDown', { preventDefault });
      keydown()(event, target as unknown as Element);
      expect(state.recallHistory).toHaveBeenCalledWith('next', '', 'chat-a');
      expect(preventDefault).not.toHaveBeenCalled();
      expect(target.value).toBe('');
    });

    it('never recalls from a middle line, a selection, a modifier chord, IME, or a disabled field', () => {
      const state = bindings();
      wireAiConversation({} as HTMLElement, state);
      keydown()(key('ArrowUp'), field('one\ntwo', 5) as unknown as Element);
      keydown()(key('ArrowDown'), field('one\ntwo', 1) as unknown as Element);
      keydown()(key('ArrowUp'), field('text', 0, { selectionEnd: 2 }) as unknown as Element);
      keydown()(key('ArrowUp', { shiftKey: true }), field('') as unknown as Element);
      keydown()(key('ArrowUp', { isComposing: true }), field('') as unknown as Element);
      keydown()(key('ArrowUp'), field('', 0, { disabled: true }) as unknown as Element);
      keydown()(key('Enter'), field('') as unknown as Element);
      expect(state.recallHistory).not.toHaveBeenCalled();
    });
  });

  const message = {
      dataset: { messageId: 'm1' },
      closest: () => ({ dataset: { selectionId: 'c1' } }),
    } as unknown as Element,
    mouse = (modifiers: Partial<MouseEvent>, control: object | null = null) =>
      ({
        metaKey: false,
        ctrlKey: false,
        shiftKey: false,
        ...modifiers,
        target: { closest: () => control },
        preventDefault: vi.fn(),
      }) as unknown as MouseEvent;
  const plain = { toggle: false, extend: false };

  it('picks a message with normalized modifiers unless the click landed on a nested control (HS2-WV88W3)', () => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0)' });
    const state = bindings();
    wireAiConversation({} as HTMLElement, state);
    const pick = handler('click', '[data-action="pick-conversation-message"]');
    pick(mouse({}, {}), message);
    pick(mouse({}), message);
    pick(mouse({ metaKey: true }), message);
    // Ctrl-click is the context menu on macOS, never the toggle.
    pick(mouse({ ctrlKey: true }), message);
    pick(mouse({ shiftKey: true }), message);
    pick(mouse({ shiftKey: true, metaKey: true }), message);
    expect(state.pickMessage.mock.calls).toEqual([
      ['c1', 'm1', plain],
      ['c1', 'm1', { toggle: true, extend: false }],
      ['c1', 'm1', plain],
      ['c1', 'm1', { toggle: false, extend: true }],
      ['c1', 'm1', { toggle: true, extend: true }],
    ]);
  });

  it('uses Ctrl as the toggle off Apple platforms and lets modified clicks pick over a text selection', () => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' });
    vi.stubGlobal('window', { getSelection: () => ({ toString: () => 'dragged text' }) });
    const state = bindings();
    wireAiConversation({} as HTMLElement, state);
    const pick = handler('click', '[data-action="pick-conversation-message"]');
    // A plain click that ends a text drag is reading, not picking.
    pick(mouse({}), message);
    pick(mouse({ metaKey: true }), message);
    pick(mouse({ ctrlKey: true }), message);
    expect(state.pickMessage.mock.calls).toEqual([['c1', 'm1', { toggle: true, extend: false }]]);
    // Modified presses do not start or extend a text selection; plain presses and nested controls do.
    const press = handler('mousedown', '[data-action="pick-conversation-message"]'),
      events = [mouse({ shiftKey: true }), mouse({ ctrlKey: true }), mouse({}), mouse({ shiftKey: true }, {})];
    for (const event of events) press(event, message);
    expect(events.map((event) => (event.preventDefault as ReturnType<typeof vi.fn>).mock.calls.length)).toEqual([
      1, 1, 0, 0,
    ]);
  });

  it('handles Shift and Cmd/Ctrl with Enter or Space on the focused message before Kerf (KF-45RNDS)', () => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0)' });
    const state = bindings();
    wireAiConversation({} as HTMLElement, state);
    const keydown = handler('keydown', '[data-action="pick-conversation-message"]'),
      key = (init: Partial<KeyboardEvent>, target: unknown = message) => {
        const event = {
          key: 'Enter',
          metaKey: false,
          ctrlKey: false,
          shiftKey: false,
          altKey: false,
          repeat: false,
          target,
          preventDefault: vi.fn(),
          ...init,
        } as unknown as KeyboardEvent;
        keydown(event, message);
        return (event.preventDefault as ReturnType<typeof vi.fn>).mock.calls.length;
      };
    // Plain Enter/Space stay with Kerf's own activation (a modifier-free click).
    expect(key({})).toBe(0);
    expect(key({ key: ' ' })).toBe(0);
    expect(key({ key: 'Enter', shiftKey: true })).toBe(1);
    expect(key({ key: ' ', metaKey: true })).toBe(1);
    // Auto-repeat is swallowed without re-picking; other keys, Alt chords, and nested targets pass.
    expect(key({ key: ' ', metaKey: true, repeat: true })).toBe(1);
    expect(key({ key: 'a', shiftKey: true })).toBe(0);
    expect(key({ key: 'Enter', shiftKey: true, altKey: true })).toBe(0);
    expect(key({ key: 'Enter', shiftKey: true }, {})).toBe(0);
    expect(state.pickMessage.mock.calls).toEqual([
      ['c1', 'm1', { toggle: false, extend: true }],
      ['c1', 'm1', { toggle: true, extend: false }],
    ]);
  });

  it('toggles an activity group from its body or header button but not from nested controls (HS2-Y3SGH3)', () => {
    expandedActivityGroups.value = new Set();
    wireAiConversation({} as HTMLElement, bindings());
    const toggle = handler('click', '[data-action="toggle-conversation-activity"]'),
      group = {
        dataset: { activityGroup: 'a1' },
        closest: () => ({ dataset: { selectionId: 'c1' } }),
      } as unknown as Element,
      clickOn = (control: { matches: (selector: string) => boolean } | null) =>
        toggle({ target: { closest: () => control } } as unknown as Event, group);
    // Plain body click expands; the header toggle button collapses again.
    clickOn(null);
    expect(activityGroupExpanded('c1', 'a1')).toBe(true);
    clickOn({ matches: (selector) => selector === '[data-action="toggle-conversation-activity"]' });
    expect(activityGroupExpanded('c1', 'a1')).toBe(false);
    // A feedback button or link inside the group does not toggle it.
    clickOn({ matches: () => false });
    expect(activityGroupExpanded('c1', 'a1')).toBe(false);
    // Neither does finishing a text selection inside the group.
    vi.stubGlobal('window', { getSelection: () => ({ toString: () => 'WebFetch' }) });
    clickOn(null);
    expect(activityGroupExpanded('c1', 'a1')).toBe(false);
    expandedActivityGroups.value = new Set();
  });

  it('routes the provider, model, and effort menus with their values', () => {
    const state = bindings();
    wireAiConversation({} as HTMLElement, state);
    const item = (value: string) => ({ dataset: { value } }) as unknown as Element;
    handler('click', '[data-action="select-conversation-provider"]')(new Event('click'), item('codex'));
    handler('click', '[data-action="select-conversation-model"]')(new Event('click'), item('gpt-5.6'));
    handler('click', '[data-action="select-conversation-effort"]')(new Event('click'), item('high'));
    expect(state.selectProvider).toHaveBeenCalledWith('codex');
    expect(state.selectModel).toHaveBeenCalledWith('gpt-5.6');
    expect(state.selectEffort).toHaveBeenCalledWith('high');
  });

  it('routes Continue with the next provider to its chat and provider (HS2-NAR3Y0)', () => {
    const state = bindings();
    wireAiConversation({} as HTMLElement, state);
    const button = (dataset: Record<string, string>) => ({ dataset }) as unknown as Element;
    const click = handler('click', '[data-action="continue-conversation-elsewhere"]');
    click(new Event('click'), button({ connectionId: 'c1', continueTool: 'claude' }));
    expect(state.continueElsewhere).toHaveBeenCalledWith('c1', 'claude');
    // A button missing either value does nothing.
    click(new Event('click'), button({ connectionId: 'c1' }));
    click(new Event('click'), button({ continueTool: 'claude' }));
    expect(state.continueElsewhere).toHaveBeenCalledTimes(1);
  });
});
