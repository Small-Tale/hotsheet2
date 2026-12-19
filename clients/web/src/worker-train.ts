/**
 * HS2-15VJSS: the Workers view's Release Train block in words, and the question Depart Now asks. Pure: the
 * caller passes the read time and a time formatter, so a scheduled departure is compared locally, like the
 * cadence goal's `due`, and nothing polls. The server's long poll answers once when a departure opens.
 */
import type { ConfirmationOptions } from './confirmation';
import type { WorkerTrain, WorkerTrainBlocked } from './worker-view-model';

/** Why an open departure cannot leave yet, in plain words. */
export const TRAIN_BLOCKED_TEXT: Record<WorkerTrainBlocked, string> = {
  red_tip: 'Red staged tip needs correction',
  tip_in_ci: 'Staging CI in progress',
  no_staged_work: 'No staged work yet',
};

export interface WorkerTrainLines {
  /** Departure open since …, Next departure …, Departure due since …, or Departs only on command. */
  state: string;
  /** The green staged tip a departure would promote, as a short SHA; null without one. */
  tip: string | null;
  /** The staged, unpromoted tickets the train would carry. */
  pending: string;
  /** Why the open departure waits; null when it can leave or none is open. */
  blocked: string | null;
  /** The train id of the last promotion; null before the first train. */
  last: string | null;
  /** Depart Now is offered only while no departure is open. */
  canDepart: boolean;
}

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/** A commit as its first seven characters, as Git abbreviates it. */
export function shortCommit(commit: string): string {
  return commit.slice(0, 7);
}

export function trainLines(
  train: WorkerTrain,
  nowSeconds: number,
  time: (seconds: number) => string,
): WorkerTrainLines {
  const open = train.open_departure,
    next = train.next_departure_at;
  let state: string;
  if (open) {
    state = `Departure open since ${time(open.at)}`;
    if (open.coalesced > 0) state += ` · includes ${plural(open.coalesced, 'missed departure', 'missed departures')}`;
  } else if (next !== null && nowSeconds >= next) {
    // The read predates the scheduled instant; the server's next answer opens the departure.
    state = `Departure due since ${time(next)}`;
  } else if (next !== null) state = `Next departure ${time(next)}`;
  else if (train.scheduled) state = 'No upcoming scheduled departure';
  else state = 'Departs only on command';
  return {
    state,
    tip: train.ready_commit ? shortCommit(train.ready_commit) : null,
    pending: train.pending_tickets.length ? `Pending: ${train.pending_tickets.join(', ')}` : 'No pending tickets',
    blocked: open && train.blocked ? TRAIN_BLOCKED_TEXT[train.blocked] : null,
    last: train.last_train,
    canDepart: !open,
  };
}

/** The confirmation Depart Now asks: main moves, so it names the tickets the train carries. */
export function departConfirmation(train: WorkerTrain): ConfirmationOptions {
  const pending = train.pending_tickets;
  return {
    title: 'Depart the release train now?',
    message: pending.length
      ? `Main advances to the newest green staged tip once the integrator promotes it, carrying ${pending.join(', ')}. Tickets still in CI or red wait for the next train.`
      : 'No staged work is pending. The departure stays open and the train leaves with the first green staged tip.',
    confirmLabel: 'Depart Now',
  };
}
