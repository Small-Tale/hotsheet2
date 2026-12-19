import { signal } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import { ApiHttpError } from './api';
import type { Project } from './interactions/types';
import { createPermissionDecisionWorkflow } from './permission-decision-workflow';
import {
  automationDecides,
  permissionBadgesProjectTab,
  PermissionInbox,
  permissionShownInProject,
  THIS_MACHINE_LABEL,
  VisiblePermissionTimer,
  type WirePermissionRequest,
} from './permission-notifications';
import { remoteProjectId } from './remote-projects/identity';
import { defined } from './test-defined';

const project = (id: string): Project => ({
  id,
  name: id,
  root: `/work/${id}`,
  apiPath: `/api/${id}`,
  stores: [],
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
});
const request = (id: number, action = 'same'): WirePermissionRequest => ({
  id,
  project: 'a',
  connection: 'c',
  tool: 'Bash',
  action,
});
function setup() {
  const projects = signal([project('a'), project('b')]),
    inbox = new PermissionInbox(),
    timer = new VisiblePermissionTimer(),
    persist = vi.fn(),
    updateTimer = vi.fn(),
    clear = vi.fn(),
    load = vi.fn().mockResolvedValue({ requests: [], connections: [] }),
    send = vi.fn().mockResolvedValue(undefined);
  const workflow = createPermissionDecisionWorkflow({
    projects,
    inbox,
    timer,
    persistHistory: persist,
    updateTimer,
    clearDescription: clear,
    load,
    send,
  });
  return { projects, inbox, timer, persist, updateTimer, clear, load, send, workflow };
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

describe('permission decision workflow (HS2-GGJ57M)', () => {
  it('forwards the reviewed matcher only with a remembered decision', async () => {
    const { projects, inbox, send, workflow } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1)], []);
    const pattern = { version: 1 as const, kind: 'template' as const, expression: 'npm run {{token}}' };
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'allow', 'chat', false, true, undefined, pattern);
    expect(send).toHaveBeenCalledWith(
      projects.value[0],
      expect.objectContaining({ id: 1 }),
      'allow',
      'chat',
      undefined,
      pattern,
      false,
    );
  });
  it('groups remembered answers into one send and marks rules stale', async () => {
    const { projects, inbox, send, workflow } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1), request(2)], []);
    workflow.freshPermissionRules.value = new Set(['a', 'b']);
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'allow', 'always', false, true, 'safe command');
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledWith(
      projects.value[0],
      expect.objectContaining({ id: 1 }),
      'allow',
      'always',
      'safe command',
      undefined,
      false,
    );
    expect(inbox.pending()).toEqual([]);
    expect(workflow.freshPermissionRules.value.size).toBe(0);
    expect(inbox.history().map((item) => item.id)).toEqual([1, 2]);
  });

  it('forwards the automatic Allow Once review continuation flag (HS2-WZK2QK)', async () => {
    const { projects, inbox, send, workflow } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1)], []);
    await workflow.resolvePermission(
      defined(inbox.pending()[0]),
      'allow',
      'once',
      true,
      false,
      undefined,
      undefined,
      true,
    );
    expect(send).toHaveBeenCalledWith(
      projects.value[0],
      expect.objectContaining({ id: 1 }),
      'allow',
      'once',
      undefined,
      undefined,
      true,
    );
    expect(inbox.pending()).toEqual([]);
  });

  it('sends once per grouped one-time answer and restores only a failed request', async () => {
    const { projects, inbox, send, workflow } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1), request(2)], []);
    send.mockImplementation(async (_project, item) => {
      if (item.id === 2) throw new Error('offline');
    });
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'deny', 'once');
    expect(send).toHaveBeenCalledTimes(2);
    expect(inbox.pending().map((item) => item.id)).toEqual([2]);
    expect(workflow.permissionResolutionErrors.value['a:2']).toContain('offline');
    send.mockResolvedValue(undefined);
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'deny', 'once');
    expect(inbox.pending()).toEqual([]);
    expect(workflow.permissionResolutionErrors.value['a:2']).toBeUndefined();
  });

  it('cancels a failed automatic answer and treats a missing request as externally resolved', async () => {
    const { projects, inbox, timer, send, workflow } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1)], []);
    send.mockRejectedValueOnce(new Error('disconnected'));
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'allow', 'once', true);
    expect(timer.isCancelled('a:1')).toBe(true);
    expect(inbox.pending().map((item) => item.key)).toEqual(['a:1']);
    send.mockRejectedValueOnce(new ApiHttpError('Gone', 404));
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'allow', 'once');
    expect(inbox.pending()).toEqual([]);
    expect(workflow.permissionResolutionErrors.value['a:1']).toBeUndefined();
  });

  it('reconciles empty, refill, project removal, and server resolution in sequence', async () => {
    const { projects, inbox, load, workflow, clear } = setup();
    load.mockResolvedValueOnce({ requests: [request(1)], connections: [] });
    await workflow.refreshPermissions('a');
    expect(inbox.pending().map((item) => item.key)).toEqual(['a:1']);
    load.mockResolvedValueOnce({ requests: [], connections: [] });
    await workflow.refreshPermissions('a');
    expect(inbox.pending()).toEqual([]);
    expect(clear).toHaveBeenCalledWith('a:1');
    load.mockResolvedValueOnce({ requests: [request(2)], connections: [] });
    await workflow.refreshPermissions('a');
    expect(inbox.pending().map((item) => item.key)).toEqual(['a:2']);
    workflow.serverResolvedPermission('a:2', { decision: 'deny', scope: 'always' });
    expect(inbox.pending()).toEqual([]);
    workflow.freshPermissionRules.value = new Set(['a', 'b']);
    workflow.markPermissionRulesStale('a');
    expect([...workflow.freshPermissionRules.value]).toEqual(['b']);
    inbox.reconcile(defined(projects.value[0]), [request(3)], []);
    projects.value = [project('b')];
    await workflow.refreshPermissions('a');
    // The full refresh drops requests owned by a closed project.
    await workflow.refreshPermissions();
    expect(inbox.pending()).toEqual([]);
  });

  it('counts a machine-wide checkout request only toward its own project (HS2-H8TDMP)', async () => {
    const { inbox, load, workflow } = setup();
    const pending = (projectId: string) => inbox.pending().filter((item) => item.projectId === projectId).length;
    const asked = (id: number, checkout: string): WirePermissionRequest => ({
      ...request(id, `action ${id}`),
      project: `checkout:${checkout}`,
    });
    // Every project reads the same server-wide /permissions list.
    load.mockResolvedValue({ requests: [asked(1, 'a')], connections: [] });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => item.key)).toEqual(['a:1']);
    expect([pending('a'), pending('b')]).toEqual([1, 0]);
    load.mockResolvedValue({ requests: [asked(1, 'a'), asked(2, 'b'), asked(3, 'b')], connections: [] });
    await workflow.refreshPermissions();
    expect([pending('a'), pending('b')]).toEqual([1, 2]);
    // Clearing one project's request leaves the other's count, and a new request counts again.
    load.mockResolvedValue({ requests: [asked(2, 'b'), asked(3, 'b')], connections: [] });
    await workflow.refreshPermissions();
    expect([pending('a'), pending('b')]).toEqual([0, 2]);
    load.mockResolvedValue({ requests: [asked(2, 'b'), asked(3, 'b'), asked(4, 'a')], connections: [] });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => item.key)).toEqual(['b:2', 'b:3', 'a:4']);
  });

  it('rejects an out-of-order snapshot after an optimistic decision and refreshes again', async () => {
    const { projects, inbox, load, workflow, send } = setup();
    inbox.reconcile(defined(projects.value[0]), [request(1)], []);
    const old = deferred<{ requests: WirePermissionRequest[]; connections: [] }>();
    load.mockReturnValueOnce(old.promise).mockResolvedValueOnce({ requests: [], connections: [] });
    const refresh = workflow.refreshPermissions('a');
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'allow', 'once');
    expect(send).toHaveBeenCalledTimes(1);
    old.resolve({ requests: [request(1)], connections: [] });
    await refresh;
    await vi.waitFor(() => {
      expect(load).toHaveBeenCalledTimes(2);
    });
    expect(inbox.pending()).toEqual([]);
  });
});

describe('unattributed permission requests in machine scope (HS2-VA5MGY)', () => {
  const unattributed = (id: number, identity?: string): WirePermissionRequest => ({
    ...request(id, `machine ${id}`),
    project: identity,
    connection: '',
  });
  const badges = (inbox: PermissionInbox, projectId: string) =>
    inbox.pending().filter((item) => permissionBadgesProjectTab(item, projectId)).length;
  const shown = (inbox: PermissionInbox, projectId: string) =>
    inbox.pending().filter((item) => permissionShownInProject(item, projectId)).length;

  it('lists a request naming no open project once, badges no tab, and answers it once', async () => {
    const { projects, inbox, load, send, workflow } = setup();
    // Every project tab reads the same machine-wide list: no identity, an unregistered terminal, a closed checkout.
    load.mockResolvedValue({
      requests: [
        unattributed(1),
        unattributed(2, 'unregistered:/Users/synthetic/elsewhere'),
        unattributed(3, 'checkout:closed'),
      ],
      connections: [],
    });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => item.key)).toEqual(['machine:local:1', 'machine:local:2', 'machine:local:3']);
    expect(inbox.pending().every((item) => item.machineScope === 'machine:local' && item.projectId === 'a')).toBe(true);
    expect(inbox.pending()[0]?.projectName).toBe(THIS_MACHINE_LABEL);
    expect([badges(inbox, 'a'), badges(inbox, 'b')]).toEqual([0, 0]);
    expect([shown(inbox, 'a'), shown(inbox, 'b')]).toEqual([3, 3]);
    expect(automationDecides(defined(inbox.pending()[0]))).toBe(false);

    // One answer posts once, through the carrier tab's API.
    await workflow.resolvePermission(defined(inbox.pending()[0]), 'deny', 'once');
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledWith(
      projects.value[0],
      expect.objectContaining({ id: 1 }),
      'deny',
      'once',
      undefined,
      undefined,
      false,
    );
    expect(inbox.history()[0]).toMatchObject({ key: 'machine:local:1', decision: 'deny' });

    // A single tab's refresh reconciles the machine scope too; a withdrawn request is retired once.
    load.mockResolvedValue({ requests: [unattributed(3, 'checkout:closed')], connections: [] });
    await workflow.refreshPermissions('b');
    expect(inbox.pending().map((item) => item.key)).toEqual(['machine:local:3']);
    // The server's resolution event clears it by its machine key.
    workflow.serverResolvedPermission('machine:local:3', { decision: 'allow', scope: 'once' });
    expect(inbox.pending()).toEqual([]);
  });

  it('keeps own requests per project beside machine ones, and follows the first open tab', async () => {
    const { projects, inbox, load, workflow } = setup();
    load.mockResolvedValue({ requests: [request(1), unattributed(2)], connections: [] });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => item.key)).toEqual(['a:1', 'machine:local:2']);
    expect([badges(inbox, 'a'), badges(inbox, 'b')]).toEqual([1, 0]);
    expect([shown(inbox, 'a'), shown(inbox, 'b')]).toEqual([2, 1]);
    // A failed read of the carrier keeps the machine request; the other tab's read still lists it once.
    load.mockImplementation(async (current: Project) => {
      if (current.id === 'a') throw new Error('offline');
      return { requests: [request(1), unattributed(2)], connections: [] };
    });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => item.key)).toEqual(['machine:local:2']);
    // Closing the carrier moves the request to the next tab on the machine; closing every tab drops it.
    load.mockResolvedValue({ requests: [unattributed(2)], connections: [] });
    projects.value = [project('b')];
    await workflow.refreshPermissions();
    expect(inbox.pending()).toMatchObject([{ key: 'machine:local:2', projectId: 'b' }]);
    projects.value = [];
    await workflow.refreshPermissions();
    expect(inbox.pending()).toEqual([]);
  });

  it('keeps each remote machine in its own scope, labelled with its host', async () => {
    const binding = '01M5Y379SCRHHP6X4V523FXDJR',
      remote: Project = { ...project(remoteProjectId(binding, 'r')), remoteHost: 'synthetic-host' };
    const { projects, inbox, load, workflow } = setup();
    projects.value = [project('a'), remote];
    load.mockResolvedValue({ requests: [unattributed(7)], connections: [] });
    await workflow.refreshPermissions();
    expect(inbox.pending().map((item) => [item.key, item.projectName, item.projectId])).toEqual([
      ['machine:local:7', THIS_MACHINE_LABEL, 'a'],
      [`machine:${binding}:7`, 'synthetic-host', remote.id],
    ]);
  });
});
