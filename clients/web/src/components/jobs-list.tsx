import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';

import { JOBS_RETRY_ACTION } from '../interaction-attrs/jobs';
import { groupJobsByRun } from '../job-groups';
import type { JobsResourceState } from '../jobs-resource';
import { JobSummary } from './job-summary';

export interface JobsListProps {
  projectId: string;
  state: JobsResourceState;
  now: number;
  presentation?: 'row' | 'card';
  /**
   * HS2-XNTFMT: rows select their Job into the inspector (the default). A ticket's own inspector or
   * reader lists its linked Jobs as static rows, since selecting one would replace that ticket.
   */
  selectable?: boolean;
}

export function JobsList({ projectId, state, now, presentation = 'row', selectable = true }: JobsListProps) {
  if (!state.error && !(state.loading && !state.page) && !state.page?.jobs.length && !state.page?.unreadable.length)
    return <></>;
  const groups = groupJobsByRun(state.page?.jobs ?? []);
  // HS2-0NYXW7: per-commit CI watches on one run read as one Job, led by the newest.
  // Mapped, not a keyed each(): at most 64 Jobs measured a few ms per pass (HS2-SXAJFJ, HS2-7PRNC5).
  const rows = groups.map(({ lead, members }) => (
    <JobSummary
      projectId={projectId}
      job={lead}
      members={members}
      now={now}
      presentation={presentation}
      selectable={selectable}
      details={selectable ? undefined : state.details[lead.id]}
      selected={selectable && state.selected !== undefined && members.some((member) => member.id === state.selected)}
    />
  ));
  return (
    // Keyed, so appearing and disappearing never shifts its siblings' positions and remounts the rows after it.
    <List
      gap="xs"
      landmark="region"
      ariaLabel="Jobs"
      rootAttributes={{ 'data-key': `jobs:${projectId}`, 'data-jobs-project': projectId }}
    >
      {state.loading && !state.page && (
        <Text variant="p" tone="quiet" role="status">
          Loading Jobs…
        </Text>
      )}
      {Boolean(state.error) && (
        // HS2-DYQ20F: a failed read is a short, recoverable state, never the raw transport message.
        <StateBanner
          tone="warning"
          urgency="status"
          copyLayout="stacked"
          title="Jobs could not be loaded."
          detail="Hot Sheet could not read this project's Jobs."
          rootAttributes={{ 'data-jobs-error': '' }}
          action={
            <Button size="compact" shape="pill" action={JOBS_RETRY_ACTION.value}>
              Retry
            </Button>
          }
        />
      )}
      {state.page?.unreadable.map((item) => (
        <Text variant="p" tone="danger" wrap="anywhere" data-key={`unreadable-job:${item.id}`}>
          Unreadable Job: {item.reason}
        </Text>
      ))}
      {groups.length > 0 &&
        (selectable ? (
          // HS2-XNTFMT: Jobs are single-select options, apart from the tickets' multi-select listbox.
          <div role="listbox" aria-label="Jobs" data-jobs-listbox={projectId}>
            <List gap="xs" rootAttributes={{ role: 'none' }}>
              {rows}
            </List>
          </div>
        ) : (
          rows
        ))}
    </List>
  );
}
