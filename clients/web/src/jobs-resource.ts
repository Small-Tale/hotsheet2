import { signal } from 'kerfjs';

import type { Api, ChangeEvent, JobFeedPage, JobsPage, JobView } from './api';
import { followSelectedRow, jobRowOf, type SelectedJobRow } from './job-groups';
import { errorText } from './json-value';
import { responseDateMs, type ServerClocks, serverClocks } from './server-clock';

export interface JobDetailsState {
  /** A ticket's linked Job row shows its details inline (HS2-4VK4BN); elsewhere selection does. */
  expanded?: boolean;
  /** HS2-JYXWZ1: the Output disclosure is open; its feed loads only then. */
  outputOpen?: boolean;
  feed?: JobFeedPage;
  loading?: boolean;
  error?: string;
  busy?: boolean;
}
export interface JobsResourceState {
  page?: JobsPage;
  loading: boolean;
  error?: string;
  details: Partial<Record<string, JobDetailsState>>;
  /**
   * HS2-XNTFMT: the Job shown in the inspector, selected like a ticket. A refresh that no longer lists
   * it clears it, as a ticket that leaves the view leaves the selection.
   */
  selected?: string;
  /**
   * HS2-DNG7BQ: the row the selection names. A refresh keeps the row selected while its members change
   * (`followSelectedRow`), and `selected` moves to that row's current lead.
   */
  selectedRow?: SelectedJobRow;
}
type Transport = Pick<Api, 'jobs' | 'jobFeed' | 'cancelJob' | 'stopWatchingJob' | 'dismissJob'>;
/**
 * HS2-JYXWZ1, HS2-XNTFMT: a feed is read only while a Job's details show (selected, or expanded in a
 * ticket) and its Output disclosure is open.
 */
const readsOutput = (state: JobsResourceState, id: string) =>
  (state.selected === id || Boolean(state.details[id]?.expanded)) && Boolean(state.details[id]?.outputOpen);

/**
 * HS2-JR20NM: one hosting checkout, refreshed only by stream invalidations and explicit actions.
 * `checkoutId` is the hosting server's native checkout id, which its pages and change events name.
 * `route` is the id request paths carry: the same for a local project, and the browser project id
 * for a remote tab, whose bridge translates it to the native id (HS2-DYQ20F).
 */
export function createJobsResource(
  projectId: string,
  checkoutId: string,
  transport: Transport,
  clocks: ServerClocks = serverClocks,
  route: string = checkoutId,
) {
  const state = signal<JobsResourceState>({ loading: false, details: {} });
  let disposed = false;
  let reading: Promise<void> | undefined;
  let again = false;
  let seen: number | undefined;
  let generation = 0;
  let acceptedStarts = 0;
  const feeds = new Map<string, Promise<void>>();
  const feedAgain = new Set<string>();
  const active = () => !disposed;
  const repeat = () => active() && again;
  function detail(id: string, patch: Partial<JobDetailsState>) {
    if (!active()) return;
    const current = state.peek();
    if (!current.details[id]) return;
    state.value = { ...current, details: { ...current.details, [id]: { ...current.details[id], ...patch } } };
  }
  function feed(id: string): Promise<void> {
    if (!active() || !readsOutput(state.peek(), id)) return Promise.resolve();
    const pending = feeds.get(id);
    if (pending) {
      feedAgain.add(id);
      // A request that lands after the loop's last check but before its cleanup is not lost.
      return pending.then(() => (feedAgain.has(id) ? feed(id) : undefined));
    }
    const operation = (async () => {
      do {
        feedAgain.delete(id);
        const current = state.peek();
        const job = current.page?.jobs.find((item) => item.id === id);
        if (!active() || !job || !readsOutput(current, id)) return;
        const epoch = generation;
        detail(id, { loading: true, error: undefined });
        try {
          // Read the current bounded tail, never an unbounded replay after a long disconnection.
          const page = await transport.jobFeed(route, id, Math.max(0, job.feed.next_seq - 101));
          if (epoch === generation && readsOutput(state.peek(), id)) detail(id, { feed: page, loading: false });
        } catch (error) {
          if (epoch === generation) detail(id, { loading: false, error: errorText(error) });
        }
      } while (active() && feedAgain.has(id));
    })().finally(() => {
      feeds.delete(id);
    });
    feeds.set(id, operation);
    return operation;
  }
  function refresh(): Promise<void> {
    if (!active()) return Promise.resolve();
    if (reading) {
      again = true;
      // A refresh that lands after the loop's last check but before its cleanup is not lost.
      return reading.then(() => (again ? refresh() : undefined));
    }
    reading = (async () => {
      do {
        again = false;
        const startsBeforeRead = acceptedStarts;
        state.value = { ...state.peek(), loading: true };
        try {
          const page = await transport.jobs(route, (response) => {
            clocks.observe(projectId, responseDateMs(response));
          });
          if (!active()) return;
          // A list read already in flight cannot erase a newly accepted POST receipt (HS2-YT619Z).
          if (startsBeforeRead !== acceptedStarts) {
            again = true;
            continue;
          }
          if (page.checkout_id !== checkoutId) throw new Error('Jobs response belongs to another checkout');
          const previous = state.peek();
          const changedEpoch = previous.page?.epoch !== page.epoch;
          if (changedEpoch) generation++;
          const details = Object.fromEntries(
            page.jobs.map((job) => {
              const old = previous.details[job.id];
              return [job.id, changedEpoch ? { expanded: old?.expanded, outputOpen: old?.outputOpen } : (old ?? {})];
            }),
          );
          const followed = previous.selectedRow ? followSelectedRow(page.jobs, previous.selectedRow) : undefined;
          const selected =
            followed?.selected ??
            (page.jobs.some((job) => job.id === previous.selected) ? previous.selected : undefined);
          const selectedRow = followed?.row ?? (selected === undefined ? undefined : jobRowOf(page.jobs, selected));
          state.value = { page, details, loading: false, selected, selectedRow };
          const next = state.peek();
          await Promise.all(page.jobs.filter((job) => readsOutput(next, job.id)).map((job) => feed(job.id)));
        } catch (error) {
          if (startsBeforeRead !== acceptedStarts) {
            again = true;
            continue;
          }
          if (active()) state.value = { ...state.peek(), loading: false, error: errorText(error) };
        }
      } while (repeat());
    })().finally(() => {
      reading = undefined;
    });
    return reading;
  }
  return {
    state,
    refresh,
    /** Accept the authoritative start receipt into the same page; events/re-read still own the next state. */
    recordStarted(job: JobView) {
      if (!active()) return;
      if (job.checkout_id !== checkoutId) throw new Error('Job belongs to another checkout');
      acceptedStarts++;
      const current = state.peek();
      const page = current.page;
      if (page) {
        const previous = page.jobs.find((item) => item.id === job.id);
        if (!previous || previous.revision < job.revision) {
          state.value = {
            ...current,
            page: { ...page, jobs: [job, ...page.jobs.filter((item) => item.id !== job.id)] },
            details: { ...current.details, [job.id]: current.details[job.id] ?? {} },
          };
        }
      }
      return refresh();
    },
    resync() {
      seen = undefined;
      return refresh();
    },
    applyEvents(events: readonly ChangeEvent[]) {
      let fresh = false;
      for (const event of events) {
        if (event.kind !== 'jobs_changed' || event.store !== checkoutId) continue;
        if (event.cursor === undefined || seen === undefined || event.cursor > seen) fresh = true;
        if (event.cursor !== undefined) seen = Math.max(seen ?? event.cursor, event.cursor);
      }
      return fresh ? refresh() : undefined;
    },
    /** HS2-XNTFMT: show `id` in the inspector, or clear the selection; an unlisted id selects nothing. */
    select(id: string | undefined) {
      const current = state.peek();
      if (!active() || current.selected === id) return;
      if (id !== undefined && !current.details[id]) return;
      const selectedRow = id === undefined || !current.page ? undefined : jobRowOf(current.page.jobs, id);
      state.value = { ...current, selected: id, selectedRow };
      if (id !== undefined) void feed(id);
    },
    /** HS2-4VK4BN: expand or collapse a ticket's linked Job row. */
    toggle(id: string) {
      const current = state.peek().details[id];
      if (!current) return;
      detail(id, { expanded: !current.expanded });
      if (!current.expanded) void feed(id);
    },
    /** HS2-JYXWZ1: the Output disclosure's native toggle; opening it reads the bounded feed tail. */
    output(id: string, open: boolean) {
      const current = state.peek().details[id];
      if (!current || Boolean(current.outputOpen) === open) return;
      detail(id, { outputOpen: open });
      if (open) void feed(id);
    },
    async act(id: string, action: 'cancel' | 'stopWatching' | 'dismiss') {
      const current = state.peek();
      const job = current.page?.jobs.find((item) => item.id === id);
      if (!active() || !job || current.details[id]?.busy) return;
      if (action === 'cancel' && (!job.capabilities.cancel || job.liveness === 'finished')) return;
      if (action === 'stopWatching' && !canStopWatching(job)) return;
      if (action === 'dismiss' && job.liveness !== 'finished') return;
      detail(id, { busy: true });
      try {
        if (action === 'cancel') await transport.cancelJob(route, id);
        else if (action === 'stopWatching') await transport.stopWatchingJob(route, id);
        else await transport.dismissJob(route, id);
        await refresh();
      } catch (error) {
        return errorText(error);
      } finally {
        detail(id, { busy: false });
      }
    },
    dispose() {
      disposed = true;
      generation++;
      state.value = { loading: false, details: {} };
      feedAgain.clear();
    },
  };
}
export type JobsResource = ReturnType<typeof createJobsResource>;

/**
 * HS2-SWRKDM: whether a ticket collection (the List and the Started column) mounts its Jobs region.
 * Jobs there are background context above the tickets, so the first read shows no placeholder: a
 * "Loading Jobs…" line that appeared and vanished moved every ticket row under an in-progress click,
 * and the press and release then landed on different rows. The region mounts once a page or an
 * error arrives; later refreshes keep the page in place. The Workers view keeps its loading line.
 */
export function collectionShowsJobs(state: JobsResourceState): boolean {
  return state.page !== undefined || Boolean(state.error);
}

/**
 * HS2-R31A38 (docs/33 §33.7): every unfinished watch Job offers Stop Watching, whatever its `cancel`
 * capability. It is a local action: the CI run or other external operation keeps going.
 */
export function canStopWatching(job: JobView): boolean {
  return job.kind.family === 'watch' && job.liveness !== 'finished';
}
