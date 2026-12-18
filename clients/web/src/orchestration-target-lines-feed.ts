import { isRecord } from './json-value';
import { type OrchestrationTargetLines, parseOrchestrationTargetLines } from './orchestration-timeline';
import type { RealtimeChannel } from './realtime-channel';
import { startVersionedLongPoll } from './versioned-long-poll';

export type TargetLinesChannel = Pick<RealtimeChannel, 'subscribe' | 'topicAvailable' | 'onAvailableTopics'>;

/**
 * Follow one server's target lines after the opening read (HS2-PYP3P1, docs/40 §40.11). A host that
 * advertises `topic` on its `tickets` channel pushes each new version as a latest value. An older host,
 * a remote server's half, a host that cannot read the lines, or a channel that is not negotiated keeps
 * the versioned long poll from `initialVersion`. Each version is reported once; stopping aborts the
 * open read and ends the subscription.
 */
export function followTargetLines(options: {
  read: (after: string | undefined, signal: AbortSignal) => Promise<OrchestrationTargetLines>;
  onValue: (value: OrchestrationTargetLines) => void;
  channel?: TargetLinesChannel;
  topic?: string;
  /** The version the opening read already reported. */
  initialVersion?: string;
  delay?: (ms: number, signal: AbortSignal) => Promise<void>;
}): () => void {
  const { channel, topic } = options;
  let stopped = false;
  let version = options.initialVersion;
  let received = false;
  let pollStop: (() => void) | undefined;

  const publish = (value: OrchestrationTargetLines) => {
    if (stopped || value.version === version) return;
    version = value.version;
    options.onValue(value);
  };
  const stopPoll = () => {
    pollStop?.();
    pollStop = undefined;
  };
  const poll = () => {
    if (pollStop || stopped) return;
    const known = version;
    pollStop = startVersionedLongPoll({
      read: options.read,
      onValue: publish,
      onError: () => {
        // Keep the last lines while the read backs off; the next answer replaces them.
      },
      ...(options.delay ? { delay: options.delay } : {}),
      ...(known === undefined ? {} : { initialVersion: known }),
    });
  };

  if (!channel || topic === undefined) {
    poll();
    return () => {
      stopped = true;
      stopPoll();
    };
  }
  const availability = () => {
    const supported = channel.topicAvailable(topic);
    if (supported === true) {
      if (received) stopPoll();
    } else if (supported === false) {
      received = false;
      poll();
    }
  };
  const unwatch = channel.onAvailableTopics(availability);
  const unfollow = channel.subscribe(topic, {
    onLatest({ data }) {
      if (stopped || channel.topicAvailable(topic) !== true) return;
      let value: OrchestrationTargetLines;
      try {
        if (!isRecord(data) || data.state !== 'ready') throw new Error('target lines unavailable');
        value = parseOrchestrationTargetLines(data.lines);
      } catch {
        // The host cannot read the lines; the HTTP read keeps trying and its errors say why.
        received = false;
        poll();
        return;
      }
      received = true;
      stopPoll();
      publish(value);
    },
  });
  availability();
  return () => {
    stopped = true;
    stopPoll();
    unwatch();
    unfollow();
  };
}
