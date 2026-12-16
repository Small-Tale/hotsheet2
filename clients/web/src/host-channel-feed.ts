import { effect, signal } from 'kerfjs';

import {
  type createHostPollFeed,
  type HostCpuFeed,
  type HostCpuFrame,
  type HostPollFeedState,
  parseHostCpuFrame,
} from './host-cpu-feed';
import { type HostHardwareFrame, parseHostHardwareFrame } from './host-hardware-feed';
import { errorText } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import type { ResponseParser } from './server-response-parsers';

/** The `host` channel topics carrying the newest live sampler frames (docs/40 §40.10). */
export const HOST_CPU_TOPIC = 'host_cpu';
export const HOST_HARDWARE_TOPIC = 'host_hardware';

export type HostChannel = Pick<RealtimeChannel, 'subscribe' | 'onStatus' | 'status'>;

type HostFrame = Pick<HostCpuFrame, 'seq' | 'status'>;
type HostPollFeed<Frame extends HostFrame> = ReturnType<typeof createHostPollFeed<Frame>>;

/** While started, follow the demand-driven sampler. Another protocol falls back to the existing long poll. */
function createChannelHostFeed<Frame extends HostFrame>(
  topic: string,
  parseFrame: ResponseParser<Frame>,
  channel: () => HostChannel,
  fallback: () => HostPollFeed<Frame>,
) {
  const state = signal<HostPollFeedState<Frame>>({});
  let stopFollowing: (() => void) | undefined;
  let polling: { feed: HostPollFeed<Frame>; dispose: () => void } | undefined;

  function pollInstead() {
    if (polling) return;
    const feed = fallback();
    const dispose = effect(() => {
      state.value = feed.state.value;
    });
    polling = { feed, dispose };
    feed.start();
  }

  function stopPolling() {
    if (!polling) return;
    polling.feed.stop();
    polling.dispose();
    polling = undefined;
  }

  function receive(data: unknown) {
    let frame: Frame;
    try {
      frame = parseFrame(data);
    } catch (reason) {
      state.value = { ...state.peek(), error: errorText(reason) };
      return;
    }
    // A restarted server numbers its frames from the start again; the newest value always wins.
    state.value = { frame };
  }

  function start() {
    if (stopFollowing) return;
    const host = channel();
    // Retain topic demand during legacy fallback. A mismatched channel issues no
    // request until its project's authenticated change stream reconnects (HS2-WY8QZX).
    const unsubscribe = host.subscribe(topic, {
        onLatest: (latest) => {
          receive(latest.data);
        },
      }),
      unwatch = host.onStatus((status) => {
        if (status === 'incompatible') pollInstead();
        else if (status === 'open' || status === 'polling') stopPolling();
      });
    stopFollowing = () => {
      unwatch();
      unsubscribe();
    };
    if (host.status === 'incompatible') pollInstead();
  }

  /** Stop following. The last frame stays for the next start. */
  function stop() {
    stopFollowing?.();
    stopFollowing = undefined;
    stopPolling();
  }

  return { state, start, stop, running: () => stopFollowing !== undefined };
}

export function createChannelHostCpuFeed(channel: () => HostChannel, fallback: () => HostCpuFeed) {
  return createChannelHostFeed(HOST_CPU_TOPIC, parseHostCpuFrame, channel, fallback);
}

export function createChannelHostHardwareFeed(
  channel: () => HostChannel,
  fallback: () => HostPollFeed<HostHardwareFrame>,
) {
  return createChannelHostFeed(HOST_HARDWARE_TOPIC, parseHostHardwareFrame, channel, fallback);
}
