import { isRecord } from './json-value';
import { type OrchestrationTimeline, parseOrchestrationTimeline } from './orchestration-timeline';
import type { RealtimeChannel } from './realtime-channel';
import { ORCHESTRATION_TIMELINE_TOPIC } from './realtime-protocol';
import { startVersionedLongPoll } from './versioned-long-poll';

export interface OrchestrationTimelineClient {
  orchestrationTimeline: (checkout: string, after?: string, signal?: AbortSignal) => Promise<OrchestrationTimeline>;
}

export type OrchestrationTimelineChannel = Pick<RealtimeChannel, 'subscribe' | 'topicAvailable' | 'onAvailableTopics'>;

/**
 * One project's orchestration timeline (HS2-J89JC7). A host that advertises the checkout-bound
 * `orchestration_timeline` topic on its `tickets` channel pushes each new version (HS2-MA5VQA,
 * docs/40 §40.12). An older host, a remote route, or a host that cannot read the timeline uses the
 * versioned long poll, whose errors say why. One opening read covers the wait for the channel's
 * welcome. Each version is reported once; stopping aborts the open read and ends the subscription.
 */
export function startOrchestrationTimelineFeed(options: {
  client: OrchestrationTimelineClient;
  checkout: string;
  channel?: OrchestrationTimelineChannel;
  onTimeline: (timeline: OrchestrationTimeline) => void;
  onError: (error: unknown) => void;
  delay?: (ms: number, signal: AbortSignal) => Promise<void>;
}): () => void {
  const { channel } = options;
  const opening = new AbortController();
  const alive = () => !opening.signal.aborted;
  let version: string | undefined;
  let receivedTopic = false;
  let pollStop: (() => void) | undefined;
  let firstRead: Promise<OrchestrationTimeline> | undefined;

  const publish = (timeline: OrchestrationTimeline) => {
    if (!alive() || timeline.version === version) return;
    version = timeline.version;
    options.onTimeline(timeline);
  };
  const stopPoll = () => {
    pollStop?.();
    pollStop = undefined;
  };
  const poll = () => {
    if (pollStop || !alive()) return;
    const known = version;
    pollStop = startVersionedLongPoll({
      read: (after, signal) => {
        const existing = firstRead;
        firstRead = undefined;
        return existing ?? options.client.orchestrationTimeline(options.checkout, after, signal);
      },
      onValue: publish,
      onError: (error) => {
        if (alive()) options.onError(error);
      },
      ...(options.delay ? { delay: options.delay } : {}),
      ...(known === undefined ? {} : { initialVersion: known }),
    });
  };

  if (!channel) {
    poll();
    return () => {
      opening.abort();
      stopPoll();
    };
  }

  // If negotiation chooses the long poll, this is also its first read.
  const openingRead = options.client.orchestrationTimeline(options.checkout, undefined, opening.signal);
  firstRead = openingRead;
  // Once settled without a long poll taking it, the opening read is spent: a later poll reads afresh.
  const spent = () => {
    const unclaimed = firstRead === openingRead;
    if (unclaimed) firstRead = undefined;
    return unclaimed && !receivedTopic && !pollStop;
  };
  void openingRead.then(
    (timeline) => {
      if (spent()) publish(timeline);
    },
    (error: unknown) => {
      if (spent() && alive()) options.onError(error);
    },
  );
  const availability = () => {
    const supported = channel.topicAvailable(ORCHESTRATION_TIMELINE_TOPIC);
    if (supported === true) {
      if (receivedTopic) stopPoll();
    } else if (supported === false) poll();
  };
  const unwatch = channel.onAvailableTopics(availability);
  const unfollow = channel.subscribe(ORCHESTRATION_TIMELINE_TOPIC, {
    onLatest({ data }) {
      if (!alive() || channel.topicAvailable(ORCHESTRATION_TIMELINE_TOPIC) !== true) return;
      if (!isRecord(data) || data.state !== 'ready') {
        // The host cannot read the timeline; the HTTP read says why and keeps trying.
        receivedTopic = false;
        poll();
        return;
      }
      let timeline: OrchestrationTimeline;
      try {
        timeline = parseOrchestrationTimeline(data.timeline);
      } catch (error) {
        options.onError(error);
        receivedTopic = false;
        poll();
        return;
      }
      receivedTopic = true;
      firstRead = undefined;
      stopPoll();
      publish(timeline);
    },
  });
  availability();
  return () => {
    opening.abort();
    stopPoll();
    unwatch();
    unfollow();
  };
}
