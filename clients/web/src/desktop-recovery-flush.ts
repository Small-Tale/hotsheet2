import { DESKTOP_RECOVERY_FLUSH_EVENT, type DesktopRecoveryFlush } from './desktop-close-contract';

/** DOM dispatch reports thrown listener errors globally; preserve them as a failed close instead. */
export function listenForDesktopRecovery(
  host: Pick<Window, 'addEventListener'>,
  capture: () => void | Promise<void>,
  options?: AddEventListenerOptions,
) {
  host.addEventListener(
    DESKTOP_RECOVERY_FLUSH_EVENT,
    (event: Event) => {
      const { detail } = event as CustomEvent<DesktopRecoveryFlush>;
      try {
        const pending = capture();
        if (pending) detail.pending?.push(pending);
      } catch {
        detail.failed = true;
      }
    },
    options,
  );
}
