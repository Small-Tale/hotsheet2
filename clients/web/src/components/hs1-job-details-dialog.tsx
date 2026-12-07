import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';

import { PROJECT_LIFECYCLE_TARGETS } from '../interaction-attrs/project-lifecycle';
import { type MigrationJob, migrationPhaseLabel } from '../migration-progress';
import { SourcePath } from './hs1-source-path';

/**
 * A Hot Sheet 1 import or backup job's details, shown from its banner's Details button in a modal
 * dialog rather than expanded below the banner (HS2-EEBM4W): the destination, what progress means,
 * the error, and any warnings. Closing it (its close button or Escape) clears the app state.
 */
export function Hs1JobDetailsDialog({ job }: { job?: MigrationJob }) {
  if (!job) return null;
  const subject = job.kind === 'import' ? 'Import' : 'Backup';
  return (
    <DialogSurface
      label={`${subject} Details`}
      describedBy="hs1-job-details-summary"
      rootAttributes={{
        'data-key': 'hs1-job-details-dialog',
        ...PROJECT_LIFECYCLE_TARGETS.hs1JobDetailsDialog.attrs,
        'data-controlled-open': 'true',
      }}
    >
      <List gap="m">
        <ListInsetText sides="rl">
          <Text variant="p" tone="quiet" flush id="hs1-job-details-summary">
            Progress describes the current phase. Completion includes verification and project setup.
          </Text>
        </ListInsetText>
        <ValueTable label={`${subject} details`}>
          <ValueTableRow
            label={job.kind === 'import' ? 'Import destination' : 'Backup repository'}
            value={<SourcePath path={job.store} />}
          />
          <ValueTableRow label="Phase" value={migrationPhaseLabel(job.progress)} />
        </ValueTable>
        {job.error || job.warnings.length > 0 ? (
          <ListInsetText sides="rl">
            <List gap="xs">
              {job.error ? (
                <Text variant="p" wrap="anywhere" flush>
                  {job.error}
                </Text>
              ) : (
                <></>
              )}
              {job.warnings.map((warning) => (
                <Text variant="p" wrap="anywhere" flush>
                  {warning}
                </Text>
              ))}
            </List>
          </ListInsetText>
        ) : (
          <></>
        )}
      </List>
    </DialogSurface>
  );
}
