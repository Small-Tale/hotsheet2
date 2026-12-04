import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { JOB_ACTIONS } from '../interaction-attrs/jobs';
import { jobUrl } from '../job-presentation';
import type { JobsResource } from '../jobs-resource';
import { openExternal } from '../open-external';

export function wireJobs(
  root: HTMLElement,
  lookup: (projectId: string) => JobsResource | undefined,
  showFailure?: (message: string) => void,
) {
  const scope = createScope();
  for (const [name, action] of Object.entries(JOB_ACTIONS)) {
    scope.add(
      delegate<HTMLElement>(root, 'click', action.selector, (_event, target) => {
        const summary = target.closest<HTMLElement>('[data-job-id][data-job-project]');
        const id = summary?.dataset.jobId;
        const project = summary?.dataset.jobProject;
        if (!id || !project) return;
        const resource = lookup(project);
        if (!resource) return;
        if (name === 'toggle') resource.toggle(id);
        else if (name === 'cancel' || name === 'dismiss')
          void resource.act(id, name).then((error) => {
            if (error) showFailure?.(error);
          });
        else if (name === 'open') {
          const job = resource.state.peek().page?.jobs.find((item) => item.id === id);
          const url = job && jobUrl(job);
          if (url) openExternal(url, '_blank', 'noopener,noreferrer');
        }
      }),
    );
  }
  return () => {
    scope.dispose();
  };
}
