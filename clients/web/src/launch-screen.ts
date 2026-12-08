/**
 * The launch screen (HS2-EXADES): `index.html` paints it inside `#app` before any script loads, so a
 * fresh launch never shows a blank page while the bundle loads or the host starts its server. The
 * first `mount()` into `#app` (the application or the remote pairing screen) replaces it.
 */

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
  joining: { step: 3, status: 'Waiting for another window to start the server…' },
  connecting: { step: 4, status: 'Connecting to the Hot Sheet server…' },
};

/** Show `phase` on the launch screen, if it is still in the document. */
export function showLaunchPhase(root: ParentNode, phase: LaunchPhase): void {
  const screen = root.querySelector<HTMLElement>('[data-launch-screen]');
  if (!screen) return;
  const copy = LAUNCH_PHASES[phase];
  screen.dataset.launchPhase = phase;
  screen.querySelector('[data-launch-progress]')?.setAttribute('aria-valuenow', String(copy.step));
  const status = screen.querySelector('[data-launch-status]');
  if (status) status.textContent = copy.status;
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
  /** Shown when the bridge has no start route (a remote device, an older host). */
  fallback?: LaunchPhase;
}

/**
 * Follow the bridge's server start phases (`GET /__hotsheet/server-start`) on the launch screen until
 * `signal` aborts (the application mounted or failed) or the screen leaves the document. Each request is
 * a genuine long poll with a revision cursor; nothing polls on a fixed interval. A phase is shown only
 * after it has lasted `thresholdMs`; `idle`, `ready` and `failed` show nothing.
 */
export async function watchServerStartPhases(
  root: ParentNode,
  { signal, request = fetch, thresholdMs = LAUNCH_PHASE_THRESHOLD_MS, fallback = 'starting' }: ServerStartWatchOptions,
): Promise<void> {
  // Read through a function: the flag changes across each `await`, which narrowing cannot see.
  const stopped = () => signal.aborted;
  let pending: ReturnType<typeof setTimeout> | undefined;
  const settle = (phase: string | undefined) => {
    clearTimeout(pending);
    pending = undefined;
    if (phase === undefined || !SERVER_PHASES.has(phase)) return;
    pending = setTimeout(() => {
      if (!stopped()) showLaunchPhase(root, phase as LaunchPhase);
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
  while (!stopped() && root.querySelector('[data-launch-screen]')) {
    const query = after === undefined ? `wait_ms=0` : `after=${after}&wait_ms=${SERVER_START_WAIT_MS}`;
    let snapshot: { revision?: unknown; phase?: unknown };
    try {
      const response = await request(`/__hotsheet/server-start?${query}`, { signal });
      if (!response.ok) throw new Error(`server-start ${response.status}`);
      snapshot = (await response.json()) as typeof snapshot;
    } catch {
      if (!stopped()) settle(fallback);
      return;
    }
    if (typeof snapshot.revision !== 'number' || typeof snapshot.phase !== 'string') {
      settle(fallback);
      return;
    }
    after = snapshot.revision;
    settle(snapshot.phase);
  }
  if (stopped()) settle(undefined);
}
