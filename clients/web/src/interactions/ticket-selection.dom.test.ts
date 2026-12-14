import { signal } from 'kerfjs';
import { afterEach, expect, it, vi } from 'vitest';

import type { FullTicket } from '../api';
import { createTicketRowFocusContinuity } from '../ticket-row-focus';
import { type TicketSelectionInteractionsDependencies, wireTicketSelectionInteractions } from './ticket-selection';

const priorTicket: FullTicket = {
  id: 'previous',
  native_id: 'previous',
  qualified_id: 'test:previous',
  connection_id: 'test',
  slug: 'HS2-PREV',
  title: 'Synthetic previous selection',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  details: '',
  notes: [],
  attachments: [],
};
let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
});

function wireFixture(markup: string, order: string[]) {
  document.body.innerHTML = markup;
  const inspectorVisible = signal(false);
  const openInspector = vi.fn((visible: boolean) => {
    inspectorVisible.value = visible;
  });
  const selectTickets = vi.fn(async () => {
    openInspector(true);
    return priorTicket;
  });
  // These wired actions touch only the selection state and the app's detail/inspector boundaries.
  const deps = {
    viewportMobile: signal(false),
    revealInspectorOverlay: vi.fn(() => {
      openInspector(true);
      return true;
    }),
    selectTickets,
    rangeOrder: () => order,
    selectedTicketKeys: signal([priorTicket.qualified_id]),
    selectedTicket: signal<FullTicket | null>(priorTicket),
    selectedCorruptKey: signal<string | undefined>('test:corrupt'),
    ticketContextMenu: signal<TicketSelectionInteractionsDependencies['ticketContextMenu']['value']>(undefined),
    ticketSelectionAnchor: priorTicket.qualified_id,
    cancelTicketDrafts: vi.fn(),
    ticketRowFocus: createTicketRowFocusContinuity(document),
    setInspectorVisible: openInspector,
  };
  const selectionDependencies: Partial<TicketSelectionInteractionsDependencies> = deps;
  dispose = wireTicketSelectionInteractions(selectionDependencies as TicketSelectionInteractionsDependencies);
  return { deps, inspectorVisible, openInspector };
}

const first = 'store-a:one';
const second = 'store-b:one';
const hidden = 'store-b:two';

it.each([
  {
    label: 'whole column',
    markup: `<section data-component="ticket-board-column" data-column-id="started">
      <button data-action="select-ticket-column">Select all</button>
      <div data-component="ticket-group" data-ticket-group-hidden-keys='["${hidden}"]'></div>
      <div data-action="select-ticket-row" data-ticket-key="${first}" data-ticket-slug="HS2-SAME"></div>
      <div data-action="select-ticket-row" data-ticket-key="${second}" data-ticket-slug="HS2-SAME"></div>
    </section>`,
    expected: [hidden, first, second],
    anchor: first,
  },
  {
    label: 'collapsed group',
    markup: `<section data-component="ticket-group" data-ticket-group="g" data-ticket-group-scope="started"
      data-ticket-group-hidden-keys='["${second}","${hidden}"]'></section>
      <section data-component="ticket-group" data-ticket-group="g" data-ticket-group-scope="list"
      data-ticket-group-hidden-keys='["${first}"]'></section>
      <button data-action="select-ticket-group" data-ticket-group="g" data-ticket-group-scope="started">Select group</button>`,
    expected: [second, hidden],
    anchor: second,
  },
])('HS2-Z6SMPE selects a $label without opening a hidden inspector', ({ markup, expected, anchor }) => {
  const { deps, inspectorVisible, openInspector } = wireFixture(markup, [first, second, hidden]);
  document.querySelector('button')!.click();
  expect(deps.selectedTicketKeys.value).toEqual(expected);
  expect(deps.ticketSelectionAnchor).toBe(anchor);
  expect(deps.selectedTicket.value).toBeNull();
  expect(deps.selectedCorruptKey.value).toBeUndefined();
  expect(deps.cancelTicketDrafts).toHaveBeenCalledOnce();
  expect(deps.selectTickets).not.toHaveBeenCalled();
  expect(openInspector).not.toHaveBeenCalled();
  expect(inspectorVisible.value).toBe(false);
});

it('HS2-Z6SMPE delegates a group of one to the ordinary detail selection', () => {
  const { deps, inspectorVisible, openInspector } = wireFixture(
    `<section data-component="ticket-group" data-ticket-group="g" data-ticket-group-scope="list"
      data-ticket-group-hidden-keys='["${second}"]'></section>
      <button data-action="select-ticket-group" data-ticket-group="g" data-ticket-group-scope="list">Select group</button>`,
    [second],
  );
  document.querySelector('button')!.click();
  expect(deps.selectTickets).toHaveBeenCalledExactlyOnceWith(second, undefined, [second]);
  expect(deps.cancelTicketDrafts).not.toHaveBeenCalled();
  expect(openInspector).toHaveBeenCalledExactlyOnceWith(true);
  expect(inspectorVisible.value).toBe(true);
});
