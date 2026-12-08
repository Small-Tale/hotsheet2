import { describe, expect, it, vi } from 'vitest';

import type { MilestoneSummary } from '../api';
import { MilestoneSettings } from '../components/milestone-settings';
import { wireMilestoneSettings } from './milestone-settings';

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
});
