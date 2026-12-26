import { describe, expect, it, vi } from 'vitest';

import type { MilestoneSummary } from '../api';
import { MilestoneSettings } from '../components/milestone-settings';
import { workFocusView } from '../features/milestone-work-focus';
import { SELECTABLE_SETTINGS_PAGES, settingsPageSelection } from '../settings-selection-state';
import { MILESTONE_SETTINGS_PAGE, openMilestoneCardMenu, wireMilestoneSettings } from './milestone-settings';

/** The real popup-menu opener, observed so a test can count how often a card menu opens (HS2-XT3BA1). */
const opened = vi.hoisted(() => [] as { x: number; y: number }[]);
vi.mock('@kerfjs/ui/popup-menu', async (original) => {
  const actual = await original<typeof import('@kerfjs/ui/popup-menu')>();
  return {
    ...actual,
    openPopupMenuAt: (...args: Parameters<typeof actual.openPopupMenuAt>) => {
      opened.push({ x: args[1], y: args[2] });
      actual.openPopupMenuAt(...args);
    },
  };
});

function summary(id: string, title: string): MilestoneSummary {
  return {
    id,
    title,
    state: 'open',
    named: true,
    duplicate: false,
    rollup: {
      progress: {
        members: 0,
        not_started: 0,
        started: 0,
        awaiting_ci: 0,
        finished: 0,
        completed: 0,
        verified: 0,
        dropped: 0,
        unavailable: [],
      },
      health: 'on_track',
      overdue: false,
      risk: [],
      clarity: [],
      open_members: [],
    },
  };
}

/** The real Settings cards, wired as the runtime wires them (HS2-0QGM8S). */
function mount(projectKey = 'demo') {
  const root = document.createElement('div');
  root.innerHTML = String(
    MilestoneSettings({
      projectKey: 'demo',
      listing: {
        milestones: [
          { id: 'beta', title: 'Public Beta' },
          { id: 'docs', title: 'Documentation Refresh' },
        ],
        pinned_ids: ['beta'],
      },
      summaries: [summary('beta', 'Public Beta'), summary('docs', 'Documentation Refresh')],
    }),
  );
  document.body.replaceChildren(root);
  const bindings = {
    projectKey: () => projectKey,
    pin: vi.fn<(id: string, pinned: boolean) => void>(),
    move: vi.fn(),
    retry: vi.fn(),
    select: vi.fn<(id: string) => void>(),
    edit: vi.fn<(id: string) => void>(),
  };
  const dispose = wireMilestoneSettings(root, bindings);
  const card = (id: string) => root.querySelector<HTMLElement>(`[data-settings-card-id="${id}"]`)!;
  const pin = (title: string) => root.querySelector<HTMLElement>(`[aria-label="Pin ${title}"]`)!;
  return { root, bindings, dispose, card, pin };
}

describe('Settings › Milestones cards', () => {
  it('HS2-0QGM8S selects a clicked card, again after selecting another, but not from its pin toggle', () => {
    const { bindings, dispose, card, pin } = mount();
    card('docs').click();
    card('beta').click();
    pin('Documentation Refresh').click();
    expect(bindings.select.mock.calls).toEqual([['docs'], ['beta']]);
    // HS2-YJSB09: the toggle asks for the opposite of the saved pin.
    expect(bindings.pin.mock.calls).toEqual([['docs', true]]);
    pin('Public Beta').click();
    expect(bindings.pin.mock.calls.at(-1)).toEqual(['beta', false]);
    dispose();
    card('docs').click();
    expect(bindings.select).toHaveBeenCalledTimes(2);
  });

  it('HS2-FVA59D edits a double-clicked card, never from a double-clicked pin toggle', () => {
    const { bindings, card, pin, dispose } = mount();
    card('beta').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    pin('Documentation Refresh').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(bindings.edit.mock.calls).toEqual([['beta']]);
    dispose();
  });

  it('HS2-G39B4Y routes a card secondary click to its own menu and menu moves to the order', () => {
    const { root, bindings, card, dispose } = mount();
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 40 });
    card('docs').dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    root
      .querySelector<HTMLElement>(
        '[data-milestone-order-menu="beta"] [data-action="move-milestone-order"][data-milestone-order-placement="after"]',
      )
      ?.click();
    expect(bindings.move).toHaveBeenCalledWith({ milestone_id: 'beta', target_id: 'docs', placement: 'after' });
    dispose();
  });

  it('HS2-V89JFR makes cards draggable and moves the focused card from its first Alt+Shift+Arrow', () => {
    const { bindings, dispose, card } = mount();
    expect(card('beta').getAttribute('draggable')).toBe('true');
    card('beta').focus();
    card('beta').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', altKey: true, shiftKey: true, bubbles: true }),
    );
    expect(bindings.move.mock.calls).toEqual([[{ milestone_id: 'beta', target_id: 'docs', placement: 'after' }]]);
    dispose();
    card('docs').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowUp', altKey: true, shiftKey: true, bubbles: true }),
    );
    expect(bindings.move).toHaveBeenCalledTimes(1);
  });

  it('HS2-V89JFR ignores reorders in a panel another project rendered', () => {
    const { bindings, dispose, card } = mount('other');
    card('beta').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', altKey: true, shiftKey: true, bubbles: true }),
    );
    expect(bindings.move).not.toHaveBeenCalled();
    dispose();
  });

  it('HS2-0QGM8S ignores cards another project rendered', () => {
    const { bindings, card, dispose } = mount('other');
    card('beta').click();
    card('beta').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(bindings.select).not.toHaveBeenCalled();
    expect(bindings.edit).not.toHaveBeenCalled();
    dispose();
  });
});

describe('Settings › Milestones toolbar "…"', () => {
  it('HS2-S0AC2V names the page by its one selected milestone, counted from the store that owns it', () => {
    expect(SELECTABLE_SETTINGS_PAGES[MILESTONE_SETTINGS_PAGE]).toBe('Milestone');
    expect(settingsPageSelection('demo', MILESTONE_SETTINGS_PAGE)).toEqual({ noun: 'Milestone', count: 0 });
    expect(settingsPageSelection('demo', MILESTONE_SETTINGS_PAGE, { ids: ['docs'] })).toEqual({
      noun: 'Milestone',
      count: 1,
    });
    expect(settingsPageSelection('demo', 'general', { ids: ['docs'] })).toBeUndefined();
  });

  it('HS2-S0AC2V opens the selected card menu at the toolbar button, only in the panel of its project', () => {
    const { root, bindings, dispose } = mount();
    const button = document.createElement('button');
    document.body.append(button);
    const at = { x: 120, y: 48, trigger: { element: button, placement: 'bottom-end' as const } };
    opened.length = 0;
    expect(openMilestoneCardMenu(root, 'other', 'docs', at)).toBe(false);
    expect(openMilestoneCardMenu(root, 'demo', 'missing', at)).toBe(false);
    expect(opened).toEqual([]);
    expect(openMilestoneCardMenu(root, 'demo', 'docs', at)).toBe(true);
    expect(opened).toEqual([{ x: 120, y: 48 }]);
    // The opened menu is the card's own, so its entries act on that milestone.
    root
      .querySelector<HTMLElement>(
        '[data-milestone-order-menu="docs"] [data-action="move-milestone-order"][data-milestone-order-placement="before"]',
      )
      ?.click();
    expect(bindings.move).toHaveBeenCalledWith({ milestone_id: 'docs', target_id: 'beta', placement: 'before' });
    dispose();
  });
});

describe('Settings › Milestones card keyboard menu', () => {
  it('HS2-G39B4Y opens the focused card menu from Shift+F10 or the context-menu key, not from other keys', () => {
    const { card, dispose } = mount();
    const press = (init: KeyboardEventInit) => {
      const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      card('beta').dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(press({ key: 'F10' })).toBe(false);
    expect(press({ key: 'F10', shiftKey: true })).toBe(true);
    expect(press({ key: 'ContextMenu' })).toBe(true);
    dispose();
  });

  it('HS2-XT3BA1 opens once when Chromium echoes the key as a contextmenu, and a later right-click opens again', () => {
    const { card, dispose } = mount();
    opened.length = 0;
    card('beta').focus();
    card('beta').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true }),
    );
    expect(opened).toHaveLength(1);
    // Chromium's own contextmenu for that key, reported at the card: it only blocks the browser menu.
    const echo = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 40 });
    card('beta').dispatchEvent(echo);
    expect(echo.defaultPrevented).toBe(true);
    expect(opened).toHaveLength(1);
    // The next pointer press ends the echo window: a right-click opens the menu at the pointer.
    card('beta').dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    card('beta').dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 50, clientY: 60 }),
    );
    expect(opened).toEqual([expect.anything(), { x: 50, y: 60 }]);
    // A key from inside a text field in the card stays the field's own.
    const field = document.createElement('input');
    card('beta').append(field);
    const typed = new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true });
    field.dispatchEvent(typed);
    expect(typed.defaultPrevented).toBe(false);
    dispose();
  });
});

it('HS2-6HP49D wires Select edits and explicit apply only to the project that rendered it', () => {
  const root = document.createElement('div');
  const beta = summary('0000000001', 'Beta'),
    future = summary('0000000002', 'Future');
  const focus = workFocusView(
    {
      confirmed: { ids: [beta.id], malformed: false, revision: JSON.stringify([beta.id]) },
      draft: { ids: [future.id], base: JSON.stringify([beta.id]) },
    },
    [beta, future],
  );
  root.innerHTML = String(MilestoneSettings({ projectKey: 'release', workFocus: focus }));
  document.body.replaceChildren(root);
  let project = 'release';
  const actions = { edit: vi.fn(), apply: vi.fn(), discard: vi.fn(), repair: vi.fn(), retry: vi.fn() };
  const dispose = wireMilestoneSettings(root, {
    projectKey: () => project,
    pin: vi.fn(),
    move: vi.fn(),
    retry: vi.fn(),
    workFocus: actions,
  });
  const control = root.querySelector<HTMLElement & { value: string[] }>('kui-select[name="milestone-work-focus"]')!;
  // The actual component renders its controlled value. JSDOM does not provide the
  // adopted style sheets needed by the registered Kerf control; the real browser
  // case covers its native value and change events.
  expect(control.querySelector('[role="combobox"]')?.textContent).toContain('Future');
  control.value = [beta.id, future.id];
  control.dispatchEvent(new Event('change', { bubbles: true }));
  expect(actions.edit).toHaveBeenLastCalledWith([beta.id, future.id]);
  expect(actions.apply).not.toHaveBeenCalled();
  root.querySelector<HTMLButtonElement>('[data-action="apply-milestone-work-focus"]')!.click();
  expect(actions.apply).toHaveBeenCalledTimes(1);
  project = 'other';
  control.value = [];
  control.dispatchEvent(new Event('change', { bubbles: true }));
  root.querySelector<HTMLButtonElement>('[data-action="discard-milestone-work-focus"]')!.click();
  expect(actions.edit).toHaveBeenCalledTimes(1);
  expect(actions.discard).not.toHaveBeenCalled();
  dispose();
});
