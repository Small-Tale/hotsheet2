/** Default replay long-poll window used by the browser and worker clients. */
export const CHANGE_POLL_DEFAULT_TIMEOUT_MS = 25_000;
/** Maximum wait accepted by native `/ws/poll` and the bridge (HS2-DETC2H). */
export const CHANGE_POLL_MAX_TIMEOUT_MS = 55_000;

/** Project-relative replay poll. The caller owns its timeout and cancellation. */
export function changePollPath(client: string, since: number | undefined, timeoutMs: number): string {
  return `/ws/poll?timeout_ms=${timeoutMs}${since === undefined ? '' : `&since=${since}`}&client=${encodeURIComponent(client)}`;
}
