import type { RemoteFreshness } from './api';

/** HS2-QFCZFM: the Repository Status popover's Remote row, as text. */
export interface RemoteFreshnessCopy {
  /** The state, e.g. "Changed since last fetch". */
  summary: string;
  /** When the last check ran or last succeeded, and why it failed; empty when never checked. */
  detail: string;
}

const unavailableCopy = {
  detached: 'No branch to compare',
  no_upstream: 'No upstream branch',
  local_upstream: 'Upstream is a local branch',
  remote_branch_missing: 'Remote branch not found',
} as const satisfies Record<NonNullable<RemoteFreshness['reason']>, string>;

/** A check time as an absolute local time (no ticking clock): today's time, or date and time. */
export function checkTime(ms: number, now: Date = new Date()): string {
  const at = new Date(ms);
  const sameDay = at.toDateString() === now.toDateString();
  return sameDay
    ? at.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
    : at.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/**
 * The Remote row's copy. A differing tip is "changed since last fetch", never "behind": the
 * check reads only the remote tip, so the ancestry is unknown until a fetch. A failure keeps
 * the last successful check's time beside its reason.
 */
export function remoteFreshnessCopy(freshness: RemoteFreshness | null | undefined, now?: Date): RemoteFreshnessCopy {
  if (!freshness) return { summary: 'Not checked', detail: '' };
  const checked = freshness.checked_at_ms == null ? '' : `Checked ${checkTime(freshness.checked_at_ms, now)}`;
  switch (freshness.state) {
    case 'current':
      return { summary: 'Matches last fetch', detail: checked };
    case 'changed':
      return { summary: 'Changed since last fetch', detail: checked };
    case 'unknown': {
      const success =
        freshness.last_success_ms == null
          ? 'never reached'
          : `last reached ${checkTime(freshness.last_success_ms, now)}`;
      return {
        summary: 'Unknown',
        detail: [`Check failed, ${success}`, freshness.error ?? ''].filter(Boolean).join(': '),
      };
    }
    case 'unchecked':
      return { summary: 'Not checked yet', detail: '' };
    case 'unavailable':
      return { summary: unavailableCopy[freshness.reason ?? 'no_upstream'], detail: checked };
  }
}
