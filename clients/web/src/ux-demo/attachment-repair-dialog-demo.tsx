import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import type { AttachmentRepairPlan, TicketStoreSyncReport } from '../api';
import { AttachmentRepairDialog } from '../components/attachment-repair-dialog';
import { syncControlledOpen } from '../controlled-open';
import { createAttachmentRepairController } from '../features/attachment-repair';
import { wireAttachmentRepairDialog } from '../interactions/attachment-repair';
import type { Project } from '../interactions/types';
import type { DemoModule } from './demo-module';

const open = action('demo-open-attachment-repair');
const openBlocked = action('demo-open-blocked-attachment-repair');
const openRecovery = action('demo-open-attachment-recovery');
const project = { id: 'example-project', apiPath: '/demo' } as Project;
const blob = {
  path: 'attachments/01ARZ3NDEKTSV4RRFFQ69G5FAV/reference.webp',
  size: 108_000_000,
  object_id: 'a'.repeat(40),
  sha256: 'b'.repeat(64),
};
const report: TicketStoreSyncReport = {
  checkout_id: project.id,
  stores: [
    {
      connection_id: 'git:example',
      label: 'Example Tickets',
      locator: '<ticket store>',
      health: {
        state: 'rejected',
        syncing: false,
        unpublished_commits: 2,
        incoming_commits: 0,
        consecutive_failures: 1,
        oversized: [{ path: blob.path, bytes: blob.size, limit_bytes: 104_857_600 }],
      },
    },
  ],
};
const plan: AttachmentRepairPlan = {
  inventory: {
    branch: 'refs/heads/main',
    publication_remote: 'origin',
    publication_ref: 'refs/heads/main',
    publication_destination: 'Local Git repository',
    local_head: 'a'.repeat(40),
    upstream_head: 'c'.repeat(40),
    limit_bytes: 104_857_600,
    blobs: [blob],
  },
  candidate_head: 'd'.repeat(40),
  candidate_tree: 'e'.repeat(40),
  converted: [blob],
  confirmation: 'synthetic review',
};
const recovery: TicketStoreSyncReport = {
  ...report,
  stores: report.stores.map((entry) => ({ ...entry, health: { ...entry.health, attachment_repair_pending: true } })),
};
let blocked = false;
const repair = createAttachmentRepairController({
  active: () => project,
  request: (_target, request) => {
    if (request.action === 'preview') return Promise.resolve({ status: 'preview', plan });
    if (request.action === 'recover') return Promise.resolve({ status: 'recovered' });
    if (blocked) {
      return Promise.reject(
        new Error('The configured Git LFS endpoint did not accept the reviewed objects. Retain the mirror backup.'),
      );
    }
    return Promise.resolve({
      status: 'applied',
      result: { old_head: plan.inventory.local_head, new_head: plan.candidate_head },
    });
  },
  refresh: () => undefined,
});

function AttachmentRepairDialogDemo() {
  return (
    <>
      <CatalogExample label="Review Attachment Repair">
        <Button action={open.value}>Review Attachment Repair…</Button>
      </CatalogExample>
      <CatalogExample label="LFS Transfer Refused">
        <Button action={openBlocked.value}>Review Attachment Repair…</Button>
      </CatalogExample>
      <CatalogExample label="Interrupted Adoption">
        <Button action={openRecovery.value}>Recover Attachment Repair…</Button>
      </CatalogExample>
      <AttachmentRepairDialog state={repair.state.value} />
    </>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'attachment-repair-dialog': {
      catalogExamples: true,
      Demo: AttachmentRepairDialogDemo,
      reset: repair.reset,
    },
  },
  wire: (root) => {
    const scope = createScope();
    const show = (next: TicketStoreSyncReport, refuse = false) => {
      blocked = refuse;
      repair.open(project, next);
      queueMicrotask(() => {
        syncControlledOpen(root);
      });
    };
    scope.add(
      delegate(root, 'click', open.selector, () => {
        show(report);
      }),
    );
    scope.add(
      delegate(root, 'click', openBlocked.selector, () => {
        show(report, true);
      }),
    );
    scope.add(
      delegate(root, 'click', openRecovery.selector, () => {
        show(recovery);
      }),
    );
    scope.add(wireAttachmentRepairDialog(root, repair));
    return scope.dispose;
  },
};
