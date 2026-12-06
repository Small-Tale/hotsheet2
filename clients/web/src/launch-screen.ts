/**
 * The launch screen (HS2-EXADES): `index.html` paints it inside `#app` before any script loads, so a
 * fresh launch never shows a blank page while the bundle loads or the host starts its server. The
 * first `mount()` into `#app` (the application or the remote pairing screen) replaces it.
 */

export type LaunchPhase = 'document' | 'server';

export interface LaunchPhaseCopy {
  /** The phase's position among `LAUNCH_STEPS`; the progress bar's value. */
  step: number;
  status: string;
}

/** The phases a launch can show before the application mounts; mounting is the final step. */
export const LAUNCH_STEPS = 3;

export const LAUNCH_PHASES: Readonly<Record<LaunchPhase, LaunchPhaseCopy>> = {
  // Painted by the document itself while the application bundle loads.
  document: { step: 1, status: 'Loading Hot Sheet…' },
  // The bundle runs and waits for the host's server, which a fresh launch may still be starting.
  server: { step: 2, status: 'Starting the Hot Sheet server…' },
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
