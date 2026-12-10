import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { JOB_ACTIONS, JOB_OUTPUT_ACTION, JOBS_RETRY_ACTION, TICKET_JOBS_LINK_ACTION } from '../interaction-attrs/jobs';
import { jobUrl } from '../job-presentation';
import type { JobsResource } from '../jobs-resource';
import { openExternal } from '../open-external';

/** HS2-XNTFMT: the Job the inspector shows, whose toolbar actions name no row of their own. */
export interface SelectedJobTarget {
  projectId: string;
  id: string;
  /** Every Job the selected row stands for, newest first (HS2-0NYXW7). */
  members: readonly string[];
}

export interface JobSelectionBindings {
  /** Select a Job row's Job, as a ticket row selects its ticket. */
  select: (projectId: string, id: string) => void;
  /** The selected Job, for the inspector's toolbar actions. */
  selected: () => SelectedJobTarget | undefined;
}

export function wireJobs(
  root: HTMLElement,
  lookup: (projectId: string) => JobsResource | undefined,
  showFailure?: (message: string) => void,
  selection?: JobSelectionBindings,
) {
  const scope = createScope();
  const rowJob = (target: HTMLElement) => {
    const row = target.closest<HTMLElement>('[data-job-id][data-job-project]');
    const id = row?.dataset.jobId;
    const project = row?.dataset.jobProject;
    return id && project ? { id, project } : undefined;
  };
  // HS2-XNTFMT: a Job row selects by click, Enter or Space, as a ticket row does.
  scope.add(
    delegate<HTMLElement>(root, 'click', JOB_ACTIONS.select.selector, (_event, target) => {
      const job = rowJob(target);
      if (job) selection?.select(job.project, job.id);
    }),
  );
  scope.add(
    delegate<HTMLElement>(root, 'keydown', JOB_ACTIONS.select.selector, (event, target) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'Enter' && key !== ' ') return;
      const job = rowJob(target);
      if (!job) return;
      event.preventDefault();
      selection?.select(job.project, job.id);
    }),
  );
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
        region.querySelector<HTMLButtonElement>(JOB_ACTIONS.toggle.selector)?.focus({ preventScroll: true });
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
  scope.add(
    delegate<HTMLElement>(root, 'click', JOB_ACTIONS.toggle.selector, (_event, target) => {
      const job = rowJob(target);
      if (job) lookup(job.project)?.toggle(job.id);
    }),
  );
  // A ticket's expanded linked Job acts on its own row; the Job Inspector's toolbar on the selected Job.
  const actionTarget = (target: HTMLElement): SelectedJobTarget | undefined => {
    const row = target.closest<HTMLElement>('[data-component="job-summary"]');
    const id = row?.dataset.jobId;
    const projectId = row?.dataset.jobProject;
    if (row && id && projectId) return { projectId, id, members: row.dataset.jobMembers?.split(' ') ?? [id] };
    return selection?.selected();
  };
  for (const name of ['cancel', 'stopWatching', 'dismiss', 'open'] as const) {
    scope.add(
      delegate<HTMLElement>(root, 'click', JOB_ACTIONS[name].selector, (_event, target) => {
        const selected = actionTarget(target);
        if (!selected) return;
        const { id, projectId: project } = selected;
        const resource = lookup(project);
        if (!resource) return;
        if (name === 'cancel')
          // HS2-0NYXW7: a merged row's members follow one run; cancelling it is one request.
          void resource.act(id, name).then((error) => {
            if (error) showFailure?.(error);
          });
        else if (name === 'dismiss' || name === 'stopWatching') {
          // HS2-0NYXW7: a merged row dismisses every Job it stands for. HS2-R31A38: each member
          // watches the run for its own commit, so each one stops watching.
          const members = selected.members;
          void (async () => {
            for (const member of members) {
              const error = await resource.act(member, name);
              if (error) {
                showFailure?.(error);
                return;
              }
            }
          })();
        } else {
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
