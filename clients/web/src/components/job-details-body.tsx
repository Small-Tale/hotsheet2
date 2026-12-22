import { Disclosure } from '@kerfjs/ui/disclosure';
import { List } from '@kerfjs/ui/list';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Text } from '@kerfjs/ui/text';

import type { JobView } from '../api';
import { JOB_OUTPUT_ACTION } from '../interaction-attrs/jobs';
import { awaitsGithubRun, jobDetailFields, jobStepProgress, jobStepRows } from '../job-presentation';
import type { JobDetailsState } from '../jobs-resource';
import { isProjectCommandJob } from '../project-command-jobs';

export interface JobDetailsBodyProps {
  job: JobView;
  /** Every Job the row stands for, newest (`job`) first (HS2-0NYXW7). */
  members: readonly JobView[];
  /** The row's title, with the merged count, for the Output group's name. */
  title: string;
  details?: JobDetailsState;
}

/**
 * HS2-XNTFMT: a Job's details (step bars, fields, merged commits and Output), shared by the Job
 * Inspector and a ticket's expanded linked Job. Each block keeps the shared block-content inset, so
 * the parent's control inset lines the bars up with the text.
 */
export function JobDetailsBody({ job, members, title, details }: JobDetailsBodyProps) {
  // Feed entries written so far; `seq` starts at 1, so no feed read is needed to count them.
  const outputLines = Math.max(0, job.feed.next_seq - 1);
  const commandOutcome = isProjectCommandJob(job) ? job.outcome : undefined;
  const exitCode = commandOutcome?.refs.exit_code;
  return (
    <>
      {Boolean(job.cancel_failure) && (
        <Text variant="p" tone="danger" role="alert" wrap="anywhere">
          {job.cancel_failure}
        </Text>
      )}
      {commandOutcome?.summary && (
        <Text
          variant="p"
          size="compact"
          wrap="anywhere"
          data-key="command-outcome-summary"
          tone={job.status === 'failed' || job.status === 'lost' ? 'danger' : 'default'}
        >
          {commandOutcome.summary}
        </Text>
      )}
      {exitCode !== undefined && (
        <Text variant="p" size="compact" data-key="command-outcome-exit">
          Exit code: {exitCode}
        </Text>
      )}
      {commandOutcome?.refs.feed_incomplete === 'true' && (
        <Text variant="p" size="compact" tone="quiet" data-key="command-outcome-feed">
          Output capture was incomplete.
        </Text>
      )}
      {jobStepRows(job.steps).map(({ step, label: stepLabel }) => {
        const progress = jobStepProgress(step);
        return (
          <ProgressBar
            rootAttributes={{ 'data-key': `step:${step.id}` }}
            label={stepLabel}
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
      {jobDetailFields(job).map(({ key, label: fieldLabel, value }) => (
        <Text variant="p" size="compact" wrap="anywhere" data-key={`latest:${key}`}>
          {fieldLabel}: {value}
        </Text>
      ))}
      {members.length > 1 && (
        <Text variant="p" size="compact" tone="quiet" wrap="anywhere">
          {awaitsGithubRun(job) ? 'Also watching' : 'Also covers'}{' '}
          {members
            .slice(1)
            .map((member) => member.title)
            .join(', ')}
        </Text>
      )}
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
    </>
  );
}
