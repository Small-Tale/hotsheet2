import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressRing } from '@kerfjs/ui/progress-ring';
import { Row } from '@kerfjs/ui/row';
import { SummaryRow } from '@kerfjs/ui/summary-row';
import { Text } from '@kerfjs/ui/text';
import { ChevronDown, ChevronRight, ExternalLink, EyeOff, Square, X } from 'lucide';

import type { JobView } from '../api';
import { JOB_ACTIONS } from '../interaction-attrs/jobs';
import { jobGroupTitle } from '../job-groups';
import { jobPresentation, jobStartAge, jobUrl } from '../job-presentation';
import { canStopWatching, type JobDetailsState } from '../jobs-resource';
import { JobDetailsBody } from './job-details-body';

export interface JobSummaryProps {
  projectId: string;
  job: JobView;
  now: number;
  presentation?: 'row' | 'card';
  /** HS2-0NYXW7: every Job this row stands for, newest (this `job`) first, when one CI run covers several. */
  members?: readonly JobView[];
  /** HS2-XNTFMT: this row's Job is the selection the inspector shows. */
  selected?: boolean;
  /**
   * False for a ticket's linked Job (HS2-4VK4BN): a static row that expands its details in place,
   * since selecting it would replace the ticket being read.
   */
  selectable?: boolean;
  /** The static row's expansion, Output and busy state. */
  details?: JobDetailsState;
}

/**
 * HS2-XNTFMT: a Job is a selectable option, as a ticket row is (reversing HS2-JR20NM's static group);
 * its details open in the inspector, never inline. It is never draggable and joins no multi-selection.
 */
export function JobSummary({
  projectId,
  job,
  now,
  presentation = 'row',
  members = [job],
  selected = false,
  selectable = true,
  details,
}: JobSummaryProps) {
  const view = jobPresentation(job, now);
  const title = jobGroupTitle({ lead: job, members: [...members] });
  // A merged row names every commit it covers to assistive technology and in its tooltip.
  const covered = members.map((member) => member.title).join(', ');
  const attributes = {
    'data-job-id': job.id,
    'data-job-project': projectId,
    ...(members.length > 1 ? { 'data-job-members': members.map((member) => member.id).join(' ') } : {}),
  };
  const stateLabel = [view.status, view.percent, view.eta].filter(Boolean).join(' · ');
  const spokenState = [view.status, view.percentLabel, view.eta].filter(Boolean).join(' · ');
  const startAge = presentation === 'card' ? jobStartAge(job, now) : undefined;
  const state = (
    <Text variant="span" size="compact" tone="quiet" data-job-state="true">
      {stateLabel}
    </Text>
  );
  const expanded = !selectable && Boolean(details?.expanded);
  return (
    <div data-component="job-summary" data-key={`job:${projectId}:${job.id}`} {...attributes}>
      <SummaryRow
        {...(selectable ? { action: JOB_ACTIONS.select.value, selected } : { semanticRole: 'group' as const })}
        ariaLabel={`${covered}: ${spokenState}${startAge ? ` · Started ${startAge.toLowerCase()}` : ''}`}
        presentation={presentation}
        listEdge="only"
        title={
          <Row gap="xs" vAlign="middle">
            <ProgressRing
              size="small"
              label={`${title} progress`}
              value={view.value}
              valueText={spokenState}
              tone={view.tone}
            />
            {/* HS2-G7YHVY: this Row fills the line, but the title only takes its own width, so the
                `+N` badge follows the title text and the card's right edge stays free. A long title
                shrinks with an ellipsis (`truncate` sets min-width 0) while the badge keeps its width. */}
            <Row flex gap="xs" vAlign="middle">
              <Text variant="span" wrap="truncate" title={covered} data-job-title="true">
                {job.title}
              </Text>
              {members.length > 1 && (
                // HS2-0NYXW7: outside the truncating title, so the merge stays visible in a narrow card.
                <Badge tone="neutral" appearance="quiet" size="compact" rootAttributes={{ 'data-job-more': '' }}>
                  {`+${members.length - 1}`}
                </Badge>
              )}
            </Row>
            {!selectable && (
              <Button
                size="compact"
                emphasis="plain"
                expanded={expanded}
                action={JOB_ACTIONS.toggle.value}
                ariaLabel={`${expanded ? 'Collapse' : 'Expand'} ${title}`}
                focusRingInset
                icon={
                  <LucideIcon
                    name={expanded ? 'chevron-down' : 'chevron-right'}
                    icon={expanded ? ChevronDown : ChevronRight}
                  />
                }
              />
            )}
          </Row>
        }
        // HS2-HN4TZJ: the state text sits on the metadata line below the title, as ticket summaries
        // carry their status, so a narrow card never squeezes the title to its first letter.
        metadata={
          startAge ? (
            <Row flex hAlign="full" vAlign="baseline" wrap gap="xs">
              {state}
              <Text variant="span" size="compact" tone="quiet" wrap="nowrap" data-job-start-age="true">
                {startAge}
              </Text>
            </Row>
          ) : (
            state
          )
        }
      />
      {expanded && (
        <List gap="xs" landmark="group" ariaLabel={`${title} Details`}>
          <Row gap="xs" wrap>
            {job.capabilities.cancel && !view.finished && (
              <Button
                size="compact"
                emphasis="plain"
                disabled={details?.busy || job.cancel_requested_ms != null}
                action={JOB_ACTIONS.cancel.value}
                ariaLabel={`Cancel ${title}`}
                icon={<LucideIcon name="square" icon={Square} />}
              />
            )}
            {/* HS2-R31A38: every unfinished watch Job can stop watching; its CI run keeps going. */}
            {canStopWatching(job) && (
              <Button
                size="compact"
                emphasis="plain"
                disabled={details?.busy || job.stop_watching_requested_ms != null}
                action={JOB_ACTIONS.stopWatching.value}
                ariaLabel={`Stop Watching ${title}`}
                icon={<LucideIcon name="eye-off" icon={EyeOff} />}
              />
            )}
            {Boolean(jobUrl(job)) && (
              <Button
                size="compact"
                emphasis="plain"
                action={JOB_ACTIONS.open.value}
                ariaLabel={`Open ${title}`}
                icon={<LucideIcon name="external-link" icon={ExternalLink} />}
              />
            )}
            {view.finished && (
              <Button
                size="compact"
                emphasis="plain"
                disabled={details?.busy}
                action={JOB_ACTIONS.dismiss.value}
                ariaLabel={`Dismiss ${title}`}
                icon={<LucideIcon name="x" icon={X} />}
              />
            )}
          </Row>
          <JobDetailsBody job={job} members={members} title={title} details={details} />
        </List>
      )}
    </div>
  );
}
