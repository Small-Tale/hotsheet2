import { abortableDelay, boundedBackoffMs } from './bounded-backoff';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { CHECKOUT_WORKERS_TOPIC, checkoutWorkersTopic } from './realtime-protocol';
import { parseWorkerView, type WorkerView } from './worker-view-model';

export interface WorkerViewClient {
  checkoutWorkers: (
    checkout: string,
    source: string,
    after?: string,
    signal?: AbortSignal,
    options?: { includePast?: boolean },
  ) => Promise<WorkerView>;
}

export type WorkerViewChannel = Pick<RealtimeChannel, 'subscribe' | 'topicAvailable' | 'onAvailableTopics'>;

/**
 * Each linked Git source's worker view. A host that advertises `checkout_workers` on the project's
 * `tickets` channel pushes every new view of the source as a latest value (HS2-RK9DY5, docs/40
 * §40.14): one opening read, then no long poll. Without a channel, on a host that does not advertise
 * the topic, or while a source's value is `unavailable` or malformed, that source keeps one genuine
 * cursor long poll (HS2-E9SR7R), whose failures back off and whose errors say why; a later ready value
 * switches back. Each cursor is reported once per source; a reported error clears that, so a
 * same-cursor recovery still reports (HS2-KX87JC). `includePast` asks for past workers too
 * (HS2-CPBSG9); changing it means stopping this stream and starting a new one. Stopping aborts every
 * open read and ends the subscriptions.
 */
export function startWorkerViewStream(options: {
  client: WorkerViewClient;
  checkout: string;
  sources: readonly string[];
  onSnapshot: (source: string, view: WorkerView) => void;
  onError: (source: string, error: unknown) => void;
  includePast?: boolean;
  channel?: WorkerViewChannel;
  delay?: (ms: number, signal: AbortSignal) => Promise<void>;
}): () => void {
  const controller = new AbortController();
  const stopped = () => controller.signal.aborted;
  const wait = options.delay ?? abortableDelay;
  const includePast = options.includePast ?? false;
  const read = (source: string, after: string | undefined, signal: AbortSignal) =>
    options.client.checkoutWorkers(options.checkout, source, after, signal, { includePast });
  const endings: Array<() => void> = [];

  for (const source of options.sources) {
    let reported: string | undefined;
    let poll: AbortController | undefined;
    let receivedTopic = false;
    let firstRead: Promise<WorkerView> | undefined;
    const publish = (view: WorkerView) => {
      if (stopped() || view.cursor === reported) return;
      reported = view.cursor;
      options.onSnapshot(source, view);
    };
    const fail = (error: unknown) => {
      if (stopped()) return;
      reported = undefined;
      options.onError(source, error);
    };
    const stopPoll = () => {
      poll?.abort();
      poll = undefined;
    };
    const startPoll = () => {
      if (poll || stopped()) return;
      const own = new AbortController();
      poll = own;
      const ended = () => own.signal.aborted || stopped();
      void (async () => {
        let cursor = reported;
        let failures = 0;
        while (!ended()) {
          try {
            const existing = firstRead;
            firstRead = undefined;
            const view = await (existing ?? read(source, cursor, own.signal));
            if (ended()) break;
            cursor = view.cursor;
            failures = 0;
            publish(view);
          } catch (error) {
            if (ended()) break;
            fail(error);
            cursor = undefined;
            failures += 1;
            await wait(boundedBackoffMs(failures), own.signal);
          }
        }
      })();
    };
    endings.push(stopPoll);

    const { channel } = options;
    if (!channel) {
      startPoll();
      continue;
    }
    // If negotiation chooses the long poll, this is also its first read.
    const openingRead = read(source, undefined, controller.signal);
    firstRead = openingRead;
    // Once settled without a long poll taking it, the opening read is spent: a later poll reads afresh.
    const spent = () => {
      const unclaimed = firstRead === openingRead;
      if (unclaimed) firstRead = undefined;
      return unclaimed && !receivedTopic && !poll;
    };
    void openingRead.then(
      (view) => {
        if (spent()) publish(view);
      },
      (error: unknown) => {
        if (spent()) fail(error);
      },
    );
    const availability = () => {
      const supported = channel.topicAvailable(CHECKOUT_WORKERS_TOPIC);
      if (supported === true) {
        if (receivedTopic) stopPoll();
      } else if (supported === false) startPoll();
    };
    endings.push(channel.onAvailableTopics(availability));
    endings.push(
      channel.subscribe(checkoutWorkersTopic(source, includePast), {
        onLatest({ data }) {
          if (stopped() || channel.topicAvailable(CHECKOUT_WORKERS_TOPIC) !== true) return;
          if (!isRecord(data) || data.state !== 'ready') {
            // The host cannot read this source; the HTTP read says why and keeps trying.
            receivedTopic = false;
            startPoll();
            return;
          }
          let view: WorkerView;
          try {
            view = parseWorkerView(data.view);
          } catch (error) {
            fail(error);
            receivedTopic = false;
            startPoll();
            return;
          }
          receivedTopic = true;
          firstRead = undefined;
          stopPoll();
          publish(view);
        },
      }),
    );
    availability();
  }
  return () => {
    controller.abort();
    for (const end of endings) end();
  };
}
