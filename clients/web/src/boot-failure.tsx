/**
 * Boot failure handling (HS2-C10P75). A fresh page must never be left on a blank `#app` or on the
 * launch screen when the application cannot start.
 *
 * Two layers act only before the application's first render:
 * - `index.html`'s inline boot guard covers the window before this bundle runs: a failed entry
 *   module or an error while the module graph evaluates turns the launch screen into its static
 *   failure phase (Kerf has not loaded then).
 * - Once the entry runs, `captureBootFailures` releases that guard and takes over: a rejected start,
 *   or an uncaught error or rejection while the launch screen is still shown, replaces `#app` with
 *   the Kerf `BootFailureScreen` and logs the cause, so browser gates and users can name it.
 *
 * A failure screen shown for an early error does not stop the start: if the application still mounts,
 * its first render replaces the screen.
 */

import { delegate, toElement } from 'kerfjs';

import { BOOT_FAILURE_ACTIONS, BootFailureScreen } from './components/boot-failure-screen';

/** The inline guard `index.html` installs before any module loads. */
export interface InlineBootGuard {
  /** Stop watching and return the failure reasons recorded so far, oldest first. */
  release(): unknown[];
}

declare global {
  interface Window {
    __hotsheetBootGuard?: InlineBootGuard;
  }
}

/** A one-line description of a failure reason, for Technical Details and the console. */
export function bootFailureMessage(reason: unknown): string {
  if (reason instanceof Error) {
    const message = reason.message.trim();
    return message ? `${reason.name}: ${message}` : reason.name;
  }
  if (typeof reason === 'string') return reason.trim() || 'Unknown error';
  if (reason === undefined || reason === null) return 'Unknown error';
  const fallback = Object.prototype.toString.call(reason);
  try {
    // `undefined` for a function or symbol, which have no JSON form.
    const json: unknown = JSON.stringify(reason);
    return typeof json === 'string' ? json : fallback;
  } catch {
    return fallback;
  }
}

/** Replace `appRoot`'s children with the failure screen for `reason`. */
export function showBootFailure(appRoot: HTMLElement, reason: unknown): void {
  appRoot.replaceChildren(toElement(<BootFailureScreen message={bootFailureMessage(reason)} />));
}

export interface BootFailureCapture {
  /** Show the failure screen for a start that cannot continue, and log its cause. */
  fail(reason: unknown): void;
  /** Stop watching for early errors once the application has rendered. */
  dispose(): void;
}

/**
 * Take over boot failure handling from the inline guard. `reload` defaults to reloading the window;
 * tests pass their own.
 */
export function captureBootFailures(
  view: Window,
  reload: () => void = () => {
    view.location.reload();
  },
): BootFailureCapture {
  const document = view.document;
  const earlier = view.__hotsheetBootGuard?.release() ?? [];
  delete view.__hotsheetBootGuard;
  let disposeReload: (() => void) | undefined;

  const fail = (reason: unknown) => {
    console.error('Hot Sheet could not start (HS2-C10P75):', reason);
    const appRoot = document.querySelector<HTMLElement>('#app');
    if (!appRoot) return;
    showBootFailure(appRoot, reason);
    // Page-lifetime once shown: the screen stays until a reload or the application's first render.
    disposeReload ??= delegate(appRoot, 'click', BOOT_FAILURE_ACTIONS.reload.selector, () => {
      reload();
    });
  };
  // Only before the first render: once anything replaced the launch screen, the application (or the
  // remote pairing screen) owns its own error presentation.
  const early = (reason: unknown) => {
    if (document.querySelector('[data-launch-screen]')) fail(reason);
  };
  const onError = (event: ErrorEvent) => {
    early(event.error ?? event.message);
  };
  const onRejection = (event: PromiseRejectionEvent) => {
    early(event.reason);
  };
  view.addEventListener('error', onError);
  view.addEventListener('unhandledrejection', onRejection);
  // The inline guard already saw a failure before this entry ran: show it with the full screen.
  if (earlier.length > 0) early(earlier.at(-1));

  return {
    fail,
    dispose() {
      view.removeEventListener('error', onError);
      view.removeEventListener('unhandledrejection', onRejection);
    },
  };
}
