import { describe, expect, it, vi } from 'vitest';

import type { MilestoneMember } from '../api';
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
      enter: () => undefined,
      inspect: () => undefined,
      showTickets: () => undefined,
      openTicket,
      refresh: () => undefined,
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
      enter: () => undefined,
      inspect: () => undefined,
      showTickets: () => undefined,
      openTicket,
      refresh: () => undefined,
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
    enter: () => undefined,
    inspect: () => undefined,
    showTickets: () => undefined,
    openTicket,
    refresh: () => undefined,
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
