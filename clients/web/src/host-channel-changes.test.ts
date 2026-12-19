import { describe, expect, it, vi } from 'vitest';

import type { ChangeEvent, PollResponse } from './api';
import {
  followHostLatestChanges,
  HOST_LATEST_KINDS,
  HOST_LATEST_TOPICS,
  isHostLatestKind,
  parseHostLatestEvent,
} from './host-channel-changes';
import { RealtimeChannel, type RealtimeSocket } from './realtime-channel';
import { createChangeCursorLedger, isLedgerKind, legacyChannelFilter } from './tickets-channel-changes';

/** A scripted host socket with the browser's shape. Synthetic data only. */
class HostSocket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  readonly sent: { type: string; topics?: string[]; resume?: unknown }[] = [];
  send(data: string) {
    this.sent.push(JSON.parse(data) as { type: string; topics?: string[] });
  }
  close() {
    this.readyState = 3;
    this.onclose?.({} as CloseEvent);
  }
  open(epoch = 'C1') {
    this.readyState = 1;
    this.onopen?.({} as Event);
    this.receive({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, epoch, seq: 0 });
  }
  receive(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
  }
  latest(version: number, data: { kind: string; store: string } & Record<string, unknown>) {
    this.receive({ type: 'latest', topic: `${data.kind}:${data.store}`, version, data });
  }
}

const value = (kind: string, cursor: number, epoch = 'R1', extra: Record<string, unknown> = {}) => ({
  kind,
  store: '',
  id: '',
  slug: '',
  cursor,
  epoch,
  ...extra,
});

function harness() {
  const sockets: HostSocket[] = [];
  const channel = new RealtimeChannel({
    channel: 'host',
    openSocket: () => {
      const socket = new HostSocket();
      sockets.push(socket);
      return socket;
    },
    poll: () => new Promise(() => undefined),
    delay: () => Promise.resolve(),
    setTimer: (callback) => {
      queueMicrotask(callback);
      return 0;
    },
    clearTimer: () => undefined,
  });
  const ledger = createChangeCursorLedger();
  const delivered: PollResponse[] = [];
  const reset = vi.fn();
  const follower = followHostLatestChanges(channel, ledger, {
    deliver: (response) => delivered.push(response),
    reset,
  });
  const socket = () => {
    const found = sockets.at(-1);
    if (!found) throw new Error('no host socket');
    return found;
  };
  const kinds = () => delivered.map((response) => response.events.map((event) => [event.kind, event.cursor]));
  return { channel, ledger, delivered, reset, follower, socket, kinds, sockets };
}

describe('host latest-value change kinds (HS2-C47C43)', () => {
  it('names each consumed host kind and follows one pattern per kind', () => {
    expect([...HOST_LATEST_KINDS].sort()).toEqual([
      'browser_grants',
      'drive_provider_usage',
      'feature_settings',
      'host_health',
      'live_state',
      'mcp_presence',
      'pairing_requests',
      'provider_usage',
      'standby_settings',
      'tool_capacity',
    ]);
    // No browser surface reads terminal usage; ordered host kinds stay with their own followers.
    for (const kind of ['terminal_provider_usage', 'turn_event', 'permission_asked', 'notification', 'updated'])
      expect(isHostLatestKind(kind), kind).toBe(false);
    expect(HOST_LATEST_TOPICS).toContain('standby_settings:*');
    expect(HOST_LATEST_TOPICS).toHaveLength(HOST_LATEST_KINDS.size);
  });

  it('parses only positioned host values from a server that names the ring epoch', () => {
    expect(parseHostLatestEvent(value('standby_settings', 4))).toMatchObject({ cursor: 4, epoch: 'R1' });
    expect(parseHostLatestEvent({ ...value('host_health', 4), slug: undefined })).toMatchObject({ slug: '' });
    for (const bad of [
      null,
      'standby_settings',
      value('updated', 4),
      value('terminal_provider_usage', 4),
      { ...value('standby_settings', 4), epoch: undefined },
      { ...value('standby_settings', 4), store: 7 },
      { ...value('standby_settings', 4), id: undefined },
      value('standby_settings', 0),
      value('standby_settings', 1.5),
      value('standby_settings', Number.MAX_SAFE_INTEGER + 1),
    ])
      expect(parseHostLatestEvent(bad), JSON.stringify(bad)).toBeUndefined();
  });

  it('shares the ledger with the legacy stream for host, terminal rename and tickets kinds only', () => {
    for (const kind of ['live_state', 'pairing_requests', 'terminal_renamed', 'updated', 'jobs_changed'])
      expect(isLedgerKind(kind), kind).toBe(true);
    for (const kind of ['turn_event', 'activity', 'permission_asked', 'terminal_question', 'withheld'])
      expect(isLedgerKind(kind), kind).toBe(false);
    const ledger = createChangeCursorLedger();
    const filter = legacyChannelFilter(ledger);
    ledger.claim('R1', 3);
    ledger.claim('R1', 4);
    const page: PollResponse = {
      cursor: 6,
      epoch: 'R1',
      overflow: false,
      events: [
        value('standby_settings', 3),
        value('terminal_renamed', 4),
        value('terminal_question', 4),
        value('live_state', 5),
      ] as ChangeEvent[],
    };
    expect(filter(page).events.map((event) => [event.kind, event.cursor])).toEqual([
      ['terminal_question', 4],
      ['live_state', 5],
    ]);
    // The legacy copy claimed 5, so the channel's copy is dropped.
    expect(ledger.claim('R1', 5)).toBe(false);
  });

  it('subscribes every kind in one hello and applies each value once, from whichever transport is first', () => {
    const { ledger, socket, kinds, delivered } = harness();
    socket().open();
    expect(socket().sent[0]).toMatchObject({ type: 'hello', topics: [...HOST_LATEST_TOPICS] });
    socket().latest(1, value('standby_settings', 10));
    socket().latest(1, value('live_state', 11, 'R1', { store: 'S1', live: { store: 'S1' } }));
    // The legacy stream delivered 12 first.
    expect(ledger.claim('R1', 12)).toBe(true);
    socket().latest(2, value('standby_settings', 12));
    // Another server run reuses cursor 10.
    socket().latest(3, value('standby_settings', 10, 'R2'));
    // A value from an older server without the ring epoch stays with the legacy stream.
    socket().latest(4, { ...value('feature_settings', 13), epoch: undefined });
    expect(kinds()).toEqual([[['standby_settings', 10]], [['live_state', 11]], [['standby_settings', 10]]]);
    expect(delivered.map((response) => response.epoch)).toEqual(['R1', 'R1', 'R2']);
    expect(delivered.every((response) => !response.overflow && response.cursor === response.events[0]?.cursor)).toBe(
      true,
    );
    // The legacy copy of what the channel delivered is dropped.
    expect(ledger.claim('R1', 10)).toBe(false);
  });

  it('re-reads once per channel reset, and stops following on stop', async () => {
    const { reset, socket, follower, channel, kinds, sockets } = harness();
    socket().open('C1');
    socket().receive({ type: 'heartbeat', seq: 0 });
    socket().close();
    await vi.waitFor(() => {
      expect(sockets).toHaveLength(2);
    });
    // The reconnect resumes from the channel cursor; another server run answers with a reset.
    socket().open('C2');
    expect(socket().sent[0]).toMatchObject({ type: 'hello', resume: { epoch: 'C1', after: 0 } });
    socket().receive({ type: 'reset', epoch: 'C2', seq: 0 });
    expect(reset).toHaveBeenCalledOnce();
    follower.stop();
    follower.stop();
    expect(channel.status).toBe('idle');
    socket().latest(9, value('standby_settings', 30));
    expect(kinds()).toEqual([]);
  });
});
