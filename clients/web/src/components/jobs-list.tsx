import { List } from '@kerfjs/ui/list';
import { Text } from '@kerfjs/ui/text';

import type { JobsResourceState } from '../jobs-resource';
import { JobSummary } from './job-summary';

export interface JobsListProps {
  projectId: string;
  state: JobsResourceState;
  now: number;
  presentation?: 'row' | 'card';
}

export function JobsList({ projectId, state, now, presentation = 'row' }: JobsListProps) {
  if (!state.error && !(state.loading && !state.page) && !state.page?.jobs.length && !state.page?.unreadable.length)
    return <></>;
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
        <Text variant="p" tone="danger" role="alert" wrap="anywhere">
          Jobs: {state.error}
        </Text>
      )}
      {state.page?.unreadable.map((item) => (
        <Text variant="p" tone="danger" wrap="anywhere" data-key={`unreadable-job:${item.id}`}>
          Unreadable Job: {item.reason}
        </Text>
      ))}
      {state.page?.jobs.map((job) => (
        <JobSummary
          projectId={projectId}
          job={job}
          now={now}
          details={state.details[job.id]}
          presentation={presentation}
        />
      ))}
    </List>
  );
}
