import type { JobView } from './api';
import { awaitsGithubRun } from './job-presentation';

export interface JobGroup {
  /** The newest member: its steps, progress, ETA, run link and details stand for the group. */
  lead: JobView;
  /** Every member, newest first; a single Job is a group of one. */
  members: JobView[];
}

/** A listed row: a group with the merge key its members share (HS2-DNG7BQ), which a selected row is remembered by. */
export interface KeyedJobGroup extends JobGroup {
  key: string;
}

/** The merge key of one Job: watch Jobs of one run, attempt, status and liveness share it. */
export function jobGroupKey(job: JobView): string {
  // Latest values are producer-optional: a watch not yet matched to a run has neither key.
  const { run_id: run, run_attempt: attempt }: Partial<Record<string, string>> = job.latest;
  if (awaitsGithubRun(job)) return JSON.stringify([job.job_key, null, null, job.status, job.liveness]);
  return job.kind.family === 'watch' && run
    ? JSON.stringify([job.job_key, run, attempt, job.status, job.liveness])
    : `job:${job.id}`;
}

/**
 * HS2-0NYXW7: per-commit CI-watch Jobs that follow the same run read as one Job. Each commit keeps
 * its own record (its gate needs that commit covered); only the list merges them. Watch Jobs group
 * by job key (provider, repository, branch and workflow), run id and attempt, and by status and
 * liveness, so a member that stops watching, or that a newer run covers alone, splits out on the
 * next snapshot. GitHub watches awaiting a run group by workflow and liveness. Other Jobs
 * without a run id remain separate.
 */
export function groupJobsByRun(jobs: readonly JobView[]): KeyedJobGroup[] {
  const groups = new Map<string, JobView[]>();
  for (const job of jobs) {
    const key = jobGroupKey(job);
    const members = groups.get(key);
    if (members) members.push(job);
    else groups.set(key, [job]);
  }
  return Array.from(groups).flatMap(([key, members]) => {
    const ordered = [...members].sort((a, b) => b.created_ms - a.created_ms || b.id.localeCompare(a.id)),
      [lead] = ordered;
    return lead ? [{ lead, members: ordered, key }] : [];
  });
}

/** The lead's title, with the count of further commits the same run covers. */
export function jobGroupTitle(group: JobGroup): string {
  return group.members.length > 1 ? `${group.lead.title} +${group.members.length - 1}` : group.lead.title;
}

/** HS2-DNG7BQ: the row a selection names: its merge key and its members' ids when it was last seen. */
export interface SelectedJobRow {
  key: string;
  members: string[];
}

/** The row holding Job `id` in `jobs`, as a selection remembers it. */
export function jobRowOf(jobs: readonly JobView[], id: string): SelectedJobRow | undefined {
  const group = groupJobsByRun(jobs).find((candidate) => candidate.members.some((member) => member.id === id));
  return group && { key: group.key, members: group.members.map((member) => member.id) };
}

/**
 * HS2-DNG7BQ (docs/33 §33.5): a selected merged row stays selected while its members change, and
 * the inspector shows its current lead. After a snapshot the selection follows the row that keeps
 * the remembered merge key and still holds one of its members; when none does (every member changed
 * status together), the row holding the most of its remaining members; ties go to the newer lead.
 * A member that split out is no longer the row. Returns the row's lead id and identity, or undefined
 * when none of the members is listed any more.
 */
export function followSelectedRow(
  jobs: readonly JobView[],
  row: SelectedJobRow,
): { selected: string; row: SelectedJobRow } | undefined {
  const remembered = new Set(row.members);
  const candidates = groupJobsByRun(jobs)
    .map((group) => ({ group, kept: group.members.filter((member) => remembered.has(member.id)).length }))
    .filter(({ kept }) => kept > 0);
  if (!candidates.length) return;
  const choice =
    candidates.find(({ group }) => group.key === row.key) ??
    candidates.sort(
      (a, b) =>
        b.kept - a.kept ||
        b.group.lead.created_ms - a.group.lead.created_ms ||
        b.group.lead.id.localeCompare(a.group.lead.id),
    )[0];
  if (!choice) return;
  const { group } = choice;
  return { selected: group.lead.id, row: { key: group.key, members: group.members.map((member) => member.id) } };
}

/** HS2-XNTFMT: the row group holding the selected Job, which the inspector shows. */
export function selectedJobGroup(jobs: readonly JobView[], selected: string | undefined): JobGroup | undefined {
  if (selected === undefined) return;
  return groupJobsByRun(jobs).find((group) => group.members.some((member) => member.id === selected));
}
