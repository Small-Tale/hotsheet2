import { signal } from 'kerfjs';

import { Api, type ChangeEvent, type JobView } from './api';
import type { Project } from './interactions/types';
import { createJobsResource, type JobsResource } from './jobs-resource';
import { parseRemoteProjectId } from './remote-projects/identity';

/** Browser identities isolate two hosts exposing the same native checkout id. */
export function createProjectJobs() {
  const resources = signal<Partial<Record<string, JobsResource>>>({});
  const paths = new Map<string, string>();
  let disposed = false;
  function drop(id: string) {
    resources.peek()[id]?.dispose();
    resources.value = Object.fromEntries(Object.entries(resources.peek()).filter(([key]) => key !== id));
    paths.delete(id);
  }
  function resourceFor(project: Pick<Project, 'id' | 'apiPath'>) {
    if (disposed) return;
    if (paths.has(project.id) && paths.get(project.id) !== project.apiPath) drop(project.id);
    let resource = resources.peek()[project.id];
    if (!resource) {
      // HS2-DYQ20F: pages and change events name the host's native checkout; request paths name
      // the browser project, which a remote tab's bridge translates (and refuses any other id).
      resource = createJobsResource(
        project.id,
        parseRemoteProjectId(project.id)?.checkoutId ?? project.id,
        new Api(project.apiPath, '', { trackBusy: false }),
        undefined,
        project.id,
      );
      paths.set(project.id, project.apiPath);
      resources.value = { ...resources.peek(), [project.id]: resource };
    }
    return resource;
  }
  return {
    resources,
    resync: (project: Pick<Project, 'id' | 'apiPath'>) => resourceFor(project)?.resync(),
    recordStarted: (project: Pick<Project, 'id' | 'apiPath'>, job: JobView) => resourceFor(project)?.recordStarted(job),
    events: (project: Pick<Project, 'id' | 'apiPath'>, events: readonly ChangeEvent[]) =>
      resourceFor(project)?.applyEvents(events),
    drop,
    dispose() {
      disposed = true;
      for (const id of Object.keys(resources.peek())) drop(id);
    },
  };
}
