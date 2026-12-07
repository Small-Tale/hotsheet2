import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { JOB_ACTIONS, JOB_OUTPUT_ACTION, JOBS_RETRY_ACTION, TICKET_JOBS_LINK_ACTION } from '../interaction-attrs/jobs';
import { jobUrl } from '../job-presentation';
import type { JobsResource } from '../jobs-resource';
import { openExternal } from '../open-external';

export function wireJobs(
  root: HTMLElement,
  lookup: (projectId: string) => JobsResource | undefined,
  showFailure?: (message: string) => void,
) {
  const scope = createScope();
  // HS2-4VK4BN: the fixed header links into its own existing scroll pane, including a modal reader.
  scope.add(
    delegate<HTMLElement>(root, 'click', TICKET_JOBS_LINK_ACTION.selector, (_event, target) => {
      const key = target.dataset.ticketJobsLink;
      if (!key) return;
      for (let parent = target.parentElement; parent && root.contains(parent); parent = parent.parentElement) {
        const region = Array.from(parent.querySelectorAll<HTMLElement>('[data-ticket-linked-jobs]')).find(
          (item) => item.dataset.ticketLinkedJobs === key,
        );
        if (!region) continue;
        region.scrollIntoView({ block: 'start' });
        region.querySelector<HTMLButtonElement>('[data-action="toggle-job"]')?.focus({ preventScroll: true });
        return;
      }
    }),
  );
  scope.add(
    delegate<HTMLElement>(root, 'click', JOBS_RETRY_ACTION.selector, (_event, target) => {
      const project = target.closest<HTMLElement>('[data-jobs-project]')?.dataset.jobsProject;
      if (project) void lookup(project)?.resync();
    }),
  );
  scope.add(
    delegateCapture<HTMLDetailsElement>(root, 'toggle', JOB_OUTPUT_ACTION.selector, (_event, target) => {
      const summary = target.closest<HTMLElement>('[data-job-id][data-job-project]');
      const id = summary?.dataset.jobId;
      const project = summary?.dataset.jobProject;
      if (!id || !project) return;
      lookup(project)?.output(id, target.open);
    }),
  );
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
        else if (name === 'cancel')
          // HS2-0NYXW7: a merged row's members follow one run; cancelling it is one request.
          void resource.act(id, name).then((error) => {
            if (error) showFailure?.(error);
          });
        else if (name === 'dismiss') {
          // HS2-0NYXW7: a merged row dismisses every Job it stands for.
          const members = summary.dataset.jobMembers?.split(' ') ?? [id];
          void (async () => {
            for (const member of members) {
              const error = await resource.act(member, name);
              if (error) {
                showFailure?.(error);
                return;
              }
            }
          })();
        } else if (name === 'open') {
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
