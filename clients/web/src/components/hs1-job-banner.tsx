import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { ArchiveRestore } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { migrationCounter, type MigrationJob, migrationPercent, migrationPhaseLabel } from '../migration-progress';

/** The warnings a retry can resolve. A record saved before HS2-22SYSB names none, so all of its warnings count. */
const actionableWarnings = (job: MigrationJob) => job.actionableWarnings ?? job.warnings;

export function Hs1JobBanner({
  job,
  connectionError,
  backupVerified = true,
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  job: MigrationJob;
  connectionError?: string;
  backupVerified?: boolean;
  hostActionsAvailable?: boolean;
}) {
  const running = job.status === 'running',
    backupUnverified = job.kind === 'backup' && job.status === 'succeeded' && !backupVerified,
    failed = job.status === 'failed' || job.status === 'interrupted' || backupUnverified,
    // Only warnings a retry can resolve offer Retry; diagnostics stay in Details (HS2-22SYSB).
    showRetry = failed || (!running && actionableWarnings(job).length > 0),
    showBackup = !running && ((!failed && job.kind === 'import') || (failed && job.kind === 'backup')),
    reason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable),
    percent = migrationPercent(job.progress),
    phase = migrationPhaseLabel(job.progress),
    ticketCount = job.result?.tickets ?? 0,
    statusDetail = failed
      ? backupUnverified
        ? 'The saved backup no longer matches this repository. Retry verification or choose its current remote.'
        : job.error
      : running
        ? migrationCounter(job.progress) || 'Working in the background. Other projects remain available.'
        : job.kind === 'backup'
          ? 'Backup finished. Refresh project status before removing the old files.'
          : `${ticketCount} ${ticketCount === 1 ? 'ticket' : 'tickets'} imported. Connect a backup before removing the old files.`,
    title = failed
      ? `${job.kind === 'import' ? 'Import' : 'Backup'} needs attention`
      : running
        ? phase
        : job.kind === 'backup'
          ? 'Hot Sheet 1 backup complete'
          : 'Hot Sheet 1 import complete';
  return (
    <div data-component="hs1-job-banner" data-status={job.status} data-attempt={job.attempt}>
      {/* Inset like every application banner (ShellBanner): 8px around and between (HS2-GXJTSE). */}
      <List gap="2xs" controlInsets="t">
        <StateBanner
          title={title}
          detail={[statusDetail, (showRetry || showBackup) && reason].filter(Boolean).join(' ') || undefined}
          tone={failed ? 'warning' : running ? 'info' : 'success'}
          urgency="status"
          copyLayout="stacked"
          icon={<LucideIcon icon={ArchiveRestore} name="archive-restore" />}
          action={
            <>
              <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.migrationJobDetails.attrs} aria-haspopup="dialog">
                Details
              </button>
              {showRetry && (
                <button
                  type="button"
                  {...PROJECT_LIFECYCLE_ACTIONS.retryMigrationJob.attrs}
                  disabled={Boolean(reason)}
                  title={reason}
                >
                  Retry
                </button>
              )}
              {showBackup && (
                <button
                  type="button"
                  {...PROJECT_LIFECYCLE_ACTIONS.backupMigrationJob.attrs}
                  disabled={Boolean(reason)}
                  title={reason}
                >
                  {job.kind === 'backup' ? 'Change backup…' : 'Connect backup…'}
                </button>
              )}
            </>
          }
        />
        {/* Kerf ProgressBar owns its block-content inset, so neither it nor the inset line below
          sits in a padded List (HS2-FY0D9M); compact is the slim 4px job track. */}
        <List gap="xs">
          {running && (
            <ProgressBar
              ariaLabel={`${phase} progress`}
              size="compact"
              max={100}
              value={percent === undefined && job.progress.total !== 0 ? undefined : (percent ?? 0)}
            />
          )}
          {connectionError ? (
            <ListInsetText sides="rl">
              <Text size="compact" wrap="anywhere" flush>
                {connectionError}{' '}
                <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.reconnectMigrationJob.attrs}>
                  Reconnect
                </button>
              </Text>
            </ListInsetText>
          ) : (
            <></>
          )}
        </List>
      </List>
    </div>
  );
}
