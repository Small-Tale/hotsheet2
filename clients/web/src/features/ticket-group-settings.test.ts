import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { Api } from '../api';
import type { Project } from '../interactions/types';
import type { CheckoutGroupSummary } from '../server-response-parsers';
import { ticketGroupMergeDialog, ticketGroupOperation, ticketGroupSettingsByProject } from '../ticket-group-state';
import { createTicketGroupSettingsController } from './ticket-group-settings';

const group = (id: string, name: string, count: number, extra: Partial<CheckoutGroupSummary> = {}) => ({
  id,
  name,
  count,
  named: true,
  legacy: false,
  duplicate: false,
  ...extra,
});
const launch = group('01M7P6A000', 'Launch readiness', 18),
  design = group('01M7P6B000', 'Design system', 7),
  future = group('01M7P6C000', 'Future work', 0),
  legacy = group('Old name', 'Old name', 1, { legacy: true });

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function setup(list: CheckoutGroupSummary[] = [launch, design, future, legacy]) {
  const current = { id: 'project', name: 'Project' } as Project;
  const api = {
    allCheckoutGroups: vi.fn(() => Promise.resolve({ registry: true, groups: list })),
    mergeCheckoutGroups: vi.fn(() => Promise.resolve({ id: design.id, name: design.name, updated: 18 })),
    deleteCheckoutGroup: vi.fn(() => Promise.resolve({ name: launch.name, updated: 18 })),
    migrateCheckoutGroups: vi.fn(() => Promise.resolve({ created: 1, reused: 0, updated: 1 })),
  };
  let selected: readonly string[] = [];
  const dependencies = {
    project: () => current,
    api: () => api as unknown as Api,
    confirm: vi.fn(() => Promise.resolve(true)),
    refreshProject: vi.fn(() => Promise.resolve()),
    refreshTicketGroups: vi.fn(() => Promise.resolve()),
    openNewGroup: vi.fn(),
    openRenameGroup: vi.fn(),
    viewGroupTickets: vi.fn(),
    selectedIds: (projectId: string) => (projectId === 'project' ? selected : []),
    pruneSelection: vi.fn((_projectId: string, listed: readonly string[]) => {
      selected = selected.filter((id) => listed.includes(id));
    }),
    showToast: vi.fn(),
  };
  const select = (...ids: string[]) => {
    selected = ids;
  };
  return { current, api, dependencies, select, controller: createTicketGroupSettingsController(dependencies) };
}

beforeEach(() => {
  ticketGroupSettingsByProject.value = {};
  ticketGroupMergeDialog.value = undefined;
  ticketGroupOperation.value = undefined;
});

describe('Ticket groups settings controller (HS2-GXKX1Q)', () => {
  it('reads every group, keeps only the newest answer, and keeps the list on a failed read', async () => {
    const { api, controller } = setup();
    const slow = deferred<{ registry: boolean; groups: CheckoutGroupSummary[] }>();
    api.allCheckoutGroups.mockReturnValueOnce(slow.promise);
    const first = controller.refresh();
    await controller.refresh();
    expect(ticketGroupSettingsByProject.value.project?.groups).toHaveLength(4);
    slow.resolve({ registry: true, groups: [future] });
    await first;
    expect(ticketGroupSettingsByProject.value.project?.groups).toHaveLength(4);
    api.allCheckoutGroups.mockRejectedValueOnce(new Error('The server is unreachable.'));
    await controller.refresh();
    expect(ticketGroupSettingsByProject.value.project).toMatchObject({
      error: 'The server is unreachable.',
      groups: expect.any(Array) as unknown,
    });
    // A successful read clears the message.
    await controller.refresh();
    expect(ticketGroupSettingsByProject.value.project?.error).toBeUndefined();
  });

  it('opens New group, Rename with the listed name, and View tickets for a listed group only', async () => {
    const { dependencies, controller } = setup();
    await controller.refresh();
    controller.newGroup();
    expect(dependencies.openNewGroup).toHaveBeenCalledTimes(1);
    controller.rename(future.id);
    expect(dependencies.openRenameGroup).toHaveBeenCalledWith(future.id, 'Future work');
    controller.viewTickets(design.id);
    expect(dependencies.viewGroupTickets).toHaveBeenCalledWith(design);
    controller.rename('missing');
    controller.viewTickets('missing');
    expect(dependencies.openRenameGroup).toHaveBeenCalledTimes(1);
    expect(dependencies.viewGroupTickets).toHaveBeenCalledTimes(1);
  });

  it('merges into a chosen group, removing the source, with the banner up while it runs', async () => {
    const { api, dependencies, controller } = setup();
    await controller.refresh();
    controller.openMerge(launch.id);
    // Every other non-legacy group is a destination; the first is chosen.
    expect(ticketGroupMergeDialog.value).toMatchObject({
      groups: [{ id: launch.id, name: 'Launch readiness', count: 18 }],
      destinations: [
        { id: design.id, name: 'Design system' },
        { id: future.id, name: 'Future work' },
      ],
      into: design.id,
    });
    controller.chooseMergeDestination('not listed');
    expect(ticketGroupMergeDialog.value?.into).toBe(design.id);
    controller.chooseMergeDestination(future.id);
    expect(ticketGroupMergeDialog.value?.into).toBe(future.id);
    controller.chooseMergeDestination(design.id);
    const merging = deferred<{ id: string; name: string; updated: number }>();
    api.mergeCheckoutGroups.mockReturnValueOnce(merging.promise);
    const submitted = controller.submitMerge();
    // The dialog closes at once; the banner and the busy row carry the merge.
    expect(ticketGroupMergeDialog.value).toBeUndefined();
    expect(ticketGroupOperation.value).toEqual({
      projectId: 'project',
      projectName: 'Project',
      groupIds: [launch.id],
      title: 'Merging Launch readiness into Design system',
    });
    expect(api.mergeCheckoutGroups).toHaveBeenCalledWith('project', launch.id, design.id, true);
    // Another operation cannot start meanwhile.
    controller.openMerge(design.id);
    expect(ticketGroupMergeDialog.value).toBeUndefined();
    merging.resolve({ id: design.id, name: design.name, updated: 18 });
    await submitted;
    expect(ticketGroupOperation.value).toBeUndefined();
    expect(dependencies.showToast).toHaveBeenCalledWith(
      'Moved 18 tickets into “Design system” and removed “Launch readiness”.',
    );
    expect(dependencies.refreshProject).toHaveBeenCalled();
    expect(dependencies.refreshTicketGroups).toHaveBeenCalled();
  });

  it('reports a failed merge and still re-reads; Cancel closes the dialog', async () => {
    const { api, dependencies, controller } = setup();
    await controller.refresh();
    controller.openMerge(launch.id);
    controller.cancelMerge();
    expect(ticketGroupMergeDialog.value).toBeUndefined();
    controller.openMerge(launch.id);
    api.mergeCheckoutGroups.mockRejectedValueOnce(new Error('A source refused the write.'));
    const reads = api.allCheckoutGroups.mock.calls.length;
    await controller.submitMerge();
    expect(dependencies.showToast).toHaveBeenCalledWith(
      'Merging Launch readiness into Design system failed: A source refused the write.',
    );
    expect(ticketGroupOperation.value).toBeUndefined();
    expect(api.allCheckoutGroups.mock.calls.length).toBe(reads + 1);
    // A group with no other group has nothing to merge into.
    const single = setup([launch]);
    await single.controller.refresh();
    single.controller.openMerge(launch.id);
    expect(ticketGroupMergeDialog.value).toBeUndefined();
  });

  it('deletes only after confirmation, naming what happens to the tickets', async () => {
    const { api, dependencies, controller } = setup();
    await controller.refresh();
    dependencies.confirm.mockResolvedValueOnce(false);
    await controller.remove(launch.id);
    expect(dependencies.confirm).toHaveBeenCalledWith({
      title: 'Delete “Launch readiness”?',
      message: '18 tickets will stay in their sources without a group.',
      confirmLabel: 'Delete group',
      tone: 'danger',
    });
    expect(api.deleteCheckoutGroup).not.toHaveBeenCalled();
    await controller.remove(launch.id);
    expect(api.deleteCheckoutGroup).toHaveBeenCalledWith('project', launch.id);
    expect(dependencies.showToast).toHaveBeenCalledWith(
      'Deleted “Launch readiness”; 18 tickets no longer have a group.',
    );
    // An empty group says so, and its toast does too.
    api.deleteCheckoutGroup.mockResolvedValueOnce({ name: 'Future work', updated: 0 });
    await controller.remove(future.id);
    expect(dependencies.confirm).toHaveBeenLastCalledWith(
      expect.objectContaining({ message: 'No tickets are in this group.' }),
    );
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Deleted “Future work”.');
    api.deleteCheckoutGroup.mockRejectedValueOnce(new Error('Gone.'));
    await controller.remove(design.id);
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Deleting Design system failed: Gone.');
  });

  it('HS2-BR75V8 prunes the selection to the groups a read still lists', async () => {
    const { dependencies, select, controller } = setup();
    select(launch.id, 'gone');
    await controller.refresh();
    expect(dependencies.pruneSelection).toHaveBeenLastCalledWith('project', [
      launch.id,
      design.id,
      future.id,
      legacy.id,
    ]);
    expect(dependencies.selectedIds('project')).toEqual([launch.id]);
    expect(controller.listedIds('project')).toEqual([launch.id, design.id, future.id, legacy.id]);
  });
});

describe('Ticket groups batch actions (HS2-4RBNTY)', () => {
  it('merges every selected group into the one chosen among them, one source at a time', async () => {
    const { api, dependencies, select, controller } = setup();
    await controller.refresh();
    // Fewer than two selected groups is not a batch.
    select(launch.id);
    controller.openMergeSelected();
    expect(ticketGroupMergeDialog.value).toBeUndefined();
    // The dialog lists the selection in display order; a legacy group can move but cannot receive.
    select(future.id, launch.id, legacy.id);
    controller.openMergeSelected();
    expect(ticketGroupMergeDialog.value).toMatchObject({
      groups: [
        { id: launch.id, name: 'Launch readiness', count: 18 },
        { id: future.id, name: 'Future work', count: 0 },
        { id: legacy.id, name: 'Old name', count: 1 },
      ],
      destinations: [
        { id: launch.id, name: 'Launch readiness' },
        { id: future.id, name: 'Future work' },
      ],
      into: launch.id,
    });
    controller.chooseMergeDestination(legacy.id);
    expect(ticketGroupMergeDialog.value?.into).toBe(launch.id);
    controller.chooseMergeDestination(future.id);
    api.mergeCheckoutGroups
      .mockResolvedValueOnce({ id: future.id, name: future.name, updated: 18 })
      .mockResolvedValueOnce({ id: future.id, name: future.name, updated: 1 });
    await controller.submitMerge();
    expect(api.mergeCheckoutGroups.mock.calls).toEqual([
      ['project', launch.id, future.id, true],
      ['project', legacy.id, future.id, true],
    ]);
    expect(dependencies.showToast).toHaveBeenCalledWith(
      'Moved 19 tickets into “Future work” and removed “Launch readiness”, “Old name”.',
    );
    expect(ticketGroupOperation.value).toBeUndefined();
    // Merging only empty groups says nothing moved.
    await controller.refresh();
    select(future.id, design.id);
    controller.openMergeSelected();
    controller.chooseMergeDestination(design.id);
    api.mergeCheckoutGroups.mockResolvedValueOnce({ id: design.id, name: design.name, updated: 0 });
    await controller.submitMerge();
    expect(dependencies.showToast).toHaveBeenLastCalledWith(
      'Removed “Future work”; it had no tickets to move into “Design system”.',
    );
  });

  it('stops a batch merge at the first failure and says how far it got', async () => {
    const { api, dependencies, select, controller } = setup();
    await controller.refresh();
    select(launch.id, design.id, future.id);
    controller.openMergeSelected();
    let running: unknown;
    api.mergeCheckoutGroups
      .mockImplementationOnce(() => {
        running = ticketGroupOperation.value;
        return Promise.resolve({ id: launch.id, name: launch.name, updated: 7 });
      })
      .mockRejectedValueOnce(new Error('A source refused the write.'));
    await controller.submitMerge();
    // Every selected group is busy while it runs.
    expect(running).toEqual({
      projectId: 'project',
      projectName: 'Project',
      groupIds: [launch.id, design.id, future.id],
      title: 'Merging 2 groups into Launch readiness',
    });
    expect(api.mergeCheckoutGroups).toHaveBeenCalledTimes(2);
    expect(dependencies.showToast).toHaveBeenCalledWith(
      'Merging 2 groups into Launch readiness failed: A source refused the write. (1 of 2 groups were merged first)',
    );
    // Only listed groups count: a selection of one id group and nothing else cannot merge.
    select(legacy.id, 'gone');
    controller.openMergeSelected();
    expect(ticketGroupMergeDialog.value).toBeUndefined();
  });

  it('deletes every selected group after one confirmation', async () => {
    const { api, dependencies, select, controller } = setup();
    await controller.refresh();
    select(launch.id, future.id);
    dependencies.confirm.mockResolvedValueOnce(false);
    await controller.removeSelected();
    expect(dependencies.confirm).toHaveBeenCalledWith({
      title: 'Delete 2 groups?',
      message:
        '“Launch readiness”, “Future work” will be deleted. 18 tickets will stay in their sources without a group.',
      confirmLabel: 'Delete groups',
      tone: 'danger',
    });
    expect(api.deleteCheckoutGroup).not.toHaveBeenCalled();
    api.deleteCheckoutGroup
      .mockResolvedValueOnce({ name: launch.name, updated: 18 })
      .mockResolvedValueOnce({ name: future.name, updated: 0 });
    await controller.removeSelected();
    expect(api.deleteCheckoutGroup.mock.calls).toEqual([
      ['project', launch.id],
      ['project', future.id],
    ]);
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Deleted 2 groups; 18 tickets no longer have a group.');
    // Empty groups say so; a failure part-way reports progress.
    select(design.id, future.id);
    dependencies.confirm.mockClear();
    api.deleteCheckoutGroup
      .mockResolvedValueOnce({ name: design.name, updated: 0 })
      .mockRejectedValueOnce(new Error('Gone.'));
    await controller.removeSelected();
    expect(dependencies.showToast).toHaveBeenLastCalledWith(
      'Deleting 2 groups failed: Gone. (1 of 2 groups were deleted first)',
    );
  });

  it('treats a single selected group as Delete group… and an empty selection as nothing', async () => {
    const { api, dependencies, select, controller } = setup();
    await controller.refresh();
    select();
    await controller.removeSelected();
    expect(dependencies.confirm).not.toHaveBeenCalled();
    select(future.id);
    api.deleteCheckoutGroup.mockResolvedValueOnce({ name: future.name, updated: 0 });
    await controller.removeSelected();
    expect(dependencies.confirm).toHaveBeenCalledWith(expect.objectContaining({ title: 'Delete “Future work”?' }));
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Deleted “Future work”.');
  });
});

describe('Ticket groups Migrate Groups… (HS2-9MDX5N)', () => {
  const second = group('Board', 'Board', 3, { legacy: true });

  it('migrates every legacy group after one confirmation, with the banner up, then re-reads', async () => {
    const { api, dependencies, controller } = setup([launch, legacy, second]);
    await controller.refresh();
    dependencies.confirm.mockResolvedValueOnce(false);
    await controller.migrate();
    expect(dependencies.confirm).toHaveBeenCalledWith({
      title: 'Migrate 2 groups?',
      message: '“Old name”, “Board” get group ids, and 4 tickets are updated to use them. Tickets keep their groups.',
      confirmLabel: 'Migrate Groups',
    });
    expect(api.migrateCheckoutGroups).not.toHaveBeenCalled();

    const answer = deferred<{ created: number; reused: number; updated: number }>();
    api.migrateCheckoutGroups.mockReturnValueOnce(answer.promise);
    const running = controller.migrate();
    await vi.waitFor(() => {
      expect(api.migrateCheckoutGroups).toHaveBeenCalledWith('project');
    });
    expect(ticketGroupOperation.value).toEqual({
      projectId: 'project',
      projectName: 'Project',
      groupIds: [legacy.id, second.id],
      title: 'Migrating groups',
    });
    const reads = api.allCheckoutGroups.mock.calls.length;
    answer.resolve({ created: 1, reused: 1, updated: 4 });
    await running;
    expect(ticketGroupOperation.value).toBeUndefined();
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Migrated 2 groups; 4 tickets updated.');
    expect(api.allCheckoutGroups.mock.calls.length).toBe(reads + 1);
    expect(dependencies.refreshTicketGroups).toHaveBeenCalled();
    expect(dependencies.refreshProject).toHaveBeenCalled();
  });

  it('names one legacy group, and one with no tickets, in the question', async () => {
    const { dependencies, controller } = setup([launch, legacy]);
    await controller.refresh();
    await controller.migrate();
    expect(dependencies.confirm).toHaveBeenLastCalledWith(
      expect.objectContaining({
        title: 'Migrate “Old name”?',
        message: '“Old name” gets a group id, and 1 ticket is updated to use it. Tickets keep their groups.',
      }),
    );
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Migrated 1 group; 1 ticket updated.');
    const empty = setup([group('Idle', 'Idle', 0, { legacy: true })]);
    empty.api.migrateCheckoutGroups.mockResolvedValueOnce({ created: 0, reused: 0, updated: 0 });
    await empty.controller.refresh();
    await empty.controller.migrate();
    expect(empty.dependencies.confirm).toHaveBeenLastCalledWith(
      expect.objectContaining({ message: '“Idle” gets a group id. Tickets keep their groups.' }),
    );
    expect(empty.dependencies.showToast).toHaveBeenLastCalledWith('No groups needed migrating.');
  });

  it('keeps a failure beside the notice after the re-read, and clears it on the next attempt', async () => {
    const { api, dependencies, controller } = setup([launch, legacy]);
    await controller.refresh();
    api.migrateCheckoutGroups.mockRejectedValueOnce(new Error('The store is locked.'));
    await controller.migrate();
    expect(dependencies.showToast).toHaveBeenLastCalledWith('Migrating groups failed: The store is locked.');
    expect(ticketGroupSettingsByProject.value.project).toEqual({
      groups: [launch, legacy],
      migrationError: 'Migrating groups failed: The store is locked.',
    });
    // The next attempt clears the failure before it runs; a successful re-read keeps it cleared.
    const answer = deferred<{ created: number; reused: number; updated: number }>();
    api.migrateCheckoutGroups.mockReturnValueOnce(answer.promise);
    const running = controller.migrate();
    await vi.waitFor(() => {
      expect(ticketGroupSettingsByProject.value.project?.migrationError).toBeUndefined();
    });
    answer.resolve({ created: 1, reused: 0, updated: 1 });
    await running;
    expect(ticketGroupSettingsByProject.value.project?.migrationError).toBeUndefined();
  });

  it('does nothing without legacy groups, without a project, or while a group change runs', async () => {
    const plain = setup([launch, design]);
    await plain.controller.refresh();
    await plain.controller.migrate();
    expect(plain.dependencies.confirm).not.toHaveBeenCalled();

    const { api, dependencies, controller } = setup([launch, legacy]);
    await controller.refresh();
    ticketGroupOperation.value = { projectId: 'other', groupIds: [], title: 'Deleting Alpha' };
    await controller.migrate();
    expect(dependencies.confirm).not.toHaveBeenCalled();
    // A change that starts while the question is open wins; the migration does not start.
    ticketGroupOperation.value = undefined;
    dependencies.confirm.mockImplementationOnce(() => {
      ticketGroupOperation.value = { projectId: 'other', groupIds: [], title: 'Deleting Alpha' };
      return Promise.resolve(true);
    });
    await controller.migrate();
    expect(api.migrateCheckoutGroups).not.toHaveBeenCalled();

    const none = setup([legacy]);
    none.dependencies.project = () => undefined as unknown as Project;
    const detached = createTicketGroupSettingsController(none.dependencies);
    await detached.migrate();
    expect(none.dependencies.confirm).not.toHaveBeenCalled();
  });
});
