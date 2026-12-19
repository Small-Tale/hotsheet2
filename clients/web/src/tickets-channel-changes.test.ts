import { describe, expect, it, vi } from 'vitest';

import type { ChangeEvent, PollResponse } from './api';
import { RealtimeChannel, type RealtimeSocket } from './realtime-channel';
import {
  createChangeCursorLedger,
  followTicketsChannel,
  isTicketsChannelKind,
  legacyChannelFilter,
  parseTicketsChannelEvent,
  ringReplayPage,
  TICKETS_STORE_EVENTS_TOPIC,
} from './tickets-channel-changes';

/** A scripted tickets socket with the browser's shape. Synthetic data only. */
class TicketsSocket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  readonly sent: { type: string; topics?: string[] }[] = [];
  send(data: string) {
    this.sent.push(JSON.parse(data) as { type: string; topics?: string[] });
  }
  close() {
    this.readyState = 3;
  }
  open(welcome: Record<string, unknown>) {
    this.readyState = 1;
    this.onopen?.({} as Event);
    this.receive({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, epoch: 'C1', seq: 0, ...welcome });
  }
  receive(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
  }
  event(seq: number, data: unknown) {
    this.receive({ type: 'event', topic: 'store:S1', seq, data });
  }
}

const change = (cursor: number, kind = 'updated', epoch = 'R1') =>
  ({
    kind,
    store: 'S1',
    id: `ticket-${cursor}`,
    slug: `SYN-${cursor}`,
    cursor,
    epoch,
  }) as ChangeEvent & { epoch: string };

function harness() {
  const sockets: TicketsSocket[] = [];
  const channel = new RealtimeChannel({
    channel: 'tickets',
    openSocket: () => {
      const socket = new TicketsSocket();
      sockets.push(socket);
      return socket;
    },
    poll: () => new Promise(() => undefined),
    delay: () => new Promise(() => undefined),
    setTimer: () => 0,
    clearTimer: () => undefined,
  });
  const ledger = createChangeCursorLedger();
  const delivered: PollResponse[] = [];
  const reset = vi.fn();
  const follower = followTicketsChannel(channel, ledger, {
    deliver: (response) => delivered.push(response),
    reset,
  });
  const socket = () => {
    const found = sockets.at(-1);
    if (!found) throw new Error('no tickets socket');
    return found;
  };
  return { channel, ledger, delivered, reset, follower, socket };
}

describe('tickets channel change kinds (HS2-44YMZ1)', () => {
  it('names the kinds the server mirrors onto the tickets channel', () => {
    for (const kind of ['created', 'updated', 'orchestration_changed', 'jobs_changed', 'drive_updated', 'new_kind'])
      expect(isTicketsChannelKind(kind), kind).toBe(true);
    for (const kind of [
      'turn_event',
      'activity',
      'permission_asked',
      'notification',
      'live_state',
      'standby_settings',
      'announce',
      'terminal_exited',
      'terminal_renamed',
      'withheld',
    ])
      expect(isTicketsChannelKind(kind), kind).toBe(false);
  });

  it('parses only a tickets-kind event with its ring position', () => {
    expect(parseTicketsChannelEvent(change(3))).toMatchObject({ kind: 'updated', cursor: 3, epoch: 'R1' });
    expect(parseTicketsChannelEvent({ ...change(3), epoch: undefined })).toBeUndefined();
    expect(parseTicketsChannelEvent({ ...change(3), cursor: 0 })).toBeUndefined();
    expect(parseTicketsChannelEvent({ ...change(3), cursor: 1.5 })).toBeUndefined();
    expect(parseTicketsChannelEvent({ ...change(3), slug: 7 })).toBeUndefined();
    expect(parseTicketsChannelEvent(change(3, 'turn_event'))).toBeUndefined();
    expect(parseTicketsChannelEvent('updated')).toBeUndefined();
  });

  it('claims each ring position once per server run and forgets the oldest past its bound', () => {
    const ledger = createChangeCursorLedger(2);
    expect(ledger.claim('R1', 1)).toBe(true);
    expect(ledger.claim('R1', 1)).toBe(false);
    // Another server run reuses cursors.
    expect(ledger.claim('R2', 1)).toBe(true);
    expect(ledger.claim('R1', 2)).toBe(true);
    // R1:1 was forgotten: a late copy costs one more re-read, never a lost change.
    expect(ledger.claim('R1', 1)).toBe(true);
    expect(ledger.claim('R1', 2)).toBe(false);
  });

  it('drops only the legacy tickets events already claimed, never an overflow or unpositioned page', () => {
    const ledger = createChangeCursorLedger();
    const filter = legacyChannelFilter(ledger);
    const unpositioned: ChangeEvent = { kind: 'updated', store: 'S1', id: 'ticket-4', slug: 'SYN-4' };
    ledger.claim('R1', 5);
    const page: PollResponse = {
      cursor: 7,
      epoch: 'R1',
      overflow: false,
      events: [change(5), change(6), change(5, 'permission_asked'), unpositioned],
    };
    expect(filter(page).events.map((event) => [event.kind, event.cursor])).toEqual([
      ['updated', 6],
      ['permission_asked', 5],
      ['updated', undefined],
    ]);
    // The legacy delivery claimed 6, so a channel copy is dropped.
    expect(ledger.claim('R1', 6)).toBe(false);
    const overflow = { ...page, overflow: true };
    expect(filter(overflow)).toBe(overflow);
    const older: PollResponse = { cursor: 7, overflow: false, events: [change(5)] };
    expect(filter(older)).toBe(older);
  });

  it('applies scoped channel events once each, in channel order, and shares the ledger with legacy', () => {
    const { ledger, delivered, socket } = harness();
    socket().open({ checkout_scope: 'checkout-a' });
    expect(socket().sent[0]).toMatchObject({ type: 'hello', topics: [TICKETS_STORE_EVENTS_TOPIC] });
    socket().event(1, change(10));
    socket().event(2, { kind: 'turn_event', store: 'S1', id: 'x', slug: '', cursor: 11, epoch: 'R1' });
    // The legacy stream delivered 12 first.
    ledger.claim('R1', 12);
    socket().event(3, change(12));
    socket().event(4, change(13, 'orchestration_changed'));
    expect(delivered).toEqual([
      { cursor: 10, epoch: 'R1', overflow: false, events: [change(10)] },
      { cursor: 13, epoch: 'R1', overflow: false, events: [change(13, 'orchestration_changed')] },
    ]);
    expect(ledger.claim('R1', 10)).toBe(false);
  });

  it('reconciles a reset only in the checkout scope', () => {
    const { reset, socket, follower } = harness();
    socket().open({ checkout_scope: 'checkout-a' });
    expect(follower.active()).toBe(true);
    socket().receive({ type: 'reset', epoch: 'C2', seq: 4 });
    expect(reset).toHaveBeenCalledTimes(1);
  });

  it('lets go of an unscoped connection, which would carry every store, and applies nothing from it', () => {
    const { delivered, reset, socket, follower, channel } = harness();
    socket().open({});
    expect(follower.active()).toBe(false);
    expect(channel.topics).toEqual([]);
    socket().event(1, change(10));
    socket().receive({ type: 'reset', epoch: 'C2', seq: 4 });
    expect(delivered).toEqual([]);
    expect(reset).not.toHaveBeenCalled();
  });

  it('stops following on stop', () => {
    const { delivered, socket, follower, channel } = harness();
    socket().open({ checkout_scope: 'checkout-a' });
    follower.stop();
    expect(channel.topics).toEqual([]);
    socket().event(1, change(10));
    expect(delivered).toEqual([]);
    expect(follower.active()).toBe(false);
  });
});

describe('ring replay pages (HS2-X5ARXN)', () => {
  const ring = { epoch: 'R1', cursor: 12 };
  const reply = (events: unknown[], extra: Record<string, unknown> = {}) => ({
    protocol: 1,
    epoch: 'C1',
    seq: 4,
    reset: false,
    events: events.map((data, index) => ({ seq: index + 1, topic: 'store:S1', data })),
    latest: [],
    checkout_scope: 'checkout-a',
    ...extra,
  });

  it('keeps the tickets-kind events of the watermark run, bounded by the watermark', () => {
    const page = ringReplayPage(
      reply([change(10), change(11, 'live_state'), change(11, 'updated', 'R0'), { kind: 'created' }, change(12)]),
      ring,
    );
    expect(page).toEqual({ cursor: 12, epoch: 'R1', overflow: false, events: [change(10), change(12)] });
  });

  it('is an overflow when the span cannot be replayed or the reply is not scoped', () => {
    const overflow = { cursor: 12, epoch: 'R1', events: [], overflow: true };
    expect(ringReplayPage(reply([change(10)], { reset: true }), ring)).toEqual(overflow);
    expect(ringReplayPage(reply([change(10)], { checkout_scope: undefined }), ring)).toEqual(overflow);
  });

  it('feeds the shared ledger, so a change another transport applied is not reconciled again', () => {
    const ledger = createChangeCursorLedger();
    expect(ledger.claim('R1', 10)).toBe(true);
    const page = legacyChannelFilter(ledger)(ringReplayPage(reply([change(10), change(11)]), ring));
    expect(page.events).toEqual([change(11)]);
  });
});
