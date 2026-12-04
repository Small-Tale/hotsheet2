import type { Project } from './interactions/types';
import type { JobsResourceState } from './jobs-resource';
import { parseRemoteProjectId } from './remote-projects/identity';

/** HS2-3Y8HQF: group mounted hosts, never native checkout/Job ids or display labels. */
export function systemJobColumns(
  projects: readonly Pick<Project, 'id' | 'name' | 'remoteHost'>[],
  states: Readonly<Partial<Record<string, JobsResourceState>>>,
  now: (projectId: string) => number,
) {
  const columns = new Map<
    string,
    {
      id: string;
      label: string;
      projects: {
        name: string;
        projectId: string;
        state: JobsResourceState;
        now: number;
      }[];
    }
  >();
  for (const project of projects) {
    const remote = parseRemoteProjectId(project.id);
    const id = remote?.bindingId ?? 'local';
    let column = columns.get(id);
    if (!column) {
      column = { id, label: remote ? project.remoteHost?.trim() || 'Remote system' : 'This Computer', projects: [] };
      columns.set(id, column);
    }
    column.projects.push({
      name: project.name,
      projectId: project.id,
      state: states[project.id] ?? { loading: true, details: {} },
      now: now(project.id),
    });
  }
  return [...columns.values()];
}
export type SystemJobColumn = ReturnType<typeof systemJobColumns>[number];
