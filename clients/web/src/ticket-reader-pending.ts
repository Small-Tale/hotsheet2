/**
 * A ticket reader that is still loading (HS2-5P2WK0). Opening a reader waits on a fetch (a list row's
 * full ticket, or a link's search in every open project and then the ticket); the loading reader shows
 * that the click took effect. It appears only when the load is still pending after a short delay, so a
 * fast open goes straight to the real reader without a flash, and a cancelled open drops its late result.
 */
export interface PendingTicketReader {
  /** The open this state belongs to; a newer open or a cancel replaces it. */
  readonly token: number;
  /** The ticket's slug as the click knew it, shown while its record loads. */
  readonly slug: string;
  /** The project the ticket is opened in, when the click named one. */
  readonly projectName?: string;
}

export interface PendingTicketReaderOptions {
  /** Publish the loading reader to render, or `undefined` to remove it. */
  readonly publish: (pending: PendingTicketReader | undefined) => void;
  readonly schedule?: (callback: () => void, milliseconds: number) => unknown;
  readonly unschedule?: (handle: unknown) => void;
  /** How long a load may take before the loading reader appears (default 100 ms, the local-feedback budget). */
  readonly delayMs?: number;
}

export interface PendingTicketReaderController {
  /** Start an open; the returned token identifies it to `isCurrent` and `finish`. */
  begin(slug: string, projectName?: string): number;
  /** Whether this open is still wanted: not cancelled and not replaced by a newer one. */
  isCurrent(token: number): boolean;
  /** The open finished (its reader opened, or it failed or found nothing): remove its loading reader. */
  finish(token: number): void;
  /** The person dismissed the loading reader: drop the open, so its late result opens nothing. */
  cancel(): void;
}

export const PENDING_TICKET_READER_DELAY_MS = 100;

export function createPendingTicketReader({
  publish,
  schedule = (callback, milliseconds) => globalThis.setTimeout(callback, milliseconds),
  unschedule = (handle) => {
    globalThis.clearTimeout(handle as ReturnType<typeof globalThis.setTimeout>);
  },
  delayMs = PENDING_TICKET_READER_DELAY_MS,
}: PendingTicketReaderOptions): PendingTicketReaderController {
  let current = 0,
    timer: unknown,
    shown = false;
  const clear = () => {
    if (timer !== undefined) unschedule(timer);
    timer = undefined;
    if (shown) publish(undefined);
    shown = false;
  };
  return {
    begin(slug, projectName) {
      clear();
      const token = ++current;
      timer = schedule(() => {
        timer = undefined;
        if (token !== current) return;
        shown = true;
        publish({ token, slug, ...(projectName ? { projectName } : {}) });
      }, delayMs);
      return token;
    },
    isCurrent: (token) => token === current,
    finish(token) {
      if (token === current) clear();
    },
    cancel() {
      current += 1;
      clear();
    },
  };
}
