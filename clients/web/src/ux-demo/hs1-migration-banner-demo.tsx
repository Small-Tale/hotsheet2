import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, delegateCapture, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { Hs1CleanupBanner } from '../components/hs1-cleanup-banner';
import { Hs1JobBanner } from '../components/hs1-job-banner';
import { Hs1JobDetailsDialog } from '../components/hs1-job-details-dialog';
import { Hs1MigrationBanner } from '../components/hs1-migration-banner';
import { Hs1RegistrationRepairBanner } from '../components/hs1-registration-repair-banner';
import { syncControlledOpen } from '../controlled-open';
import { PROJECT_LIFECYCLE_ACTIONS, PROJECT_LIFECYCLE_TARGETS } from '../interaction-attrs/project-lifecycle';
import type { MigrationJob } from '../migration-progress';
import type { DemoModule } from './demo-module';

const hs1JobLabels = {
  measured: 'Import running, measured progress',
  unknown: 'Import running, unknown progress',
  failed: 'Import failed',
  succeeded: 'Import succeeded',
  'backup-unverified': 'Backup unverified',
} as const;

type Hs1DemoJobState = keyof typeof hs1JobLabels;

/** A synthetic job in each banner state; no customer content. */
function hs1DemoJob(state: Hs1DemoJobState, ticketCount = 12): MigrationJob {
  return {
    id: 'demo-migration',
    attempt: state,
    revision: 1,
    projectId: 'demo',
    root: '/work/demo',
    sourceIdentity: '/work/demo/.hotsheet/db',
    store: '/work/demo.hs2',
    kind: state === 'backup-unverified' ? 'backup' : 'import',
    ownerPid: 0,
    updatedAt: '',
    warnings: [],
    status:
      state === 'failed' ? 'failed' : state === 'succeeded' || state === 'backup-unverified' ? 'succeeded' : 'running',
    progress:
      state === 'measured'
        ? { version: 1, phase: 'copy_database', completed: 5242880, total: 10485760, unit: 'bytes' }
        : { version: 1, phase: 'open_database' },
    error: state === 'failed' ? 'The repository could not be written. Free disk space, then retry.' : undefined,
    result:
      state === 'succeeded'
        ? {
            ticketStore: '/work/demo.hs2',
            connectionId: 'git-demo',
            tickets: ticketCount,
            attachments: 4,
            toolsConfigured: true,
          }
        : undefined,
  };
}

/** The Details dialog over the failed job, opened from its banner's own Details button (HS2-EEBM4W). */
export const hs1JobDetailsDemoOpen = signal(false);

export function Hs1MigrationBannerDemo() {
  return (
    <>
      <CatalogExample label="Migration Available">
        <Hs1MigrationBanner databasePath="/work/demo/.hotsheet/db" />
      </CatalogExample>
      {(['measured', 'unknown', 'failed', 'succeeded', 'backup-unverified'] as const).map((state) => (
        <CatalogExample label={hs1JobLabels[state]}>
          <Hs1JobBanner backupVerified={state !== 'backup-unverified'} job={hs1DemoJob(state)} />
        </CatalogExample>
      ))}
      <CatalogExample label="One Ticket Imported">
        <Hs1JobBanner job={hs1DemoJob('succeeded', 1)} />
      </CatalogExample>
      <CatalogExample label="Details Dialog" note="Details opens a modal dialog, never inline text (HS2-EEBM4W).">
        <Hs1JobBanner job={{ ...hs1DemoJob('failed'), warnings: ['Tool setup needs attention'] }} />
        <Hs1JobDetailsDialog
          job={
            hs1JobDetailsDemoOpen.value
              ? { ...hs1DemoJob('failed'), warnings: ['Tool setup needs attention'] }
              : undefined
          }
        />
      </CatalogExample>
      <CatalogExample label="Cleanup Offered">
        <Hs1CleanupBanner />
      </CatalogExample>
      <CatalogExample label="Remote Device">
        <Hs1MigrationBanner databasePath="/work/demo/.hotsheet/db" hostActionsAvailable={false} />
        <Hs1JobBanner job={hs1DemoJob('backup-unverified')} backupVerified={false} hostActionsAvailable={false} />
        <Hs1CleanupBanner hostActionsAvailable={false} />
        <Hs1RegistrationRepairBanner hostActionsAvailable={false} />
      </CatalogExample>
    </>
  );
}

/** The failed job banner's Details button opens and closes its dialog (HS2-EEBM4W). */
function wireHs1MigrationBannerDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  const setDetailsOpen = (open: boolean) => {
    hs1JobDetailsDemoOpen.value = open;
    queueMicrotask(() => {
      syncControlledOpen(root);
    });
  };
  demoListeners.add(
    delegate(root, 'click', PROJECT_LIFECYCLE_ACTIONS.migrationJobDetails.selector, () => {
      setDetailsOpen(true);
    }),
  );
  demoListeners.add(
    delegateCapture(
      root,
      'kui-request-close',
      PROJECT_LIFECYCLE_TARGETS.hs1JobDetailsDialog.selector,
      (event, target) => {
        if (event.target === target) setDetailsOpen(false);
      },
    ),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entry this file renders (split from dialog-layout-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'hs1-migration-banner': { catalogExamples: true, Demo: Hs1MigrationBannerDemo } },
  wire: wireHs1MigrationBannerDemo,
};
