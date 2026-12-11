/**
 * The launch screen (HS2-EXADES): `index.html` paints it inside `#app` before any script loads, so a
 * fresh launch never shows a blank page while the bundle loads or the host starts its server. The
 * first `mount()` into `#app` (the application or the remote pairing screen) replaces it.
 */

import { ApiHttpError } from './api';
import { retryTransient } from './bounded-backoff';

export type LaunchPhase = 'document' | 'finding' | 'starting' | 'joining' | 'connecting';

export interface LaunchPhaseCopy {
  /** The phase's position among `LAUNCH_STEPS`; the progress bar's value. */
  step: number;
  status: string;
}

/** The phases a launch can show before the application mounts; mounting is the final step. */
export const LAUNCH_STEPS = 5;

export const LAUNCH_PHASES: Readonly<Record<LaunchPhase, LaunchPhaseCopy>> = {
  // Painted by the document itself while the application bundle loads.
  document: { step: 1, status: 'Loading Hot Sheet…' },
  // HS2-BMZV1D: the bridge's supervision phases (`superviseServer`), shown once one lasts past
  // the display threshold so a warm restart never flickers through them.
  finding: { step: 2, status: 'Finding the Hot Sheet server…' },
  starting: { step: 3, status: 'Starting the Hot Sheet server…' },
  // The store lock is held by a server another window or the CLI is still starting.
  joining: { step: 3, status: 'Waiting for Hot Sheet to finish starting…' },
  connecting: { step: 4, status: 'Connecting to the Hot Sheet server…' },
};

/** HS2-EVNG66: once a server phase has been shown this long, its status also names the time waited, so
 * a long start visibly progresses instead of looking stuck. */
export const LAUNCH_SLOW_PHASE_MS = 10_000;

/** How often a slow phase's waited time is updated while it shows. */
export const LAUNCH_ELAPSED_TICK_MS = 1_000;

/** The waited time in whole seconds, as `12 s` or `2 min 5 s`. */
export function formatLaunchWait(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000)),
    minutes = Math.floor(total / 60),
    seconds = total % 60;
  return minutes === 0 ? `${seconds} s` : `${minutes} min ${seconds} s`;
}

/** Show `phase` on the launch screen, if it is still in the document. With `waitedMs` at or past
 * `LAUNCH_SLOW_PHASE_MS`, the status also names how long the phase has lasted (HS2-EVNG66). */
export function showLaunchPhase(root: ParentNode, phase: LaunchPhase, waitedMs = 0): void {
  const screen = root.querySelector<HTMLElement>('[data-launch-screen]');
  if (!screen) return;
  const copy = LAUNCH_PHASES[phase];
  screen.dataset.launchPhase = phase;
  screen.querySelector('[data-launch-progress]')?.setAttribute('aria-valuenow', String(copy.step));
  const status = screen.querySelector('[data-launch-status]');
  if (status)
    status.textContent =
      waitedMs >= LAUNCH_SLOW_PHASE_MS ? `${copy.status} ${formatLaunchWait(waitedMs)}` : copy.status;
}

/** HS2-BMZV1D (choice 1A): a phase shows only once it has lasted this long, so a warm restart stays on
 * "Loading Hot Sheet…" instead of flickering through sub-second phases. */
export const LAUNCH_PHASE_THRESHOLD_MS = 300;

/** How long one long poll waits for a phase change before asking again. */
export const SERVER_START_WAIT_MS = 20_000;

const SERVER_PHASES = new Set<string>(['finding', 'starting', 'joining', 'connecting']);

export interface ServerStartWatchOptions {
  signal: AbortSignal;
  request?: typeof fetch;
  thresholdMs?: number;
  /** The clock for a slow phase's waited time; tests pass a fake. */
  now?: () => number;
  /** Shown when the bridge has no start route (a remote device, an older host). */
  fallback?: LaunchPhase;
}

/**
 * Follow the bridge's server start phases (`GET /__hotsheet/server-start`) on the launch screen until
 * `signal` aborts (the application mounted or failed) or the screen leaves the document. Each request is
 * a genuine long poll with a revision cursor; nothing polls on a fixed interval. A phase is shown only
 * after it has lasted `thresholdMs`; `idle`, `ready` and `failed` show nothing. A phase that lasts past
 * `LAUNCH_SLOW_PHASE_MS` also shows how long it has lasted, updated each second while it shows; that
 * timer only redraws the screen and never makes a request (HS2-EVNG66).
 */
export async function watchServerStartPhases(
  root: ParentNode,
  {
    signal,
    request = fetch,
    thresholdMs = LAUNCH_PHASE_THRESHOLD_MS,
    now = () => Date.now(),
    fallback = 'starting',
  }: ServerStartWatchOptions,
): Promise<void> {
  // Read through a function: the flag changes across each `await`, which narrowing cannot see.
  const stopped = () => signal.aborted;
  const screenShown = () => root.querySelector('[data-launch-screen]') !== null;
  let pending: ReturnType<typeof setTimeout> | undefined;
  // The phase last settled and when it began; a repeated answer keeps its start (HS2-EVNG66).
  let current: { phase: string; since: number } | undefined;
  // One timer at a time: the threshold, then (for a slow phase) each waited-time update.
  const show = (phase: LaunchPhase, since: number) => {
    if (stopped()) return;
    const waited = now() - since;
    showLaunchPhase(root, phase, waited);
    if (!root.querySelector('[data-launch-screen]')) return;
    const next = waited < LAUNCH_SLOW_PHASE_MS ? LAUNCH_SLOW_PHASE_MS - waited : LAUNCH_ELAPSED_TICK_MS;
    pending = setTimeout(() => {
      show(phase, since);
    }, next);
  };
  const settle = (phase: string | undefined) => {
    if (phase !== undefined && phase === current?.phase) return;
    clearTimeout(pending);
    pending = undefined;
    if (phase === undefined) {
      current = undefined;
      return;
    }
    const since = now();
    current = { phase, since };
    if (!SERVER_PHASES.has(phase)) return;
    pending = setTimeout(() => {
      show(phase as LaunchPhase, since);
    }, thresholdMs);
  };
  signal.addEventListener(
    'abort',
    () => {
      settle(undefined);
    },
    { once: true },
  );
  let after: number | undefined;
  while (!stopped() && screenShown()) {
    const query = after === undefined ? `wait_ms=0` : `after=${after}&wait_ms=${SERVER_START_WAIT_MS}`;
    let snapshot: { revision?: unknown; phase?: unknown } | null;
    try {
      const response = await retryTransient(
        async () => {
          const result = await request(`/__hotsheet/server-start?${query}`, { signal });
          if (!result.ok) throw new ApiHttpError(`server-start ${result.status}`, result.status);
          return result;
        },
        { signal, wanted: screenShown },
      );
      snapshot = (await response.json()) as typeof snapshot;
    } catch {
      if (!stopped() && screenShown()) settle(fallback);
      return;
    }
    if (stopped() || !screenShown()) break;
    if (typeof snapshot?.revision !== 'number' || typeof snapshot.phase !== 'string') {
      settle(fallback);
      return;
    }
    after = snapshot.revision;
    settle(snapshot.phase);
  }
  if (stopped()) settle(undefined);
}
