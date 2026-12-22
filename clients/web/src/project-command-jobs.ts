import type { CommandDefinition, JobsPage, JobView } from './api';
import { jobPresentation } from './job-presentation';

/** HS2-YT619Z: only a program definition from a Job-capable host advertises this key. */
export function commandJobKey(command: CommandDefinition): string | undefined {
  return command.kind === 'shell' || command.kind === 'ai' ? undefined : command.job_key;
}

export function isProjectCommandJob(job: JobView): boolean {
  return job.kind.family === 'owned' && job.kind.name === 'project-command';
}

/** Prefer actual work in progress, then the newest retained result for this exact command. */
export function commandJobFor(command: CommandDefinition, page: JobsPage | undefined): JobView | undefined {
  const key = commandJobKey(command);
  if (key === undefined || !page) return;
  return page.jobs
    .filter((job) => job.checkout_id === page.checkout_id && isProjectCommandJob(job) && job.job_key === key)
    .sort(
      (a, b) =>
        Number(a.liveness === 'finished') - Number(b.liveness === 'finished') ||
        b.created_ms - a.created_ms ||
        b.id.localeCompare(a.id),
    )[0];
}

/** The sidebar uses the same lifecycle wording as the Job Inspector. */
export function commandJobFeedback(job: JobView | undefined, now: number) {
  if (!job) return { running: false };
  const { status, finished } = jobPresentation(job, now);
  const exit = job.outcome?.refs.exit_code;
  return {
    running: !finished,
    runningLabel: status,
    lastRun: `${status.toLowerCase()}${exit === undefined ? '' : ` (exit ${exit})`}`,
  };
}
