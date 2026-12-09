import { effect, signal } from 'kerfjs';

import { type HostCpuFeed, type HostCpuFeedState, type HostCpuFrame, parseHostCpuFrame } from './host-cpu-feed';
import type { RealtimeChannel } from './realtime-channel';

/** The `host` channel topic carrying the newest live CPU frame (docs/40 §40.10). */
export const HOST_CPU_TOPIC = 'host_cpu';

export type HostChannel = Pick<RealtimeChannel, 'subscribe' | 'onStatus' | 'status'>;

/**
 * The live CPU feed over the server's `host` channel (HS2-5K3XFW): while started it follows
 * {@link HOST_CPU_TOPIC}, whose latest value the server publishes from its sampler, and the server runs that
 * sampler only while someone follows it. A server on another real-time protocol falls back to the long poll
 * (`fallback`). Same shape as {@link HostCpuFeed}.
 */
export function createChannelHostCpuFeed(channel: () => HostChannel, fallback: () => HostCpuFeed) {
  const state = signal<HostCpuFeedState>({});
  let stopFollowing: (() => void) | undefined;
  let polling: { feed: HostCpuFeed; dispose: () => void } | undefined;

  function pollInstead() {
    stopFollowing?.();
    stopFollowing = undefined;
    const feed = fallback();
    const dispose = effect(() => {
      state.value = feed.state.value;
    });
    polling = { feed, dispose };
    feed.start();
  }

  function receive(data: unknown) {
    let frame: HostCpuFrame;
    try {
      frame = parseHostCpuFrame(data);
    } catch (reason) {
      state.value = { ...state.peek(), error: reason instanceof Error ? reason.message : String(reason) };
      return;
    }
    // A restarted server numbers its frames from the start again; the newest value always wins.
    state.value = { frame };
  }

  function start() {
    if (stopFollowing || polling) return;
    const host = channel();
    if (host.status === 'incompatible') {
      pollInstead();
      return;
    }
    const unsubscribe = host.subscribe(HOST_CPU_TOPIC, {
        onLatest: (latest) => {
          receive(latest.data);
        },
      }),
      unwatch = host.onStatus((status) => {
        if (status === 'incompatible') pollInstead();
      });
    stopFollowing = () => {
      unwatch();
      unsubscribe();
    };
  }

  /** Stop following. The last frame stays for the next start. */
  function stop() {
    stopFollowing?.();
    stopFollowing = undefined;
    if (polling) {
      polling.feed.stop();
      polling.dispose();
      polling = undefined;
    }
  }

  return { state, start, stop, running: () => stopFollowing !== undefined || polling !== undefined };
}
