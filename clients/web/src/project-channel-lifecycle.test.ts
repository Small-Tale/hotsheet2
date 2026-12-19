import { describe, expect, it } from 'vitest';

import { CHANNEL_PROTOCOL_MISMATCH, followProjectChannelLifecycle } from './project-channel-lifecycle';
import { RealtimeChannel, RealtimeIncompatibleError, type RealtimeSocket } from './realtime-channel';

class Socket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  send() {
    // The lifecycle never sends; the channel's own hello is not inspected here.
  }
  close() {
    this.readyState = 3;
  }
  welcome(scope?: string) {
    this.readyState = 1;
    this.onopen?.({} as Event);
    this.onmessage?.({
      data: JSON.stringify({
        type: 'welcome',
        protocol: 1,
        epoch: 'C1',
        seq: 0,
        heartbeat_ms: 20_000,
        ...(scope === undefined ? {} : { checkout_scope: scope }),
      }),
    } as MessageEvent);
  }
  receive(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
  }
  drop() {
    this.readyState = 3;
    this.onclose?.({} as CloseEvent);
  }
}

const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/** A tickets channel whose sockets and backoff the test drives. */
function harness() {
  const sockets: Socket[] = [];
  let release: (() => void) | undefined;
  const channel = new RealtimeChannel({
    channel: 'tickets',
    openSocket: () => {
      const socket = new Socket();
      sockets.push(socket);
      return socket;
    },
    poll: () => new Promise(() => undefined),
    delay: (_ms, signal) =>
      new Promise((resolve) => {
        release = resolve;
        signal.addEventListener(
          'abort',
          () => {
            resolve();
          },
          { once: true },
        );
      }),
    setTimer: () => 0,
    clearTimer: () => undefined,
  });
  const calls: string[] = [];
  const failures: unknown[] = [];
  const socket = (index: number) => {
    const found = sockets[index];
    if (!found) throw new Error(`no socket ${index}`);
    return found;
  };
  return {
    channel,
    socket,
    calls,
    failures,
    follow: () =>
      followProjectChannelLifecycle(channel, {
        resync: (reason) => calls.push(reason),
        failed: (reason) => {
          calls.push('failed');
          failures.push(reason);
        },
      }),
    retry: async () => {
      release?.();
      await tick();
    },
  };
}

describe('project stream lifecycle on the tickets channel (HS2-00JF6R)', () => {
  it('reports the first scoped welcome as initial, and each one after a failure as a reconnect', async () => {
    const { channel, socket, calls, follow, retry } = harness();
    const lifecycle = follow();
    channel.subscribe('store:*', {});
    expect(calls).toEqual([]);
    socket(0).welcome('a');
    expect(calls).toEqual(['initial']);
    expect(lifecycle.live()).toBe(true);
    socket(0).drop();
    await tick();
    expect(calls).toEqual(['initial', 'failed']);
    expect(lifecycle.live()).toBe(false);
    await retry();
    socket(1).welcome('a');
    expect(calls).toEqual(['initial', 'failed', 'reconnect']);
    // A reset on a live socket is the tickets follower's overflow, not a lifecycle change.
    socket(1).receive({ type: 'reset', epoch: 'C2', seq: 0 });
    expect(calls).toEqual(['initial', 'failed', 'reconnect']);
    lifecycle.stop();
    socket(1).drop();
    await tick();
    expect(calls).toEqual(['initial', 'failed', 'reconnect']);
  });

  it('reports every failed attempt, and a failure before any welcome', async () => {
    const { channel, socket, calls, follow, retry } = harness();
    follow();
    channel.subscribe('store:*', {});
    socket(0).drop();
    await tick();
    await retry();
    socket(1).drop();
    await tick();
    expect(calls).toEqual(['failed', 'failed']);
  });

  it('takes an already open scoped channel as the initial continuity', () => {
    const { channel, socket, calls, follow } = harness();
    channel.subscribe('orchestration_timeline', {});
    socket(0).welcome('a');
    follow();
    expect(calls).toEqual(['initial']);
  });

  it('ignores an unscoped connection, which is not the project stream', async () => {
    const { channel, socket, calls, follow } = harness();
    const lifecycle = follow();
    channel.subscribe('store:*', {});
    socket(0).welcome();
    expect(calls).toEqual([]);
    expect(lifecycle.live()).toBe(false);
    // An already open unscoped channel is not taken either.
    const late = harness();
    late.channel.subscribe('store:*', {});
    late.socket(0).welcome();
    late.follow();
    expect(late.calls).toEqual([]);
  });

  it('reports a protocol mismatch once, and reconnects after an authorized retry matches', async () => {
    const { channel, socket, calls, failures, follow } = harness();
    follow();
    channel.subscribe('store:*', {});
    socket(0).welcome('a');
    socket(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(calls).toEqual(['initial', 'failed']);
    expect(failures[0]).toBeInstanceOf(RealtimeIncompatibleError);
    expect((failures[0] as Error).message).toBe(CHANNEL_PROTOCOL_MISMATCH);
    channel.retryIncompatible();
    socket(1).welcome('a');
    expect(calls).toEqual(['initial', 'failed', 'reconnect']);
  });
});
