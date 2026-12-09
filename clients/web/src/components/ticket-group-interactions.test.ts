import { afterEach, describe, expect, it, vi } from 'vitest';

import { wireTicketGroups } from './ticket-group-interactions';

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
const handler = (event: string, selector: string) =>
  registrations.find((item) => item.event === event && item.selector.includes(selector))!.handle;
const fake = (init: Record<string, unknown> = {}) =>
  ({ preventDefault: vi.fn(), stopPropagation: vi.fn(), ...init }) as unknown as Event;
/** The fake event's `preventDefault` spy. */
const prevented = (event: Event) => (event as unknown as { preventDefault: ReturnType<typeof vi.fn> }).preventDefault;

describe('wireTicketGroups (HS2-WZ3JGZ, HS2-TX17CM, HS2-8CDFKR)', () => {
  const bindings = {
    toggle: vi.fn(),
    openMenu: vi.fn(),
    selectAll: vi.fn(),
    selectFrame: vi.fn(),
    moveTo: vi.fn(),
    rename: vi.fn(),
    ungroup: vi.fn(),
    merge: vi.fn(),
    editName: vi.fn(),
    nameChangesValidity: vi.fn((name: string) => name === '' || name === 'Search'),
    submitName: vi.fn(),
    dismissDialog: vi.fn(),
  };
  vi.stubGlobal('window', { innerWidth: 1200, innerHeight: 800 });
  const listeners: ((event: Event) => void)[] = [],
    buttons: Element[] = [],
    root = {
      addEventListener: (_type: string, listener: (event: Event) => void) => listeners.push(listener),
      removeEventListener: vi.fn(),
      querySelectorAll: () => buttons,
    };
  const dispose = wireTicketGroups(root as unknown as HTMLElement, bindings);
  const groupElement = { dataset: { ticketGroup: 'Board', ticketGroupScope: 'started' } };
  const inside = (extra: Record<string, unknown> = {}) =>
    ({ dataset: {}, closest: () => groupElement, ...extra }) as unknown as Element;

  it('toggles the group a header belongs to, from the trigger or its container', () => {
    const toggle = handler('click', '[data-action="toggle-ticket-group"]');
    toggle(fake(), { dataset: { ticketGroup: 'Search' } } as unknown as Element);
    toggle(fake(), inside());
    toggle(fake(), { dataset: {}, closest: () => null } as unknown as Element);
    expect(bindings.toggle.mock.calls).toEqual([['Search'], ['Board']]);
  });

  it('opens the group menu at the pointer, or under the header for a keyboard request', () => {
    const contextmenu = handler('contextmenu', '[data-component="list-header"]'),
      rect = { left: 300, bottom: 140 },
      header = inside({ getBoundingClientRect: () => rect }),
      pointer = fake({ clientX: 420, clientY: 96 });
    contextmenu(pointer, header);
    expect(prevented(pointer)).toHaveBeenCalled();
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Board', 420, 96, 'started');
    contextmenu(fake({ clientX: 0, clientY: 0 }), header);
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Board', 316, 140, 'started');
    const outside = fake({ clientX: 1, clientY: 1 });
    contextmenu(outside, { dataset: {}, closest: () => null } as unknown as Element);
    expect(prevented(outside)).not.toHaveBeenCalled();
    expect(bindings.openMenu).toHaveBeenCalledTimes(2);
  });

  it('opens the group menu from Shift+F10 or the context-menu key below the focused header control (HS2-PR3HXJ)', () => {
    const keydown = registrations.find(
        (item) => item.event === 'keydown' && item.selector.includes('[data-component="list-header"]'),
      )!.handle,
      before = bindings.openMenu.mock.calls.length,
      toggleButton = { closest: () => null, getBoundingClientRect: () => ({ left: 24, right: 40, bottom: 132 }) },
      header = {
        dataset: {},
        closest: (selector: string) => (selector.includes('ticket-group') ? groupElement : null),
        contains: () => true,
      } as unknown as Element,
      key = fake({ key: 'F10', shiftKey: true, target: toggleButton });
    keydown(key, header);
    expect(prevented(key)).toHaveBeenCalled();
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Board', 24, 132, 'started', {
      element: toggleButton,
      placement: 'bottom-start',
    });
    // A header outside any group keeps the key's default.
    const stray = fake({ key: 'ContextMenu', target: toggleButton });
    keydown(stray, { dataset: {}, closest: () => null, contains: () => true } as unknown as Element);
    expect(prevented(stray)).not.toHaveBeenCalled();
    expect(bindings.openMenu).toHaveBeenCalledTimes(before + 1);
  });

  it('anchors the group menu to the header overflow button without toggling (HS2-HKXSB1, HS2-52JZA3)', () => {
    const overflow = handler('click', '[data-action="open-ticket-group-menu"]'),
      before = bindings.openMenu.mock.calls.length,
      toggles = bindings.toggle.mock.calls.length,
      click = fake(),
      button = (rect: Record<string, number>) =>
        ({
          dataset: { ticketGroup: 'Board' },
          closest: () => groupElement,
          getBoundingClientRect: () => rect,
        }) as unknown as Element;
    const top = button({ left: 868, right: 900, bottom: 120 });
    overflow(click, top);
    expect((click as unknown as { stopPropagation: ReturnType<typeof vi.fn> }).stopPropagation).toHaveBeenCalled();
    // Kerf anchors the menu to the button's box, trailing edges aligned; the button's bottom-right
    // corner is only the fallback point.
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Board', 900, 120, 'started', {
      element: top,
      placement: 'bottom-end',
    });
    // Near the bottom the app estimates no menu size: Kerf flips the menu above the button itself.
    const bottom = button({ left: 68, right: 100, bottom: 790 });
    overflow(fake(), bottom);
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Board', 100, 790, 'started', {
      element: bottom,
      placement: 'bottom-end',
    });
    overflow(fake(), { dataset: {}, closest: () => null } as unknown as Element);
    expect(bindings.openMenu.mock.calls.length - before).toBe(2);
    expect(bindings.toggle.mock.calls.length).toBe(toggles);
  });

  it('returns focus to the overflow button that opened the menu when it closes (HS2-HKXSB1)', () => {
    const body = { id: 'body' },
      doc = { body, activeElement: body as unknown },
      focus = vi.fn(),
      button = {
        dataset: { ticketGroup: 'Board' },
        closest: () => groupElement,
        getBoundingClientRect: () => ({ right: 900, bottom: 120 }),
        focus,
      } as unknown as Element,
      other = { dataset: { ticketGroup: 'Search' }, closest: () => null, focus: vi.fn() } as unknown as Element;
    vi.stubGlobal('document', doc);
    vi.stubGlobal('requestAnimationFrame', (run: () => void) => {
      run();
    });
    buttons.splice(0, buttons.length, other, button);
    // Kerf's public `closedPopupMenuRoot` checks `instanceof Element` and asks the root for its own
    // top-level panel (HS2-HJNN9T).
    class FakeElement {
      readonly fake = true;
    }
    vi.stubGlobal('Element', FakeElement);
    const menu = {
        matches: (selector: string) => selector === '[data-ticket-group-menu="true"]',
        contains: () => false,
      },
      panel: FakeElement & { matches: () => boolean; parentElement?: object } = Object.assign(new FakeElement(), {
        matches: () => true,
      });
    panel.parentElement = Object.assign(new FakeElement(), menu, {
      matches: (s: string) => s === '.kui-popup-menu' || menu.matches(s),
      querySelector: () => panel,
    });
    const closed = (target: unknown = panel) => ({ type: 'toggle', newState: 'closed', target }) as unknown as Event,
      overflow = handler('click', '[data-action="open-ticket-group-menu"]'),
      close = (event: Event) => {
        for (const listener of listeners) listener(event);
      };
    // Settle the opening an earlier test left; then a group menu closing with no overflow opening,
    // or another popup closing, does nothing.
    close(closed());
    focus.mockClear();
    close(closed());
    close(closed({ matches: () => false, parentElement: null }));
    expect(focus).not.toHaveBeenCalled();
    overflow(fake(), button);
    close(closed());
    expect(focus).toHaveBeenCalledTimes(1);
    expect((other as unknown as { focus: ReturnType<typeof vi.fn> }).focus).not.toHaveBeenCalled();
    // Only once per opening.
    close(closed());
    expect(focus).toHaveBeenCalledTimes(1);
    // A command that moved focus elsewhere, such as the rename dialog, keeps it.
    overflow(fake(), button);
    doc.activeElement = { id: 'dialog-field' };
    close(closed());
    expect(focus).toHaveBeenCalledTimes(1);
    // A menu opened from the context menu leaves focus where the browser puts it.
    doc.activeElement = body;
    overflow(fake(), button);
    handler('contextmenu', '[data-component="list-header"]')(
      fake({ clientX: 5, clientY: 5 }),
      inside({ getBoundingClientRect: () => ({ left: 0, bottom: 0 }) }),
    );
    close(closed());
    expect(focus).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
    vi.stubGlobal('window', { innerWidth: 1200, innerHeight: 800 });
  });

  it('removes its focus listener when disposed', () => {
    dispose();
    expect(root.removeEventListener).toHaveBeenCalledWith('toggle', expect.any(Function), true);
  });

  it('routes the menu’s rename and ungroup items with their group', () => {
    const item = (ticketGroup?: string) => ({ dataset: { ticketGroup } }) as unknown as Element;
    handler('click', '[data-action="rename-ticket-group"]')(fake(), item('Board'));
    handler('click', '[data-action="ungroup-ticket-group"]')(fake(), item('Search'));
    handler('click', '[data-action="rename-ticket-group"]')(fake(), item());
    handler('click', '[data-action="ungroup-ticket-group"]')(fake(), item());
    expect(bindings.rename.mock.calls).toEqual([['Board']]);
    expect(bindings.ungroup.mock.calls).toEqual([['Search']]);
  });

  it('routes Select All in Group with its group and scope (HS2-EYEGDQ)', () => {
    const item = (dataset: Record<string, string>) => ({ dataset }) as unknown as Element,
      select = handler('click', '[data-action="select-ticket-group"]');
    select(fake(), item({ ticketGroup: 'Board', ticketGroupScope: 'started' }));
    select(fake(), item({ ticketGroup: 'Search' }));
    select(fake(), item({ ticketGroupScope: 'list' }));
    expect(bindings.selectAll.mock.calls).toEqual([
      ['Board', 'started'],
      ['Search', 'list'],
    ]);
  });

  it('opens the menu for the list when the header sits outside a scoped container', () => {
    const contextmenu = handler('contextmenu', '[data-component="list-header"]'),
      header = {
        dataset: { ticketGroup: 'Loose' },
        closest: () => null,
        getBoundingClientRect: () => ({ left: 0, bottom: 0 }),
      } as unknown as Element;
    contextmenu(fake({ clientX: 10, clientY: 20 }), header);
    expect(bindings.openMenu).toHaveBeenLastCalledWith('Loose', 10, 20, 'list');
  });

  it('selects the group from its frame with the click modifiers, never from a row or control (HS2-3GHMPB)', () => {
    const frameClick = registrations.find(
      (item) => item.event === 'click' && item.selector === '[data-component="ticket-group"]',
    )!.handle;
    const frame = {
      dataset: { ticketGroup: '7K3M9P2QXA', ticketGroupScope: 'started' },
      closest: (selector: string) => (selector.includes('orchestration') ? null : frame),
      contains: () => true,
    } as unknown as HTMLElement;
    const pressed = (excluded: unknown) => ({
      closest: (selector: string) => (selector.includes('button') ? excluded : frame),
    });
    const click = (init: Record<string, unknown>) =>
      fake({ button: 0, shiftKey: false, metaKey: false, ctrlKey: false, ...init });
    frameClick(click({ target: pressed(null) }), frame);
    frameClick(click({ target: pressed(null), metaKey: true }), frame);
    frameClick(click({ target: pressed(null), ctrlKey: true }), frame);
    frameClick(click({ target: pressed(null), shiftKey: true }), frame);
    // A row, a header control, or a secondary button press is not a frame selection.
    frameClick(click({ target: pressed({}) }), frame);
    frameClick(click({ target: pressed(null), button: 2 }), frame);
    expect(bindings.selectFrame.mock.calls.map((call) => [call[0], call[1], call[3]])).toEqual([
      ['7K3M9P2QXA', 'started', { range: false, toggle: false }],
      ['7K3M9P2QXA', 'started', { range: false, toggle: true }],
      ['7K3M9P2QXA', 'started', { range: false, toggle: true }],
      ['7K3M9P2QXA', 'started', { range: true, toggle: false }],
    ]);
  });

  it('routes Move Group to with the group, its column and the status (HS2-4AYKJK)', () => {
    const move = handler('click', '[data-action="move-ticket-group"]');
    move(fake(), {
      dataset: { ticketGroup: 'G1', ticketGroupScope: 'started', ticketMoveStatus: 'completed' },
    } as unknown as Element);
    move(fake(), { dataset: { ticketGroup: 'G1', ticketGroupScope: 'started' } } as unknown as Element);
    expect(bindings.moveTo.mock.calls).toEqual([['G1', 'started', 'completed']]);
  });

  it('routes Merge Duplicate Groups with the group id (HS2-9KZSD4)', () => {
    const item = (ticketGroup?: string) => ({ dataset: { ticketGroup } }) as unknown as Element;
    handler('click', '[data-action="merge-ticket-groups"]')(fake(), item('7K3M9P2QXA'));
    handler('click', '[data-action="merge-ticket-groups"]')(fake(), item());
    expect(bindings.merge.mock.calls).toEqual([['7K3M9P2QXA']]);
  });

  describe('the name field coalesces app writes (HS2-VX4PW6)', () => {
    const input = (value: string) => {
      handler('input', '[name="ticket-group-name"]')(fake(), { value } as unknown as Element);
    };
    afterEach(() => {
      vi.useRealTimers();
    });

    it('publishes the latest name once typing pauses, not per keystroke', () => {
      vi.useFakeTimers();
      bindings.editName.mockClear();
      for (const value of ['B', 'Bo', 'Boa', 'Boar']) input(value);
      vi.advanceTimersByTime(149);
      expect(bindings.editName).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(bindings.editName.mock.calls).toEqual([['Boar']]);
    });

    it('publishes a key that changes validity at once, with any typing before it', () => {
      vi.useFakeTimers();
      bindings.editName.mockClear();
      input('Sea');
      // A duplicate name disables Create Group right away; so does clearing the field.
      input('Search');
      expect(bindings.editName.mock.calls).toEqual([['Search']]);
      input('');
      expect(bindings.editName.mock.calls).toEqual([['Search'], ['']]);
      vi.advanceTimersByTime(500);
      expect(bindings.editName).toHaveBeenCalledTimes(2);
    });

    it('lands a pending name before submit, and drops it on cancel or close', () => {
      vi.useFakeTimers();
      bindings.editName.mockClear();
      const order: string[] = [];
      bindings.editName.mockImplementationOnce((name: string) => order.push(`edit ${name}`));
      bindings.submitName.mockImplementationOnce((name: string) => order.push(`submit ${name}`));
      input('Board polish');
      handler('submit', '[data-action="submit-ticket-group-name"]')(fake(), {
        querySelector: () => ({ value: 'Board polish' }),
      } as unknown as Element);
      expect(order).toEqual(['edit Board polish', 'submit Board polish']);
      input('Discarded');
      handler('click', '[data-action="cancel-ticket-group-name"]')(fake(), {} as Element);
      input('Closed');
      const dialog = {} as Element;
      handler('kui-request-close', '[data-dialog-component="ticket-group-dialog"]')(fake({ target: dialog }), dialog);
      vi.advanceTimersByTime(500);
      expect(bindings.editName.mock.calls).toEqual([['Board polish']]);
      bindings.submitName.mockClear();
      bindings.dismissDialog.mockClear();
    });
  });

  it('reports typed names, submits the field’s live value, and dismisses', () => {
    handler('input', '[name="ticket-group-name"]')(fake(), { value: 'Boa' } as unknown as Element);
    handler('focusout', '[name="ticket-group-name"]')(fake(), {} as Element);
    expect(bindings.editName).toHaveBeenCalledWith('Boa');
    const submit = fake();
    handler('submit', '[data-action="submit-ticket-group-name"]')(submit, {
      querySelector: () => ({ value: 'Board polish' }),
    } as unknown as Element);
    expect(prevented(submit)).toHaveBeenCalled();
    handler('submit', '[data-action="submit-ticket-group-name"]')(fake(), {
      querySelector: () => null,
    } as unknown as Element);
    expect(bindings.submitName.mock.calls).toEqual([['Board polish'], ['']]);
    handler('click', '[data-action="cancel-ticket-group-name"]')(fake(), {} as Element);
    const dialog = {} as Element;
    handler('kui-request-close', '[data-dialog-component="ticket-group-dialog"]')(fake({ target: dialog }), dialog);
    // A nested element's close request is not the dialog's own.
    handler('kui-request-close', '[data-dialog-component="ticket-group-dialog"]')(fake({ target: {} }), dialog);
    expect(bindings.dismissDialog).toHaveBeenCalledTimes(2);
  });
});
