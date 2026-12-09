import { describe, expect, it, vi } from 'vitest';

import type { MilestoneMember } from '../api';
import type { MenuTrigger } from '../context-menu-position';
import { createMilestoneWorkspace } from '../features/milestone-workspace';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { signalCardMember, wireMilestones } from './milestones';

/** An inspector signal row as `milestone-inspector.tsx` renders it, inside the delegated root. */
function inspectorRow(member: MilestoneMember) {
  const root = document.createElement('div'),
    row = document.createElement('button');
  row.setAttribute('data-action', MILESTONE_ACTIONS.openTicket.value);
  row.dataset.ticketQualifiedId = `${member.connection_id}:${member.id}`;
  row.dataset.ticketConnectionId = member.connection_id;
  row.dataset.ticketId = member.id;
  row.dataset.milestoneTicketSlug = member.slug;
  row.dataset.milestoneTicketTitle = member.title;
  row.innerHTML = '<span>label</span>';
  root.append(row);
  document.body.replaceChildren(root);
  return { root, row };
}

describe('milestone inspector ticket activation (HS2-Q4BW16)', () => {
  it('hands the row’s source-qualified member to openTicket, again after another activation', () => {
    const openTicket = vi.fn<(member: MilestoneMember, trigger: HTMLElement) => void>();
    const first = { connection_id: 'git', id: '01A', slug: 'HS-1', title: 'Publish the notes' };
    const { root, row } = inspectorRow(first);
    const dispose = wireMilestones(root, {
      workspace: createMilestoneWorkspace({
        project: () => undefined,
        client: () => undefined,
        listing: () => undefined,
        refresh: () => undefined,
      } as never),
      showTickets: () => undefined,
      openTicket,
    });
    row.querySelector('span')!.click();
    row.click();
    expect(openTicket).toHaveBeenCalledTimes(2);
    expect(openTicket).toHaveBeenNthCalledWith(1, first, row);
    dispose();
    row.click();
    expect(openTicket).toHaveBeenCalledTimes(2);
  });

  it('ignores a row without a source-qualified identity', () => {
    const openTicket = vi.fn();
    const { root, row } = inspectorRow({ connection_id: '', id: '01A', slug: 'HS-1', title: 'T' });
    const dispose = wireMilestones(root, {
      workspace: createMilestoneWorkspace({} as never),
      showTickets: () => undefined,
      openTicket,
    });
    row.click();
    expect(openTicket).not.toHaveBeenCalled();
    dispose();
  });
});

/** A shared ticket card in the inspector's signal list, as `TicketRow` renders its option root. */
function signalCard(qualified: string, slug: string, label: string) {
  const root = document.createElement('div'),
    list = document.createElement('div'),
    card = document.createElement('div');
  list.setAttribute('data-milestone-signals', 'true');
  card.setAttribute('data-action', TICKET_SELECTION_ACTIONS.selectTicketRow.value);
  card.setAttribute('aria-label', label);
  card.tabIndex = 0;
  card.dataset.ticketQualifiedId = qualified;
  card.dataset.ticketSlug = slug;
  card.innerHTML = '<span>title</span>';
  list.append(card);
  root.append(list);
  document.body.replaceChildren(root);
  return { root, list, card };
}

function wire(root: HTMLElement, openTicket: (member: MilestoneMember, trigger: HTMLElement) => void) {
  return wireMilestones(root, {
    workspace: createMilestoneWorkspace({} as never),
    showTickets: () => undefined,
    openTicket,
  });
}

describe('milestone inspector shared ticket cards (HS2-TB9YAR)', () => {
  it('reads the member from the card’s own identity, splitting a connection id that has colons', () => {
    const { card } = signalCard('github:7:01A', 'HS-1', 'HS-1: Publish: the notes');
    expect(signalCardMember(card)).toEqual({
      connection_id: 'github:7',
      id: '01A',
      slug: 'HS-1',
      title: 'Publish: the notes',
    });
    card.setAttribute('aria-label', 'unexpected');
    expect(signalCardMember(card)?.title).toBe('HS-1');
    card.dataset.ticketQualifiedId = 'no-separator';
    expect(signalCardMember(card)).toBeUndefined();
  });

  it('opens a card by click, Enter and Space, and ignores other keys and cards outside the inspector', () => {
    const openTicket = vi.fn<(member: MilestoneMember, trigger: HTMLElement) => void>();
    const { root, list, card } = signalCard('git:01A', 'HS-1', 'HS-1: Publish the notes');
    const dispose = wire(root, openTicket);
    const member = { connection_id: 'git', id: '01A', slug: 'HS-1', title: 'Publish the notes' };
    card.querySelector('span')!.click();
    for (const key of ['Enter', ' ', 'a', 'ArrowDown']) {
      const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
      card.dispatchEvent(event);
      expect(event.defaultPrevented, key).toBe(key === 'Enter' || key === ' ');
    }
    expect(openTicket).toHaveBeenCalledTimes(3);
    expect(openTicket).toHaveBeenNthCalledWith(1, member, card);
    // A workspace ticket row outside the signal list is not the inspector's to open.
    list.removeAttribute('data-milestone-signals');
    card.click();
    expect(openTicket).toHaveBeenCalledTimes(3);
    dispose();
  });
});

describe('milestone inspector card context menu (HS2-9WXBGF)', () => {
  function wireMenu(root: HTMLElement) {
    const openTicketMenu = vi.fn<(member: MilestoneMember, x: number, y: number, trigger?: MenuTrigger) => void>();
    const dispose = wireMilestones(root, {
      workspace: createMilestoneWorkspace({} as never),
      showTickets: () => undefined,
      openTicket: () => undefined,
      openTicketMenu,
    });
    return { openTicketMenu, dispose };
  }
  const member = { connection_id: 'git', id: '01A', slug: 'HS-1', title: 'Publish the notes' };

  it('opens the ticket menu for the card’s own ticket at the pointer, again after another', () => {
    const { root, card } = signalCard('git:01A', 'HS-1', 'HS-1: Publish the notes');
    const { openTicketMenu, dispose } = wireMenu(root);
    for (const [x, y] of [
      [120, 340],
      [40, 60],
    ]) {
      const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: x, clientY: y });
      card.querySelector('span')!.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
      expect(openTicketMenu).toHaveBeenLastCalledWith(member, x, y);
    }
    expect(openTicketMenu).toHaveBeenCalledTimes(2);
    dispose();
  });

  it('opens a keyboard-invoked menu at the card, since it has no pointer position', () => {
    const { root, card } = signalCard('git:01A', 'HS-1', 'HS-1: Publish the notes');
    card.getBoundingClientRect = () => ({ left: 200, top: 300, height: 72 }) as DOMRect;
    const { openTicketMenu, dispose } = wireMenu(root);
    card.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect(openTicketMenu).toHaveBeenCalledWith(member, 216, 332);
    dispose();
  });

  it('opens from Shift+F10 or the context-menu key at the card, once, in WebKit and Chromium (HS2-PR3HXJ)', () => {
    const { root, card } = signalCard('git:01A', 'HS-1', 'HS-1: Publish the notes');
    card.getBoundingClientRect = () => ({ left: 200, top: 300, right: 520, bottom: 372, height: 72 }) as DOMRect;
    const { openTicketMenu, dispose } = wireMenu(root);
    for (const init of [{ key: 'F10', shiftKey: true }, { key: 'ContextMenu' }]) {
      const key = new KeyboardEvent('keydown', { ...init, bubbles: true, cancelable: true });
      card.dispatchEvent(key);
      expect(key.defaultPrevented).toBe(true);
      expect(openTicketMenu).toHaveBeenLastCalledWith(member, 200, 372, { element: card, placement: 'bottom-start' });
      // Chromium's own keyboard contextmenu only suppresses the browser menu; WebKit sends none.
      const echo = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      card.dispatchEvent(echo);
      expect(echo.defaultPrevented).toBe(true);
    }
    expect(openTicketMenu).toHaveBeenCalledTimes(2);
    // After the keyboard menus a right-click (its press first) opens at the pointer again.
    card.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 2 }));
    card.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 60 }));
    expect(openTicketMenu).toHaveBeenLastCalledWith(member, 40, 60);
    // Plain F10 is not the menu key.
    const plain = new KeyboardEvent('keydown', { key: 'F10', bubbles: true, cancelable: true });
    card.dispatchEvent(plain);
    expect(plain.defaultPrevented).toBe(false);
    expect(openTicketMenu).toHaveBeenCalledTimes(3);
    dispose();
  });

  it('leaves the browser menu alone outside the inspector and without the binding', () => {
    const { root, list, card } = signalCard('git:01A', 'HS-1', 'HS-1: Publish the notes');
    const { openTicketMenu, dispose } = wireMenu(root);
    list.removeAttribute('data-milestone-signals');
    const outside = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5 });
    card.dispatchEvent(outside);
    expect(outside.defaultPrevented).toBe(false);
    expect(openTicketMenu).not.toHaveBeenCalled();
    dispose();
    list.setAttribute('data-milestone-signals', 'true');
    const dispose2 = wire(root, () => undefined);
    const unbound = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5 });
    card.dispatchEvent(unbound);
    expect(unbound.defaultPrevented).toBe(false);
    dispose2();
  });
});
