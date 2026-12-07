import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { ProgressRing } from '@kerfjs/ui/progress-ring';
import { Row } from '@kerfjs/ui/row';
import { SummaryRow } from '@kerfjs/ui/summary-row';
import { Text } from '@kerfjs/ui/text';
import { ChevronDown, ChevronRight, ExternalLink, Square, X } from 'lucide';

import type { JobView } from '../api';
import { JOB_ACTIONS, JOB_OUTPUT_ACTION } from '../interaction-attrs/jobs';
import { jobGroupTitle } from '../job-groups';
import { jobDetailFields, jobPresentation, jobStepProgress, jobStepRows, jobUrl } from '../job-presentation';
import type { JobDetailsState } from '../jobs-resource';

export interface JobSummaryProps {
  projectId: string;
  job: JobView;
  now: number;
  details?: JobDetailsState;
  presentation?: 'row' | 'card';
  /** HS2-0NYXW7: every Job this row stands for, newest (this `job`) first, when one CI run covers several. */
  members?: readonly JobView[];
}

/** HS2-JR20NM: a Job is a static group, never a selectable or draggable ticket. */
export function JobSummary({ projectId, job, now, details, presentation = 'row', members = [job] }: JobSummaryProps) {
  const view = jobPresentation(job, now);
  const title = jobGroupTitle({ lead: job, members: [...members] });
  // A merged row names every commit it covers to assistive technology and in its tooltip.
  const covered = members.map((member) => member.title).join(', ');
  const expanded = details?.expanded ?? false;
  // Feed entries written so far; `seq` starts at 1, so no feed read is needed to count them.
  const outputLines = Math.max(0, job.feed.next_seq - 1);
  const attributes = {
    'data-job-id': job.id,
    'data-job-project': projectId,
    ...(members.length > 1 ? { 'data-job-members': members.map((member) => member.id).join(' ') } : {}),
  };
  const stateLabel = [view.status, view.percent, view.eta].filter(Boolean).join(' · ');
  const spokenState = [view.status, view.percentLabel, view.eta].filter(Boolean).join(' · ');
  return (
    <section data-component="job-summary" data-key={`job:${projectId}:${job.id}`} {...attributes}>
      <SummaryRow
        semanticRole="group"
        ariaLabel={`${covered}: ${spokenState}`}
        presentation={presentation}
        listEdge="only"
        // HS2-JR20NM: leave room for the compact control in WebKit's nested clamp.
        // Text below owns the one-line title; this budget does not add title lines.
        titleLines={4}
        title={
          <Row gap="xs" vAlign="middle">
            <ProgressRing
              size="small"
              label={`${title} progress`}
              value={view.value}
              valueText={spokenState}
              tone={view.tone}
            />
            <List flex gap="none">
              <Text variant="span" wrap="truncate" title={covered} data-job-title="true">
                {job.title}
              </Text>
            </List>
            {members.length > 1 && (
              // HS2-0NYXW7: outside the truncating title, so the merge stays visible in a narrow card.
              <Badge tone="neutral" appearance="quiet" size="compact" rootAttributes={{ 'data-job-more': '' }}>
                {`+${members.length - 1}`}
              </Badge>
            )}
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
          </Row>
        }
        // HS2-HN4TZJ: the state text sits on the metadata line below the title, as ticket summaries
        // carry their status, so a narrow card never squeezes the title to its first letter.
        metadata={
          <Text variant="span" size="compact" tone="quiet" data-job-state="true">
            {stateLabel}
          </Text>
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
          {Boolean(job.cancel_failure) && (
            <Text variant="p" tone="danger" role="alert" wrap="anywhere">
              {job.cancel_failure}
            </Text>
          )}
          {jobStepRows(job.steps).map(({ step, label }) => {
            const progress = jobStepProgress(step);
            return (
              <ProgressBar
                rootAttributes={{ 'data-key': `step:${step.id}` }}
                label={label}
                showValue
                size="compact"
                value={progress.indeterminate && job.liveness === 'live' ? undefined : progress.fraction}
                valueText={
                  step.total != null && step.done != null
                    ? `${step.done}/${step.total}${step.unit ? ` ${step.unit}` : ''} · ${step.status}`
                    : step.status
                }
                tone={step.status === 'failed' ? 'danger' : step.status === 'succeeded' ? 'success' : 'brand'}
              />
            );
          })}
          {jobDetailFields(job).map(({ key, label, value }) => (
            <Text variant="p" size="compact" wrap="anywhere" data-key={`latest:${key}`}>
              {label}: {value}
            </Text>
          ))}
          {outputLines > 0 && (
            // HS2-JYXWZ1: collapsed by default and absent when the Job never wrote output (CI watches);
            // the bounded feed tail loads only while it is open.
            <Disclosure
              size="compact"
              title={
                <Text variant="span" tone="quiet">
                  Output
                </Text>
              }
              detail={`${outputLines} ${outputLines === 1 ? 'line' : 'lines'}`}
              open={details?.outputOpen ?? false}
              toggleAction={JOB_OUTPUT_ACTION.value}
              rootAttributes={{ 'data-job-output': job.id }}
            >
              <List gap="none" landmark="group" ariaLabel={`${title} Output`}>
                {details?.loading && !details.feed && (
                  <Text variant="p" size="compact" tone="quiet" role="status">
                    Loading output…
                  </Text>
                )}
                {Boolean(details?.error) && (
                  <Text variant="p" size="compact" tone="danger" role="alert" wrap="anywhere">
                    {details?.error}
                  </Text>
                )}
                {details?.feed && (details.feed.gap || (details.feed.entries[0]?.seq ?? 0) > 1) && (
                  <Text variant="p" size="compact" tone="quiet">
                    Earlier output omitted
                  </Text>
                )}
                {details?.feed?.entries.map((entry) => (
                  <Text
                    variant="p"
                    size="compact"
                    font="monospace"
                    wrap="anywhere"
                    tone={entry.stream === 'err' ? 'danger' : 'default'}
                    data-key={`feed:${entry.seq}`}
                  >
                    {entry.text}
                  </Text>
                ))}
              </List>
            </Disclosure>
          )}
        </List>
      )}
    </section>
  );
}
