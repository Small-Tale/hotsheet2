import { type JobGroup, selectedJobGroup } from './job-groups';
import type { JobDetailsState, JobsResourceState } from './jobs-resource';

/** HS2-XNTFMT: the Job the inspector shows, with the row group it belongs to. */
export interface SelectedJob {
  projectId: string;
  group: JobGroup;
  details?: JobDetailsState;
}

/**
 * The selected Job across the projects' Jobs states, the preferred (current) project first. Selecting
 * a Job clears every other project's, so at most one holds a selection in practice.
 */
export function findSelectedJob(
  states: Readonly<Partial<Record<string, JobsResourceState>>>,
  preferred?: string,
): SelectedJob | undefined {
  const ids = Object.keys(states).sort((a, b) => Number(b === preferred) - Number(a === preferred));
  for (const projectId of ids) {
    const state = states[projectId];
    const group = state?.page && selectedJobGroup(state.page.jobs, state.selected);
    if (group) return { projectId, group, details: state.selected ? state.details[state.selected] : undefined };
  }
}
