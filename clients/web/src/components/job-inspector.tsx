import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { ToolbarButton, ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ExternalLink, EyeOff, Square, X } from 'lucide';

import { JOB_ACTIONS } from '../interaction-attrs/jobs';
import { type JobGroup, jobGroupTitle } from '../job-groups';
import { jobPresentation, jobUrl } from '../job-presentation';
import { canStopWatching, type JobDetailsState } from '../jobs-resource';
import { JobDetailsBody } from './job-details-body';
import { inspectorToggle, type SidebarPanelParts } from './sidebar-panel';

export interface JobInspectorOptions {
  projectId: string;
  now: number;
  details?: JobDetailsState;
}

/**
 * HS2-XNTFMT: a selected Job's details in the right rail, where a selected ticket's reader goes; on a
 * phone the shell pushes it as a page with Back. Every block (heading, state, bars, fields) keeps the
 * shared block-content inset inside the List's control inset, so the step bars line up with the text.
 */
export function jobInspectorPanel(group: JobGroup | undefined, options: JobInspectorOptions): SidebarPanelParts {
  const label = 'Job Inspector',
    toolbar = { label: 'Job Inspector Toolbar', dividerSides: '' as const },
    toggle = inspectorToggle(label);
  if (!group)
    return {
      label,
      toolbar,
      toggle,
      content: (
        <List fill hAlign="center" vAlign="middle">
          <EmptyState title="Select a Job to See Its Details" />
        </List>
      ),
      pane: {},
    };
  const { lead: job, members } = group;
  const { projectId, now, details } = options;
  const view = jobPresentation(job, now);
  const title = jobGroupTitle(group);
  const stateLabel = [view.status, view.percent, view.eta].filter(Boolean).join(' · ');
  return {
    label,
    toggle,
    toolbar: {
      ...toolbar,
      leading: (
        <ToolbarControlGroup label="Job Actions">
          {job.capabilities.cancel && !view.finished && (
            <ToolbarButton
              action={JOB_ACTIONS.cancel.value}
              ariaLabel={`Cancel ${title}`}
              disabled={details?.busy || job.cancel_requested_ms != null}
              icon={<LucideIcon icon={Square} name="square" />}
            />
          )}
          {/* HS2-R31A38: every unfinished watch Job can stop watching; its CI run keeps going. */}
          {canStopWatching(job) && (
            <ToolbarButton
              action={JOB_ACTIONS.stopWatching.value}
              ariaLabel={`Stop Watching ${title}`}
              disabled={details?.busy || job.stop_watching_requested_ms != null}
              icon={<LucideIcon icon={EyeOff} name="eye-off" />}
            />
          )}
          {Boolean(jobUrl(job)) && (
            <ToolbarButton
              action={JOB_ACTIONS.open.value}
              ariaLabel={`Open ${title}`}
              icon={<LucideIcon icon={ExternalLink} name="external-link" />}
            />
          )}
          {view.finished && (
            <ToolbarButton
              action={JOB_ACTIONS.dismiss.value}
              ariaLabel={`Dismiss ${title}`}
              disabled={details?.busy}
              icon={<LucideIcon icon={X} name="x" />}
            />
          )}
        </ToolbarControlGroup>
      ),
    },
    content: (
      <List
        gap="2xs"
        controlInsets="trbl"
        rootAttributes={{
          'data-job-inspector': job.id,
          'data-job-id': job.id,
          'data-job-project': projectId,
          'data-key': `job-inspector:${projectId}:${job.id}`,
        }}
      >
        <Text variant="h2" size="xlarge" weight="strong" wrap="anywhere">
          {job.title}
        </Text>
        <Text variant="p" size="compact" tone="quiet" data-job-state="true">
          {[stateLabel, members.length > 1 ? `+${members.length - 1} more` : ''].filter(Boolean).join(' · ')}
        </Text>
        <JobDetailsBody job={job} members={members} title={title} details={details} />
      </List>
    ),
    pane: {},
  };
}
