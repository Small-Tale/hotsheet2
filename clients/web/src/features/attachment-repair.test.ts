import { describe, expect, it, vi } from 'vitest';

import type { AttachmentRepairPlan, AttachmentRepairResponse, TicketStoreSyncReport } from '../api';
import type { Project } from '../interactions/types';
import { attachmentRepairSources, createAttachmentRepairController } from './attachment-repair';

const project = { id: 'fixture', apiPath: '/fixture' } as Project;
const report: TicketStoreSyncReport = {
  checkout_id: project.id,
  stores: [
    {
      connection_id: 'conflict',
      label: 'Other Tickets',
      locator: '<store>',
      health: {
        state: 'conflict',
        syncing: false,
        unpublished_commits: 1,
        incoming_commits: 1,
        consecutive_failures: 1,
      },
    },
    {
      connection_id: 'oversized',
      label: 'Repair Tickets',
      locator: '<store>',
      health: {
        state: 'rejected',
        syncing: false,
        unpublished_commits: 2,
        incoming_commits: 0,
        consecutive_failures: 1,
        oversized: [{ path: 'attachments/example', bytes: 4097, limit_bytes: 1024 }],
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
    local_head: 'a',
    upstream_head: 'b',
    limit_bytes: 1024,
    blobs: [],
  },
  candidate_head: 'c',
  candidate_tree: 'd',
  confirmation: 'exact review',
  converted: [],
};

describe('guided attachment repair (HS2-VYPTN0)', () => {
  it('only submits an exact reviewed source and backup after explicit LFS confirmation', async () => {
    const request = vi
      .fn<() => Promise<AttachmentRepairResponse>>()
      .mockResolvedValueOnce({ status: 'preview', plan })
      .mockResolvedValueOnce({ status: 'applied', result: { old_head: 'a', new_head: 'c' } });
    const refresh = vi.fn();
    const repair = createAttachmentRepairController({ active: () => project, request, refresh });
    expect(attachmentRepairSources(report).map(({ id }) => id)).toEqual(['oversized']);
    repair.open(project, report);
    await repair.submit('/fixture/backup.git', false);
    expect(request).toHaveBeenNthCalledWith(1, project, {
      action: 'preview',
      source: 'oversized',
      backup: '/fixture/backup.git',
    });
    await repair.submit('', false);
    expect(request).toHaveBeenCalledTimes(1);
    await repair.submit('/wrong-path', true);
    expect(request).toHaveBeenNthCalledWith(2, project, {
      action: 'apply',
      source: 'oversized',
      backup: '/fixture/backup.git',
      confirmation: 'exact review',
      collaborators_can_use_lfs: true,
    });
    expect(repair.state.peek()?.success).toBe('applied');
    expect(refresh).toHaveBeenCalledExactlyOnceWith(project);
  });

  it('drops an obsolete preview on cancellation and retains the path after a failed apply', async () => {
    let settle!: (response: AttachmentRepairResponse) => void;
    const outstanding = new Promise<AttachmentRepairResponse>((resolve) => (settle = resolve));
    const request = vi
      .fn<() => Promise<AttachmentRepairResponse>>()
      .mockReturnValueOnce(outstanding)
      .mockResolvedValueOnce({ status: 'preview', plan })
      .mockRejectedValueOnce(new Error('The review is stale.'));
    const repair = createAttachmentRepairController({ active: () => project, request, refresh: vi.fn() });
    repair.open(project, report);
    const first = repair.submit('/fixture/cancelled.git', false);
    repair.close();
    repair.open(project, report);
    settle({ status: 'preview', plan });
    await first;
    expect(repair.state.peek()?.plan).toBeUndefined();
    await repair.submit('/fixture/backup.git', false);
    await repair.submit('', true);
    expect(repair.state.peek()).toMatchObject({ backup: '/fixture/backup.git', error: 'The review is stale.' });
    expect(repair.state.peek()?.plan).toBeUndefined();
  });
  it('offers recovery before LFS review and only for the store with the journal', async () => {
    const request = vi.fn<() => Promise<AttachmentRepairResponse>>().mockResolvedValueOnce({ status: 'recovered' });
    const refresh = vi.fn();
    const repair = createAttachmentRepairController({ active: () => project, request, refresh });
    repair.open(project, undefined);
    expect(repair.state.peek()).toBeUndefined();
    const recovered = report.stores.map((entry) => ({
      ...entry,
      health: {
        ...entry.health,
        state: entry.connection_id === 'oversized' ? ('history_recovery_required' as const) : entry.health.state,
        attachment_repair_pending: entry.connection_id === 'oversized',
      },
    }));
    repair.open(project, { ...report, stores: recovered });
    expect(repair.state.peek()?.source).toMatchObject({ id: 'oversized', recover: true });
    await repair.submit('', false);
    expect(request).toHaveBeenCalledExactlyOnceWith(project, { action: 'recover', source: 'oversized' });
    expect(repair.state.peek()?.success).toBe('recovered');
    expect(refresh).toHaveBeenCalledExactlyOnceWith(project);
  });

  it('discards a preview when the current tab reconnects to a different API target', async () => {
    let target = project;
    const request = vi.fn<() => Promise<AttachmentRepairResponse>>().mockResolvedValueOnce({ status: 'preview', plan });
    const repair = createAttachmentRepairController({ active: () => target, request, refresh: vi.fn() });
    repair.open(target, report);
    await repair.submit('/fixture/backup.git', false);
    expect(repair.presentation()?.plan).toBe(plan);
    target = { ...project, apiPath: '/fixture-after-reconnect' };
    repair.closeForProjectChange();
    expect(repair.presentation()).toBeUndefined();
    await repair.submit('', true);
    expect(request).toHaveBeenCalledTimes(1);
  });
});
