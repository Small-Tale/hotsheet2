import type { Api, ChangeEvent, PollResponse } from './api';
import { isProjectSessionLost } from './project-session-recovery';
import { parseRemoteProjectId } from './remote-projects/identity';

const TICKET_CHANGE_KINDS = new Set([
  'attachment_added',
  'attachment_removed',
  'assigned',
  'changed',
  'claimed',
  'closed',
  'created',
  'deleted',
  'moved',
  // HS2-T0ENZG: a provider ticket's process claim fills its row's claim fields.
  'process_claim_changed',
  'released',
  'renewed',
  'updated',
]);

export interface ProjectChangePollOptions {
  client: Pick<Api, 'pollEvents'>;
  refresh(): Promise<void>;
  beforeRefresh?(): Promise<void>;
  shouldRefresh?(response: PollResponse): boolean;
  onEvents?(response: PollResponse): Promise<void>;
  /**
   * Narrow a page before anything applies it (HS2-44YMZ1): the legacy stream drops the ticket
   * events the project's tickets channel already delivered. An overflow page is never narrowed.
   */
  filterEvents?(response: PollResponse): PollResponse;
  /**
   * Continuity was (re)established without a replayable gap: the first handshake, a fresh
   * handshake after an outage, or an overflowed replay. Event-driven state that is not
   * ticket rows (pending permissions, drive connections) reconciles here instead of on a
   * timer (HS2-NKCXW4). Never called for a failed request, so an error cannot loop it. `cursor` is
   * the replay position continuity was established at (HS2-SQKJYG).
   */
  onResync?(reason: ProjectChangeResync, cursor: number): Promise<void> | void;
  onError?(reason: unknown): void;
  retryMs?: number;
  maxRetryMs?: number;
  wait?: (milliseconds: number, signal: AbortSignal) => Promise<void>;
  /** An explicit retry request (a tab click, the network coming back) that cuts a backoff short (HS2-ZTAJ1R). */
  wake?: ProjectChangeWake;
}

/**
 * A wake for one change stream (HS2-ZTAJ1R). A wake during a backoff sleep or a replay window ends
 * it and resets the delay to its first step, so a stream that is down retries at once. A live stream
 * ignores it: a wake never adds a timer or a request of its own.
 */
export interface ProjectChangeWake {
  subscribe(listener: () => void): () => void;
}

/** A wake source its owner triggers; each stream subscribes to it. */
export function createProjectChangeWake(): ProjectChangeWake & { wake(): void } {
  const listeners = new Set<() => void>();
  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    wake() {
      for (const listener of [...listeners]) listener();
    },
  };
}

/**
 * One interruptible nap per backoff: `signal` aborts with the stream or with a wake, and `woke()`
 * tells the two apart, so a woken replay poll ends its window instead of counting as an outage.
 */
function napper(signal: AbortSignal, wake: ProjectChangeWake | undefined, reset: () => void) {
  let current: AbortController | undefined,
    woken = false;
  const stop = wake?.subscribe(() => {
    reset();
    woken = true;
    current?.abort();
  });
  signal.addEventListener(
    'abort',
    () => {
      stop?.();
      current?.abort();
    },
    { once: true },
  );
  return {
    /** A signal for one backoff sleep or replay window. */
    start(): AbortSignal {
      current = new AbortController();
      woken = false;
      if (signal.aborted) current.abort();
      return current.signal;
    },
    /** Whether the last nap ended by a wake rather than its timeout or the stream stopping. */
    woke: () => woken && !signal.aborted,
  };
}

/** Why a change stream asked its owner to reconcile event-driven state. */
export type ProjectChangeResync = 'initial' | 'reconnect' | 'overflow';
export type ProjectChangeResume = Partial<Pick<PollResponse, 'cursor' | 'epoch'>>;

/** A different ring, or a legacy server whose cursor has gone backwards (HS2-BMBWF9). */
export const projectChangeCursorReset = (
  cursor: number | undefined,
  epoch: string | undefined,
  response: Pick<PollResponse, 'cursor' | 'epoch'>,
): boolean => cursor !== undefined && (epoch !== response.epoch || response.cursor < cursor);

export interface ProjectChangeStreamOptions extends Omit<ProjectChangePollOptions, 'client'> {
  client: Pick<Api, 'pollEvents'> & Partial<Pick<Api, 'changeWebSocketUrl'>>;
  openWebSocket?: (url: string) => WebSocket;
  webSocketOpenTimeoutMs?: number;
  webSocketStableMs?: number;
  now?: () => number;
}

export const containsTicketChange = (response: PollResponse): boolean =>
  response.overflow || response.events.some((event) => TICKET_CHANGE_KINDS.has(event.kind));

export const containsRepositoryChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'repository_changed' && event.id === checkoutId);

/** A background sync raised one of this checkout's ticket stores across a GitHub size limit (HS2-KKFEY5). */
export const containsRepositorySizeChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'repository_size' && event.id === checkoutId);

/** A sync changed the health state of one of this checkout's ticket stores (HS2-ADHFKZ). */
export const containsTicketStoreSyncChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'ticket_store_sync' && event.id === checkoutId);

/**
 * The project's orchestration settings changed, or a session an orchestrator started changed
 * (HS2-W27N1D). Session events are tagged with the hosting checkout, so any one is enough to read the
 * project's sessions again.
 */
export const containsOrchestrationChange = (response: PollResponse, checkoutId: string): boolean =>
  response.overflow ||
  response.events.some(
    (event) =>
      (event.kind === 'orchestration_changed' && event.id === checkoutId) || event.kind === 'orchestration_session',
  );

/** The publication state of this checkout's group registry changed (HS2-1CWD0H), or its entries did
 * (a rename or a pulled group, HS2-70JS8B): either way the group list is reread. */
export const containsGroupRegistrySyncChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some(
    (event) =>
      (event.kind === 'group_registry_sync' || event.kind === 'group_registry_changed') && event.id === checkoutId,
  );

/** The checkout's milestone registry or effective time zone changed (HS2-S39PG2). */
export function containsMilestonesChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestones_changed' && event.id === checkoutId);
}

/** The checkout's automation rules or Group new tickets switch changed (HS2-PV2F9H). */
export function containsAutomationChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'automation_changed' && event.id === checkoutId);
}

/** A local orchestration gate changed the checkout's milestone risk (HS2-FVRRQ4). */
export function containsMilestoneRiskChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestone_risk_changed' && event.id === checkoutId);
}

/** A publication status changed for this checkout's milestone registry (HS2-BXKWB4). */
export function containsMilestoneRegistrySyncChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestone_registry_sync' && event.id === checkoutId);
}

const abortableWait = (milliseconds: number, signal: AbortSignal): Promise<void> =>
  new Promise((resolve) => {
    const timeout = globalThis.setTimeout(resolve, milliseconds);
    signal.addEventListener(
      'abort',
      () => {
        globalThis.clearTimeout(timeout);
        resolve();
      },
      { once: true },
    );
  });

const wasAborted = (signal: AbortSignal): boolean => signal.aborted;

const resync = async (options: ProjectChangePollOptions, reason: ProjectChangeResync, cursor: number) => {
  try {
    await options.onResync?.(reason, cursor);
  } catch (error) {
    options.onError?.(error);
  }
};

/**
 * Where a change transport hands what it read (HS2-SH9179). The transport owns the network side:
 * handshake, WebSocket, JSON validation, cursor gap checks, replay, and backoff. The sink owns
 * what the application does with it. Each call is awaited before the transport reads further, so
 * a sink controls back-pressure and per-project ordering.
 */
export interface ProjectChangeSink {
  /** Continuity was (re)established; `cursor` is the replay position at that moment. */
  resync(reason: ProjectChangeResync, cursor: number, epoch?: string): Promise<void>;
  /** A replayed or live page; `forceRefresh` reconciles ticket state even without ticket events. */
  deliver(response: PollResponse, forceRefresh: boolean): Promise<void>;
}

export interface ProjectChangeTransportOptions {
  client: Pick<Api, 'pollEvents'> & Partial<Pick<Api, 'changeWebSocketUrl'>>;
  sink: ProjectChangeSink;
  onError?(reason: unknown): void;
  retryMs?: number;
  maxRetryMs?: number;
  wait?: (milliseconds: number, signal: AbortSignal) => Promise<void>;
  openWebSocket?: (url: string) => WebSocket;
  webSocketOpenTimeoutMs?: number;
  /**
   * How long a socket must stay open and caught up before its loss counts as a fresh
   * disconnect rather than another failure (HS2-CNWHW3). Without it the retry delay, which is
   * also the replay long-poll's timeout, only reset when an event arrived, so a quiet project's
   * every reconnect (a server restart, a dev rebuild) grew it toward `maxRetryMs`, and all open
   * projects then held 30 s replay polls at once, enough to fill a browser's six HTTP/1.1
   * connections to the dev origin. A socket that drops sooner keeps backing off, so a server that
   * accepts and immediately closes cannot drive a tight reconnect loop.
   */
  webSocketStableMs?: number;
  now?: () => number;
  /**
   * Resume another owner's last acknowledged position, including its ring epoch. With an
   * undefined cursor, a fresh handshake reconciles as a reconnect.
   */
  resume?: ProjectChangeResume;
  /** Cuts a backoff short and resets it (HS2-ZTAJ1R). */
  wake?: ProjectChangeWake;
}

/**
 * The main-thread half of a change stream: turns transport output into resync, event, barrier,
 * and refresh calls in the same order the original single-function stream made them.
 */
export function createProjectChangeConsumer(options: ProjectChangePollOptions, signal: AbortSignal): ProjectChangeSink {
  return {
    resync: (reason, cursor) => resync(options, reason, cursor),
    deliver: async (page, forceRefresh) => {
      if (wasAborted(signal)) return;
      const response = page.overflow || !options.filterEvents ? page : options.filterEvents(page);
      if (response.overflow) await resync(options, 'overflow', response.cursor);
      if (wasAborted(signal)) return;
      if (response.events.length && options.onEvents)
        await options.onEvents(response).catch((reason: unknown) => {
          options.onError?.(reason);
        });
      const candidate = forceRefresh || containsTicketChange(response);
      if (!candidate) return;
      await options.beforeRefresh?.().catch((reason: unknown) => {
        options.onError?.(reason);
      });
      if (wasAborted(signal)) return;
      const reconcile = forceRefresh || (options.shouldRefresh?.(response) ?? containsTicketChange(response));
      if (reconcile)
        await options.refresh().catch((reason: unknown) => {
          options.onError?.(reason);
        });
    },
  };
}

/** Double the current retry delay within this transport's configured limits. */
function nextRetryDelay(delay: number, retryMs: number, maxRetryMs: number): number {
  return Math.min(Math.max(delay * 2, retryMs), maxRetryMs);
}

/** Run one replay-safe long-poll transport until `signal` aborts. */
export function runProjectChangePollTransport(options: ProjectChangeTransportOptions, signal: AbortSignal): void {
  const wait = options.wait ?? abortableWait;
  const retryMs = options.retryMs ?? 500;
  const maxRetryMs = options.maxRetryMs ?? 30_000;
  const { sink } = options;
  void (async () => {
    let cursor: number | undefined = options.resume?.cursor;
    let epoch = options.resume?.epoch;
    let reconnecting = options.resume !== undefined && options.resume.cursor === undefined;
    let retryDelay = retryMs;
    const nap = napper(signal, options.wake, () => {
      retryDelay = retryMs;
    });
    for (;;) {
      let response: PollResponse;
      try {
        response = await options.client.pollEvents(cursor, signal);
      } catch (reason) {
        if (wasAborted(signal)) return;
        options.onError?.(reason);
        // A failure is not itself a ticket invalidation. In particular, an older
        // server may not implement polling at all. Remember the outage and
        // reconcile once polling successfully reconnects instead of re-rendering
        // the workspace on every retry.
        reconnecting = true;
        cursor = undefined;
        await wait(retryDelay, nap.start());
        if (!nap.woke()) retryDelay = nextRetryDelay(retryDelay, retryMs, maxRetryMs);
        if (wasAborted(signal)) return;
        continue;
      }
      if (signal.aborted) return;
      retryDelay = retryMs;
      const handshake = cursor === undefined;
      const reset = projectChangeCursorReset(cursor, epoch, response);
      cursor = response.cursor;
      epoch = response.epoch;
      if (handshake) {
        await sink.resync(reconnecting ? 'reconnect' : 'initial', cursor, epoch);
        if (wasAborted(signal)) return;
        // A handshake's own page is not replay: only an outage forces the reconcile.
        if (reconnecting) await sink.deliver({ ...response, events: [], overflow: false }, true);
      } else await sink.deliver(reset ? { ...response, overflow: true } : response, reset);
      reconnecting = false;
      if (wasAborted(signal)) return;
    }
  })();
}

const changeEventFromMessage = async (data: unknown): Promise<ChangeEvent> => {
  const text =
    typeof data === 'string'
      ? data
      : data instanceof Blob
        ? await data.text()
        : data instanceof ArrayBuffer
          ? new TextDecoder().decode(data)
          : ArrayBuffer.isView(data)
            ? new TextDecoder().decode(data)
            : '';
  const parsed: unknown = JSON.parse(text);
  if (!parsed || typeof parsed !== 'object') throw new Error('Unsupported project change WebSocket payload.');
  const event = parsed as Partial<ChangeEvent>;
  if (
    typeof event.kind !== 'string' ||
    typeof event.store !== 'string' ||
    typeof event.id !== 'string' ||
    typeof event.slug !== 'string'
  )
    throw new Error('Unsupported project change WebSocket payload.');
  if (event.cursor !== undefined && (!Number.isSafeInteger(event.cursor) || event.cursor < 0))
    throw new Error('Invalid project change WebSocket cursor.');
  return event as ChangeEvent;
};

/**
 * Run the browser's WebSocket-first project change transport until `signal` aborts. A short poll handshake obtains the
 * replay cursor before the socket opens; another zero-wait poll after `open` closes the subscribe
 * race. Disconnects replay through long-poll before a bounded-backoff reconnect, so older servers
 * and environments that reject upgrades retain the complete long-poll behavior.
 */
export function runProjectChangeTransport(options: ProjectChangeTransportOptions, signal: AbortSignal): void {
  if (!options.client.changeWebSocketUrl || (!options.openWebSocket && typeof WebSocket === 'undefined')) {
    runProjectChangePollTransport(options, signal);
    return;
  }
  const controller = { signal },
    { sink } = options,
    wait = options.wait ?? abortableWait,
    retryMs = options.retryMs ?? 500,
    maxRetryMs = options.maxRetryMs ?? 30_000,
    openTimeoutMs = options.webSocketOpenTimeoutMs ?? 2_000,
    stableMs = options.webSocketStableMs ?? 10_000,
    now = options.now ?? Date.now;
  const openSocket = options.openWebSocket ?? ((url: string) => new WebSocket(url));

  void (async () => {
    let cursor: number | undefined = options.resume?.cursor,
      epoch = options.resume?.epoch,
      reconnecting = options.resume !== undefined,
      rebuildAfterOverflow = false,
      retryDelay = retryMs,
      overflowDelay = retryMs;
    const nap = napper(controller.signal, options.wake, () => {
      retryDelay = retryMs;
    });
    const consume = async (response: PollResponse, forceRefresh = false) => {
      if (wasAborted(controller.signal)) return;
      await sink.deliver(response, forceRefresh);
    };
    const consumeReplay = async (response: PollResponse) => {
      if (wasAborted(controller.signal)) return false;
      const reset = projectChangeCursorReset(cursor, epoch, response);
      cursor = response.cursor;
      epoch = response.epoch;
      await consume(reset ? { ...response, overflow: true } : response, reset);
      return reset;
    };
    const consumeLive = (event: ChangeEvent) =>
      consume({ cursor: cursor!, events: [event], overflow: false, ...(epoch === undefined ? {} : { epoch }) });
    const poll = async (since: number | undefined, timeoutMs?: number, signal = controller.signal) =>
      options.client.pollEvents(since, signal, timeoutMs);

    for (;;) {
      if (wasAborted(controller.signal)) return;
      if (cursor === undefined) {
        try {
          const handshake = await poll(undefined);
          if (wasAborted(controller.signal)) return;
          cursor = handshake.cursor;
          epoch = handshake.epoch;
          if (rebuildAfterOverflow) {
            await consume({ ...handshake, overflow: true }, true);
            rebuildAfterOverflow = false;
          } else {
            await sink.resync(reconnecting ? 'reconnect' : 'initial', cursor, epoch);
            if (wasAborted(controller.signal)) return;
            if (reconnecting) await consume(handshake, true);
          }
          reconnecting = false;
          retryDelay = retryMs;
        } catch (reason) {
          if (wasAborted(controller.signal)) return;
          options.onError?.(reason);
          if (rebuildAfterOverflow) cursor = undefined;
          reconnecting = true;
          await wait(retryDelay, nap.start());
          if (!nap.woke()) retryDelay = nextRetryDelay(retryDelay, retryMs, maxRetryMs);
        }
        continue;
      }

      let liveSince: number | undefined;
      const outcome = await new Promise<{ reason: unknown; overflowed: boolean; reopen: boolean }>((resolve) => {
        let activeSocket: WebSocket | undefined,
          ready = false,
          settled = false,
          failed = false,
          failure: unknown,
          overflowed = false,
          reopen = false;
        const queued: unknown[] = [];
        let processing = Promise.resolve();
        const finish = () => {
          if (settled) return;
          settled = true;
          globalThis.clearTimeout(openTimer);
          controller.signal.removeEventListener('abort', abort);
          void processing.finally(() => {
            resolve({ reason: failure, overflowed, reopen });
          });
        };
        const fail = (reason: unknown) => {
          if (failed || overflowed) return;
          failed = true;
          // Pending catch-up can report session loss after socket close starts finish().
          failure = reason;
          options.onError?.(reason);
          const shouldClose = activeSocket?.readyState === 0 || activeSocket?.readyState === 1;
          finish();
          if (shouldClose) activeSocket?.close();
        };
        const accept = async (raw: unknown) => {
          if (overflowed) return;
          const event = await changeEventFromMessage(raw);
          if (event.cursor === undefined) {
            if (event.kind !== 'announce') throw new Error('Project change WebSocket event is not replayable.');
            await consumeLive(event);
            return;
          }
          if (event.cursor <= cursor!) return;
          if (event.cursor !== cursor! + 1)
            throw new Error(`Project change WebSocket cursor jumped from ${cursor} to ${event.cursor}.`);
          cursor = event.cursor;
          retryDelay = retryMs;
          if (event.kind === 'withheld') return;
          await consumeLive(event);
        };
        const enqueue = (raw: unknown) => {
          processing = processing.then(() => accept(raw)).catch(fail);
        };
        const abort = () => {
          activeSocket?.close();
          finish();
        };
        const openTimer = globalThis.setTimeout(() => {
          fail(new Error('Project change WebSocket handshake timed out.'));
        }, openTimeoutMs);
        controller.signal.addEventListener('abort', abort, { once: true });
        try {
          activeSocket = openSocket(options.client.changeWebSocketUrl!());
        } catch (reason) {
          fail(reason);
          return;
        }
        activeSocket.addEventListener(
          'open',
          () => {
            globalThis.clearTimeout(openTimer);
            processing = processing
              .then(async () => {
                const catchup = await poll(cursor, 0);
                if (overflowed) return;
                const reset = await consumeReplay(catchup);
                if (settled) return;
                if (reset) {
                  // Reopen against the known ring before accepting any events queued by this socket.
                  reopen = true;
                  finish();
                  activeSocket.close();
                  return;
                }
                ready = true;
                liveSince = now();
                for (const raw of queued.splice(0)) await accept(raw);
              })
              .catch(fail);
          },
          { once: true },
        );
        activeSocket.addEventListener('message', (event) => {
          if (settled) return;
          if (event.data === 'overflow') {
            // HS2-8H4ZTX: the server has lost live events. Mark the reset even during catch-up.
            overflowed = true;
            finish();
            activeSocket.close();
          } else if (ready) enqueue(event.data);
          else queued.push(event.data);
        });
        activeSocket.addEventListener(
          'error',
          () => {
            fail(new Error('Project change WebSocket failed.'));
          },
          { once: true },
        );
        activeSocket.addEventListener(
          'close',
          () => {
            finish();
          },
          { once: true },
        );
      });
      if (wasAborted(controller.signal)) return;
      // A caught-up socket that served for a while is healthy, even if it eventually overflows.
      if (liveSince !== undefined && now() - liveSince >= stableMs) {
        retryDelay = retryMs;
        overflowDelay = retryMs;
      }
      if (outcome.overflowed) {
        rebuildAfterOverflow = true;
        cursor = undefined;
        // A fresh cursor or a few live events cannot show that the next socket will keep up (HS2-NY3V9A).
        await wait(overflowDelay, nap.start());
        overflowDelay = nap.woke() ? retryMs : nextRetryDelay(overflowDelay, retryMs, maxRetryMs);
        continue;
      }
      reconnecting = true;
      if (isProjectSessionLost(outcome.reason)) {
        cursor = undefined;
        continue;
      }
      if (!outcome.reason && !outcome.reopen) options.onError?.(new Error('Project change WebSocket closed.'));
      // HS2-Y0H2EE: use the same clock as socket stability so replay timing is testable.
      const fallbackStarted = now(),
        window = nap.start();
      try {
        // Long-poll through the whole retry window (HS2-BX4MCH). A page that returns early
        // with events is followed by another long poll for the rest of the window, so an
        // event that arrives later in it is delivered at once. Sleeping out the remainder
        // instead delayed it by up to `maxRetryMs`. Only an empty page ends the window early:
        // either the server held the poll for the whole window, or it ignored the timeout. In
        // that case the bounded wait below still rate-limits the retries.
        for (;;) {
          const replay = await poll(cursor, Math.max(0, retryDelay - (now() - fallbackStarted)), window);
          // The replay cursor is authoritative. An empty gap after a failed upgrade does not
          // invalidate ticket state; forcing a refresh here made every unsupported WebSocket
          // retry wake the entire workspace. Ticket events and overflow still reconcile through
          // consume(), while an actual poll outage falls back to the fresh-handshake path below.
          await consumeReplay(replay);
          if (wasAborted(controller.signal)) return;
          if (replay.events.length === 0 || now() - fallbackStarted >= retryDelay || window.aborted) break;
        }
      } catch (reason) {
        // A wake that ends the replay window is not an outage: keep the cursor and reconnect now.
        if (!nap.woke()) {
          options.onError?.(reason);
          cursor = undefined;
        }
      }
      if (wasAborted(controller.signal)) return;
      const remaining = nap.woke() ? 0 : Math.max(0, retryDelay - (now() - fallbackStarted));
      if (remaining) await wait(remaining, window);
      if (!nap.woke()) retryDelay = nextRetryDelay(retryDelay, retryMs, maxRetryMs);
    }
  })();
}

/**
 * Start the browser's main-thread WebSocket-first project change stream: the transport above
 * feeding the main-thread consumer. It is the default stream and the fallback whenever the
 * shared change-stream worker is disabled or unavailable (HS2-SH9179).
 */
export function startProjectChangeStream(
  options: ProjectChangeStreamOptions & Pick<ProjectChangeTransportOptions, 'resume'>,
): () => void {
  const controller = new AbortController();
  runProjectChangeTransport(
    { ...options, sink: createProjectChangeConsumer(options, controller.signal) },
    controller.signal,
  );
  return () => {
    controller.abort();
  };
}
