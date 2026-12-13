import type { JobStep, JobView } from './api';
import { formatRelativeTime } from './relative-time';

export function jobHasStarted(job: JobView): job is JobView & { started_ms: number } {
  return typeof job.started_ms === 'number' && Number.isFinite(job.started_ms);
}

/** HS2-WXRQCX: summary age follows the reported start, including after a Job finishes. */
export function jobStartAge(job: JobView, now: number): string | undefined {
  return jobHasStarted(job) ? formatRelativeTime(job.started_ms, now) : undefined;
}

const isGithubWatch = (job: JobView) => job.kind.family === 'watch' && job.kind.name === 'github-actions';

export function awaitsGithubRun(job: JobView): boolean {
  return isGithubWatch(job) && job.status === 'waiting' && !job.latest.run_id;
}

/** Hosting state is authoritative: a render clock never changes liveness or retention. */
export function jobPresentation(job: JobView, now: number) {
  const finished = job.liveness === 'finished';
  const status =
    job.liveness === 'stalled'
      ? 'Stalled'
      : job.cancel_requested_ms != null && !finished
        ? 'Cancelling'
        : awaitsGithubRun(job)
          ? 'Awaiting CI'
          : (
              {
                queued: 'Queued',
                running: 'Running',
                waiting: 'Waiting',
                succeeded: 'Succeeded',
                failed: 'Failed',
                cancelled: 'Cancelled',
                lost: 'Lost',
              } as const
            )[job.status];
  const estimate = estimatedJobFraction(job, now);
  const estimated = estimate !== undefined && estimate > (job.progress?.fraction ?? 0);
  const value = estimated
    ? estimate
    : job.progress && !job.progress.indeterminate
      ? job.progress.fraction
      : job.liveness === 'live'
        ? undefined
        : (job.progress?.fraction ?? (job.status === 'succeeded' ? 1 : 0));
  const percent = estimated
    ? `~${Math.floor(estimate * 100)}%`
    : job.progress
      ? `${job.progress.indeterminate ? '≥' : ''}${Math.floor(job.progress.fraction * 100)}%`
      : undefined;
  // Spoken: an estimate must never read as measured progress (HS2-GS868H).
  const percentLabel = estimated ? `estimated ${Math.floor(estimate * 100)}%` : percent;
  const hasCiEta = !isGithubWatch(job) || (job.status === 'running' && job.eta?.source === 'producer');
  const remaining =
    job.eta && !finished && hasCiEta ? Math.max(0, Math.ceil((job.eta.finish_at_ms - now) / 60_000)) : undefined;
  const eta = remaining === undefined ? undefined : remaining === 0 ? 'ETA now' : `~${remaining}m`;
  const tone =
    job.status === 'failed' || job.status === 'lost'
      ? 'danger'
      : job.liveness === 'stalled'
        ? 'warning'
        : job.status === 'succeeded'
          ? 'success'
          : 'brand';
  return { status, value, percent, percentLabel, estimated, eta, tone, finished } as const;
}

/** The estimate never reaches 100% before the producer reports an outcome. */
export const JOB_ESTIMATE_CAP = 0.95;

/**
 * HS2-GS868H: a best-guess fraction from elapsed time against the ETA, agreeing with the time
 * remaining shown beside it. Only a live running or waiting Job with an ETA gets one; queued,
 * stalled, idle and finished Jobs never imply live work they are not doing.
 */
export function estimatedJobFraction(job: JobView, now: number): number | undefined {
  if (
    job.liveness !== 'live' ||
    (job.status !== 'running' && job.status !== 'waiting') ||
    !job.eta ||
    awaitsGithubRun(job)
  )
    return;
  const start = isGithubWatch(job) ? Number(job.latest.run_started_ms) : (job.started_ms ?? job.created_ms);
  if (
    !Number.isSafeInteger(start) ||
    (isGithubWatch(job) && (job.status !== 'running' || job.eta.source !== 'producer'))
  )
    return;
  const span = job.eta.finish_at_ms - start;
  if (!(span > 0) || now <= start) return;
  return Math.min(JOB_ESTIMATE_CAP, (now - start) / span);
}

/**
 * HS2-1ZVWK0: a CI watch's run identity repeats the header status, the active step bar and the run
 * link, so the details leave it out; CLI and MCP keep it, and grouping still reads it.
 */
export const CI_RUN_IDENTITY_KEYS: ReadonlySet<string> = new Set([
  'current_step',
  'run_attempt',
  'run_head_sha',
  'run_id',
  'run_status',
  'run_started_ms',
]);

/**
 * HS2-SG75V9: the latest values a Job monitor writes while its polls fail: the retry state, when
 * the outage began (epoch ms) and the reason code of the latest failure. HS2-405WN6 adds the count
 * of failed polls the give-up bound reads; it is bookkeeping, so the details never show it.
 */
export const WATCH_OUTAGE_KEYS = {
  state: 'watch',
  since: 'unreachable_since',
  reason: 'unreachable_reason',
  polls: 'unreachable_polls',
} as const;

const OUTAGE_REASONS: Readonly<Record<string, string>> = {
  offline: 'offline',
  credentials: 'credentials refused',
  rate_limited: 'rate limited',
  server: 'server error',
};

/** Date and time, because an outage can outlast a day. */
export const jobDetailClock = (ms: number) =>
  new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });

const humanize = (key: string) => {
  const words = key.replace(/[_-]+/gu, ' ').trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
};

/**
 * Producer latest-values a reader acts on, under humanized labels rather than raw keys. HS2-SG75V9:
 * a recorded outage reads as one "Provider: unreachable since <time> (<reason>)" line in place of
 * the bare retry state, with the orchestration run's "Unreachable since" wording (HS2-7QHWHJ).
 */
export function jobDetailFields(
  job: JobView,
  clock: (ms: number) => string = jobDetailClock,
): Array<{ key: string; label: string; value: string }> {
  const since = Number(job.latest[WATCH_OUTAGE_KEYS.since]);
  const outage = Number.isSafeInteger(since) && since > 0;
  const reasonCode = job.latest[WATCH_OUTAGE_KEYS.reason];
  return Object.entries(job.latest)
    .filter(([key]) => !(job.kind.family === 'watch' && CI_RUN_IDENTITY_KEYS.has(key)))
    .filter(
      ([key]) =>
        !(
          outage &&
          (key === WATCH_OUTAGE_KEYS.since || key === WATCH_OUTAGE_KEYS.reason || key === WATCH_OUTAGE_KEYS.polls)
        ),
    )
    .map(([key, value]) => {
      if (outage && key === WATCH_OUTAGE_KEYS.state) {
        const reason = reasonCode ? (OUTAGE_REASONS[reasonCode] ?? humanize(reasonCode).toLowerCase()) : undefined;
        return {
          key,
          label: 'Provider',
          value: `unreachable since ${clock(since)}${reason ? ` (${reason})` : ''}`,
        };
      }
      return { key, label: humanize(key), value };
    });
}

export function jobUrl(job: JobView): string | undefined {
  if (!job.capabilities.open_url || !job.url) return;
  try {
    const url = new URL(job.url);
    if (url.protocol === 'https:' || url.protocol === 'http:') return url.href;
  } catch {
    /* An invalid producer URL is not an actionable link. */
  }
}

/** Flatten with path labels, keeping hierarchy understandable without an extra nested scroller. */
export function jobStepRows(
  steps: readonly JobStep[],
  parents: readonly string[] = [],
): Array<{ step: JobStep; label: string }> {
  return steps.flatMap((step) => {
    const path = [...parents, step.label];
    return [{ step, label: path.join(' / ') }, ...jobStepRows(step.children, path)];
  });
}

/** The same weighted step display contract as docs/33; this never changes producer state. */
export function jobStepProgress(step: JobStep): { fraction: number; indeterminate: boolean } {
  if (step.status === 'succeeded' || step.status === 'skipped') return { fraction: 1, indeterminate: false };
  if (step.children.length) {
    const children = step.children.map((child) => ({ weight: child.weight, progress: jobStepProgress(child) }));
    return {
      fraction:
        children.reduce((sum, child) => sum + child.weight * child.progress.fraction, 0) /
        children.reduce((sum, child) => sum + child.weight, 0),
      indeterminate: children.some((child) => child.progress.indeterminate),
    };
  }
  return step.done != null && step.total != null
    ? { fraction: step.done / step.total, indeterminate: false }
    : { fraction: 0, indeterminate: step.status === 'active' };
}
