import { abortableDelay, boundedBackoffMs } from './bounded-backoff';
import type { WorkerView } from './worker-view-model';

export interface WorkerViewClient {
  checkoutWorkers: (
    checkout: string,
    source: string,
    after?: string,
    signal?: AbortSignal,
    options?: { includePast?: boolean },
  ) => Promise<WorkerView>;
}

/**
 * One genuine cursor long poll per linked Git source. Failures back off; stopping aborts the open read.
 * `includePast` asks every read to list past workers too (HS2-CPBSG9); changing it means stopping this
 * stream and starting a new one, whose first read has no cursor.
 */
export function startWorkerViewStream(options: {
  client: WorkerViewClient;
  checkout: string;
  sources: readonly string[];
  onSnapshot: (source: string, view: WorkerView) => void;
  onError: (source: string, error: unknown) => void;
  includePast?: boolean;
  delay?: (ms: number, signal: AbortSignal) => Promise<void>;
}): () => void {
  const controller = new AbortController();
  const stopped = () => controller.signal.aborted;
  const wait = options.delay ?? abortableDelay;
  for (const source of options.sources)
    void (async () => {
      let cursor: string | undefined;
      let failures = 0;
      while (!stopped()) {
        try {
          const view = await options.client.checkoutWorkers(options.checkout, source, cursor, controller.signal, {
            includePast: options.includePast ?? false,
          });
          if (stopped()) break;
          cursor = view.cursor;
          failures = 0;
          options.onSnapshot(source, view);
        } catch (error) {
          if (stopped()) break;
          options.onError(source, error);
          cursor = undefined;
          failures += 1;
          await wait(boundedBackoffMs(failures), controller.signal);
        }
      }
    })();
  return () => {
    controller.abort();
  };
}
