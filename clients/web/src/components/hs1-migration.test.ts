import { existsSync, readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import type { MigrationJob } from '../migration-progress';
import { Hs1CleanupBanner } from './hs1-cleanup-banner';
import { Hs1JobBanner } from './hs1-job-banner';
import { Hs1JobDetailsDialog } from './hs1-job-details-dialog';
import { Hs1MigrationDialog } from './hs1-migration';
import { Hs1MigrationBanner } from './hs1-migration-banner';
import { Hs1RegistrationRepairBanner } from './hs1-registration-repair-banner';

describe('HS1 migration presentation', () => {
  it('composes Kerf layout and the shared ShellBanner instead of app layout CSS (HS2-0KZJ2S)', () => {
    // HS2-FY0D9M: the job banner's slim track is Kerf ProgressBar's compact size, so no app stylesheet remains.
    expect(existsSync(new URL('./hs1-migration.css', import.meta.url))).toBe(false);
    expect(readFileSync(new URL('./hs1-job-banner.tsx', import.meta.url), 'utf8')).not.toContain('wa-progress-bar');
    const dialog = String(
      Hs1MigrationDialog({
        projectName: 'Demo',
        projectRoot: '/work/demo',
        sourcePath: '/work/demo/.hotsheet',
        databasePath: '/work/demo/.hotsheet/db',
        defaultStore: '/work/demo.hs2',
        open: true,
        busy: false,
        error: 'Import failed.',
      }),
    );
    expect(dialog).not.toContain('class="hs1-migration-dialog');
    expect(dialog).toContain('<code>/work/demo/.hotsheet/db</code>');
    expect(dialog).toContain('role="alert"');
    expect(dialog).toContain('Import failed.');
  });

  it('renders a Kerf DialogSurface driven by controlled open state, not a raw wa-dialog (HS2-9HDSJB)', () => {
    const props = {
      projectName: 'Demo',
      projectRoot: '/work/demo',
      sourcePath: '/work/demo/.hotsheet',
      databasePath: '/work/demo/.hotsheet/db',
      defaultStore: '/work/demo.hs2',
      busy: false,
    };
    const open = String(Hs1MigrationDialog({ ...props, open: true })),
      closed = String(Hs1MigrationDialog({ ...props, open: false }));
    expect(open).not.toContain('<wa-dialog');
    expect(open).toMatch(/<dialog[^>]*class="kui-dialog-surface/);
    expect(open).toContain('data-dialog-component="hs1-migration-dialog"');
    expect(open).toContain('data-controlled-open="true"');
    expect(closed).toContain('data-controlled-open="false"');
    expect(open).toContain('Import Hot Sheet 1 project');
  });

  it('asks only where to store tickets and describes the complete import', () => {
    const markup = String(
      Hs1MigrationDialog({
        projectName: 'Demo',
        projectRoot: '/work/demo',
        sourcePath: '/work/demo/.hotsheet',
        databasePath: '/work/demo/.hotsheet/db',
        postgresVersion: '17',
        defaultStore: '/work/demo.hs2',
        open: true,
        busy: false,
      }),
    );
    expect(markup).toContain('Hot Sheet 1 data found in Demo');
    expect(markup).toContain('tickets, notes, attachments, settings, and AI-tool setup');
    expect(markup).toContain('name="hs1-ticket-store"');
    expect(markup).toContain('/work/demo/.hotsheet/db');
    expect(markup).toContain('PostgreSQL');
    expect(markup.match(/class="kui-value-table__row"/g)).toHaveLength(4);
    expect(markup).not.toContain('provider');
  });
  it('shows honest indeterminate progress for the multi-stage import', () => {
    const markup = String(
      Hs1MigrationDialog({
        projectName: 'Demo',
        projectRoot: '/work/demo',
        sourcePath: '/work/demo/.hotsheet',
        databasePath: '/work/demo/.hotsheet/db',
        defaultStore: '/work/demo.hs2',
        open: true,
        busy: true,
      }),
    );
    expect(markup).toContain('wa-progress-bar indeterminate');
    expect(markup).toContain('label="Importing Hot Sheet 1 project"');
    expect(markup).toContain('copying attachments');
    expect(markup).toContain('disabled');
    expect(markup.match(/class="kui-value-table__row"/g)).toHaveLength(3);
  });
  it('keeps a dismissed import available from a polite informational StateBanner', () => {
    const markup = String(Hs1MigrationBanner({ databasePath: '/work/demo/.hotsheet/db' }));
    expect(markup).toContain('data-component="state-banner"');
    expect(markup).toContain('<div class="shell-banner" data-component="hs1-migration-banner" data-tone="info">');
    expect(markup).toContain('data-tone="info"');
    expect(markup).toContain('role="status"');
    expect(markup).toContain('aria-live="polite"');
    expect(markup).toContain('/work/demo/.hotsheet/db');
    expect(markup).toContain('data-action="open-hs1-migration"');
  });
  it('offers cleanup or dismissal from one StateBanner action slot', () => {
    const markup = String(Hs1CleanupBanner());
    expect(markup).toContain('data-component="state-banner"');
    expect(markup).toContain('<div class="shell-banner" data-component="hs1-cleanup-banner" data-tone="success">');
    expect(markup).toContain('data-tone="success"');
    expect(markup).toContain('safely backed up');
    // Kerf stacks the copy and places the actions below it (beta.60 props) instead of app grid rules.
    expect(markup).toContain('data-copy-layout="stacked" data-action-placement="below"');
    // The action zone lays the two controls out itself, with no Row wrapper (KF-8TF7Y8, HS2-W77711).
    expect(markup).toMatch(/class="kui-state-banner__action"><button/);
    expect(markup).not.toContain('kui-row');
    expect(markup).toContain('data-action="remove-hs1-data"');
    expect(markup).toContain('data-action="dismiss-hs1-cleanup"');
  });
  it('offers registration repair without suggesting the old database still exists', () => {
    const markup = String(Hs1RegistrationRepairBanner());
    expect(markup).toContain('data-tone="warning"');
    expect(markup).toContain('may reopen this imported project');
    expect(markup).toContain('Repair Old App Registration');
    expect(markup).toContain('data-action="remove-hs1-data"');
  });
});

it('transitions measured, unknown, failed and warned success with explicit owner actions', () => {
  const job: MigrationJob = {
    id: 'job',
    attempt: 'attempt',
    revision: 1,
    projectId: 'project',
    root: '/project',
    store: '/store',
    sourceIdentity: 'db',
    kind: 'import',
    status: 'running',
    progress: { version: 1, phase: 'copy_database', completed: 3, total: 4, unit: 'bytes' },
    warnings: [],
    ownerPid: 1,
    updatedAt: '',
  };
  let markup = String(Hs1JobBanner({ job }));
  // HS2-FY0D9M: Kerf ProgressBar on a native progress element, the compact 4px track.
  expect(markup).toMatch(/<progress[^>]*value="75"/);
  expect(markup).toContain('max="100"');
  expect(markup).toContain('aria-label="Copying database progress"');
  expect(markup).toContain('kui-progress-bar');
  expect(markup).toContain('3 B of 4 B');
  expect(markup).not.toContain('retry-migration-job');
  markup = String(Hs1JobBanner({ job: { ...job, progress: { version: 1, phase: 'open_database' } } }));
  expect(markup).toMatch(/<progress(?![^>]*value=)/);
  markup = String(Hs1JobBanner({ job: { ...job, status: 'failed', error: 'Disk full' }, connectionError: 'Offline' }));
  expect(markup).toContain('Disk full');
  expect(markup).toContain('retry-migration-job');
  expect(markup).toContain('reconnect-migration-job');
  expect(markup).not.toContain('<progress');
  markup = String(Hs1JobBanner({ job: { ...job, status: 'succeeded', warnings: ['Tool setup needs attention'] } }));
  // Details live in a modal dialog, never inline under the banner (HS2-EEBM4W).
  expect(markup).not.toContain('Tool setup needs attention');
  expect(markup).toContain('aria-haspopup="dialog"');
  const dialog = String(
    Hs1JobDetailsDialog({ job: { ...job, status: 'succeeded', warnings: ['Tool setup needs attention'] } }),
  );
  expect(dialog).toContain('Tool setup needs attention');
  expect(dialog).toContain('Import destination');
  expect(Hs1JobDetailsDialog({})).toBeNull();
  expect(markup).toContain('retry-migration-job');
  expect(markup).toContain('backup-migration-job');
  expect(markup).not.toContain('remove-hs1-data');
  // HS2-22SYSB: only warnings a retry can resolve offer Retry. A record saved before the distinction
  // (no actionableWarnings) keeps Retry for any warning.
  const unmapped = 'warning: unmapped HS1 status "other" (1); using Not Started';
  const informational = String(
    Hs1JobBanner({ job: { ...job, status: 'succeeded', warnings: [unmapped], actionableWarnings: [] } }),
  );
  expect(informational).not.toContain('retry-migration-job');
  expect(informational).toContain('backup-migration-job');
  expect(informational).toContain('aria-haspopup="dialog"');
  expect(
    String(Hs1JobDetailsDialog({ job: { ...job, status: 'succeeded', warnings: [unmapped], actionableWarnings: [] } })),
  ).toContain('unmapped HS1 status');
  const mixed = String(
    Hs1JobBanner({
      job: {
        ...job,
        status: 'succeeded',
        warnings: [unmapped, 'AI-tool setup needs attention: synthetic'],
        actionableWarnings: ['AI-tool setup needs attention: synthetic'],
      },
    }),
  );
  expect(mixed).toContain('retry-migration-job');
  // A failure still offers Retry whatever its warnings say.
  expect(
    String(
      Hs1JobBanner({
        job: { ...job, status: 'failed', error: 'Disk full', warnings: [unmapped], actionableWarnings: [] },
      }),
    ),
  ).toContain('retry-migration-job');
  for (const [tickets, expected] of [
    [0, '0 tickets imported'],
    [1, '1 ticket imported'],
    [12, '12 tickets imported'],
  ] as const) {
    const result = {
      ticketStore: '/store',
      connectionId: 'git-import',
      tickets,
      attachments: 0,
      toolsConfigured: true,
    };
    const success = String(Hs1JobBanner({ job: { ...job, status: 'succeeded', result } }));
    expect(success).toContain(`${expected}. Connect a backup before removing the old files.`);
  }
  markup = String(Hs1JobBanner({ job: { ...job, kind: 'backup', status: 'succeeded' }, backupVerified: false }));
  expect(markup).toContain('data-status="succeeded"'); // History remains truthful.
  expect(markup).toContain('Backup needs attention');
  expect(markup).toContain('no longer matches');
  expect(markup).toContain('retry-migration-job');
  expect(markup).toContain('Change backup');
  expect(markup).not.toContain('remove-hs1-data');
});
