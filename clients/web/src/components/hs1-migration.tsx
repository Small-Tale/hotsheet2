import '@awesome.me/webawesome/dist/components/progress-bar/progress-bar.js';
import './hs1-migration.css';

import { Button } from '@kerfjs/ui/button';
import { uiColor } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';
import { ArchiveRestore } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS, PROJECT_LIFECYCLE_TARGETS } from '../interaction-attrs/project-lifecycle';
import { migrationCounter, type MigrationJob, migrationPercent, migrationPhaseLabel } from '../migration-progress';
import { SourcePath } from './hs1-source-path';

export interface Hs1MigrationDialogProps {
  projectName: string;
  projectRoot: string;
  sourcePath: string;
  databasePath: string;
  postgresVersion?: string;
  defaultStore: string;
  open: boolean;
  busy: boolean;
  error?: string;
  /** False on a remote client: host-only controls render disabled with an explanation (HS2-TYS5SS). */
  hostActionsAvailable?: boolean;
}

export function Hs1MigrationDialog({
  projectName,
  projectRoot,
  sourcePath,
  databasePath,
  postgresVersion,
  defaultStore,
  open,
  busy,
  error,
  hostActionsAvailable = hostActionsAvailableHere(),
}: Hs1MigrationDialogProps) {
  const migrationReason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable);
  return (
    <wa-dialog
      data-key="hs1-migration"
      {...PROJECT_LIFECYCLE_TARGETS.hs1MigrationDialog.attrs}
      label="Import Hot Sheet 1 project"
      open={open}
      data-controlled-open={String(open)}
    >
      <form {...PROJECT_LIFECYCLE_ACTIONS.importHs1Project.attrs}>
        <List gap="l">
          <Row gap="m" vAlign="top">
            <LucideIcon icon={ArchiveRestore} name="archive-restore" size="l" color={uiColor('brand-on-quiet')} />
            <List gap="2xs" flex>
              <Text variant="span">
                <strong>Hot Sheet 1 data found in {projectName}</strong>
              </Text>
              <Text tone="quiet" flush>
                Import its tickets, notes, attachments, settings, and AI-tool setup into Hot Sheet 2. Your old data
                stays in place until the new ticket repository is backed up.
              </Text>
            </List>
          </Row>
          <ValueTable label="Detected Hot Sheet 1 source">
            <ValueTableRow label="Project" value={<SourcePath path={projectRoot} />} />
            <ValueTableRow label="Data folder" value={<SourcePath path={sourcePath} />} />
            <ValueTableRow label="Database" value={<SourcePath path={databasePath} />} />
            {postgresVersion ? <ValueTableRow label="PostgreSQL" value={postgresVersion} /> : <></>}
          </ValueTable>
          <List gap="xs">
            <Row gap="xs" vAlign="bottom" wrap>
              <List flex>
                <TextField
                  name="hs1-ticket-store"
                  label="Ticket Repository Folder"
                  value={defaultStore}
                  required
                  disabled={busy || !hostActionsAvailable}
                />
              </List>
              <Button
                emphasis="secondary"
                type="button"
                action={PROJECT_LIFECYCLE_ACTIONS.browseHs1TicketStore.value}
                disabled={busy || !hostActionsAvailable}
                title={hostOnlyDisabledReason('choose-folder', hostActionsAvailable)}
              >
                Choose…
              </Button>
            </Row>
            {migrationReason ? (
              <ListInsetText sides="rl">
                <Text size="compact" tone="quiet" flush>
                  {migrationReason}
                </Text>
              </ListInsetText>
            ) : (
              <></>
            )}
          </List>
          {busy && (
            <div role="status">
              <List gap="xs">
                <wa-progress-bar indeterminate label="Importing Hot Sheet 1 project" />
                <Text size="compact" color={uiColor('brand-on-quiet')} flush>
                  Exporting and importing tickets, copying attachments, and configuring detected AI tools…
                </Text>
              </List>
            </div>
          )}
          {error ? (
            <Text size="compact" tone="danger" role="alert" flush>
              {error}
            </Text>
          ) : (
            <></>
          )}
          <Row hAlign="right" gap="xs">
            <Button
              emphasis="plain"
              type="button"
              action={PROJECT_LIFECYCLE_ACTIONS.dismissHs1Migration.value}
              disabled={busy}
            >
              Not Now
            </Button>
            <Button emphasis="primary" type="submit" disabled={busy || !hostActionsAvailable} title={migrationReason}>
              {busy ? 'Importing…' : 'Import project'}
            </Button>
          </Row>
        </List>
      </form>
    </wa-dialog>
  );
}

/** The warnings a retry can resolve. A record saved before HS2-22SYSB names none, so all of its warnings count. */
export const actionableWarnings = (job: MigrationJob) => job.actionableWarnings ?? job.warnings;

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
        <List gap="xs" textInsets="rl">
          {running && (
            <wa-progress-bar
              class="hs1-job__progress"
              label={`${phase} progress`}
              value={String(percent ?? 0)}
              indeterminate={percent === undefined && job.progress.total !== 0}
            />
          )}
          {connectionError ? (
            <Text size="compact" wrap="anywhere" flush>
              {connectionError}{' '}
              <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.reconnectMigrationJob.attrs}>
                Reconnect
              </button>
            </Text>
          ) : (
            <></>
          )}
        </List>
      </List>
    </div>
  );
}
