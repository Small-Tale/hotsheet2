import type { JobView } from './api';

export interface JobGroup {
  /** The newest member: its steps, progress, ETA, run link and details stand for the group. */
  lead: JobView;
  /** Every member, newest first; a single Job is a group of one. */
  members: JobView[];
}

/**
 * HS2-0NYXW7: per-commit CI-watch Jobs that follow the same run read as one Job. Each commit keeps
 * its own record (its gate needs that commit covered); only the list merges them. Watch Jobs group
 * by job key (provider, repository, branch and workflow), run id and attempt, and by status and
 * liveness, so a member that stops watching, or that a newer run covers alone, splits out on the
 * next snapshot. Jobs without a run id, and every other family, stay single.
 */
export function groupJobsByRun(jobs: readonly JobView[]): JobGroup[] {
  const groups = new Map<string, JobView[]>();
  for (const job of jobs) {
    // Latest values are producer-optional: a watch not yet matched to a run has neither key.
    const { run_id: run, run_attempt: attempt }: Partial<Record<string, string>> = job.latest;
    const key =
      job.kind.family === 'watch' && run
        ? JSON.stringify([job.job_key, run, attempt, job.status, job.liveness])
        : `job:${job.id}`;
    const members = groups.get(key);
    if (members) members.push(job);
    else groups.set(key, [job]);
  }
  return Array.from(groups.values(), (members) => {
    const ordered = [...members].sort((a, b) => b.created_ms - a.created_ms || b.id.localeCompare(a.id));
    return { lead: ordered[0], members: ordered };
  });
}

/** The lead's title, with the count of further commits the same run covers. */
export function jobGroupTitle(group: JobGroup): string {
  return group.members.length > 1 ? `${group.lead.title} +${group.members.length - 1}` : group.lead.title;
}

/** HS2-XNTFMT: the row group holding the selected Job, which the inspector shows. */
export function selectedJobGroup(jobs: readonly JobView[], selected: string | undefined): JobGroup | undefined {
  if (selected === undefined) return;
  return groupJobsByRun(jobs).find((group) => group.members.some((member) => member.id === selected));
}
