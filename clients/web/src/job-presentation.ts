import type { JobStep, JobView } from './api';

/** Hosting state is authoritative: a render clock never changes liveness or retention. */
export function jobPresentation(job: JobView, now: number) {
  const finished = job.liveness === 'finished';
  const status =
    job.liveness === 'stalled'
      ? 'Stalled'
      : job.cancel_requested_ms != null && !finished
        ? 'Cancelling'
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
  const value =
    job.progress && !job.progress.indeterminate
      ? job.progress.fraction
      : job.liveness === 'live'
        ? undefined
        : (job.progress?.fraction ?? (job.status === 'succeeded' ? 1 : 0));
  const percent = job.progress
    ? `${job.progress.indeterminate ? '≥' : ''}${Math.floor(job.progress.fraction * 100)}%`
    : undefined;
  const remaining = job.eta && !finished ? Math.max(0, Math.ceil((job.eta.finish_at_ms - now) / 60_000)) : undefined;
  const eta = remaining === undefined ? undefined : remaining === 0 ? 'ETA now' : `~${remaining}m`;
  const tone =
    job.status === 'failed' || job.status === 'lost'
      ? 'danger'
      : job.liveness === 'stalled'
        ? 'warning'
        : job.status === 'succeeded'
          ? 'success'
          : 'brand';
  return { status, value, percent, eta, tone, finished } as const;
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
