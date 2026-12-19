import type { JobView, TicketRow } from './api';
import { jobPresentation } from './job-presentation';
import type { JobsResourceState } from './jobs-resource';

/** HS2-4VK4BN: callers select the hosting project first; native ids alone never identify a ticket. */
export function linkedTicketJobs(
  state: JobsResourceState | undefined,
  ticket: Pick<TicketRow, 'connection_id' | 'native_id'>,
): JobView[] {
  return (
    state?.page?.jobs.filter(
      (job) => job.ticket?.connection_id === ticket.connection_id && job.ticket.native_id === ticket.native_id,
    ) ?? []
  );
}

export function ticketJobsState(
  state: JobsResourceState | undefined,
  ticket: Pick<TicketRow, 'connection_id' | 'native_id'>,
): JobsResourceState | undefined {
  const jobs = linkedTicketJobs(state, ticket);
  if (!state?.page || !jobs.length) return;
  return {
    ...state,
    page: { ...state.page, jobs, unreadable: [] },
    details: Object.fromEntries(jobs.map((job) => [job.id, state.details[job.id]])),
  };
}

/** One compact indicator describes all linked Jobs without confusing their state with a claim. */
export function ticketJobIndicator(jobs: readonly JobView[]) {
  if (!jobs.length) return;
  const ordered = [...jobs].sort((a, b) => b.created_ms - a.created_ms || b.id.localeCompare(a.id));
  const leading = ordered.find((job) => job.liveness !== 'finished') ?? ordered[0];
  if (!leading) return;
  const view = jobPresentation(leading, 0);
  return {
    leading,
    count: jobs.length,
    label: `${jobs.length} ${jobs.length === 1 ? 'Job' : 'Jobs'}: ${ordered.map((job) => `${job.title}, ${jobPresentation(job, 0).status}`).join('; ')}`,
    value: view.value,
    tone: view.tone,
  };
}
export type TicketJobIndicatorPresentation = NonNullable<ReturnType<typeof ticketJobIndicator>>;
