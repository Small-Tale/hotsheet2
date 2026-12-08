import { describe, expect, it, vi } from 'vitest';

import { ApiHttpError } from './api';
import {
  createProjectSessionRecovery,
  isProjectSessionLost,
  PROJECT_SESSION_LOST_MESSAGE,
  type ProjectSessionReopenResult,
  reopenProjectSession,
} from './project-session-recovery';
import { remoteProjectId } from './remote-projects/identity';

const project = { id: 'proj-1a2b3c4d5e6f', root: '/Users/synthetic/proj', name: 'proj' };

function deferred() {
  let resolve!: (value: ProjectSessionReopenResult) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<ProjectSessionReopenResult>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('lost project session detection (HS2-6DPA11)', () => {
  it('recognizes the bridge answer from a direct read, a multiplexed poll, and a worker relay', () => {
    expect(isProjectSessionLost(new ApiHttpError(PROJECT_SESSION_LOST_MESSAGE, 404))).toBe(true);
    expect(isProjectSessionLost(new Error(PROJECT_SESSION_LOST_MESSAGE))).toBe(true);
    expect(isProjectSessionLost(new Error('Change poll failed with 404.'))).toBe(false);
    expect(isProjectSessionLost(new Error('Project change WebSocket closed.'))).toBe(false);
    expect(isProjectSessionLost(new TypeError('Failed to fetch'))).toBe(false);
    expect(isProjectSessionLost(PROJECT_SESSION_LOST_MESSAGE)).toBe(false);
    expect(isProjectSessionLost(undefined)).toBe(false);
  });
});

describe('project session recovery (HS2-6DPA11)', () => {
  it('reopens once per episode, wakes the stream, and reopens again after a later restart', async () => {
    const pending = [deferred(), deferred()];
    const reopen = vi.fn(() => pending[reopen.mock.calls.length - 1].promise);
    const recovered = vi.fn(),
      failed = vi.fn();
    const recovery = createProjectSessionRecovery({ reopen, recovered, failed });
    recovery.lost(project);
    // Repeated failures while the reopen runs (the CPU poll, the change poll) start nothing new.
    recovery.lost(project);
    recovery.lost(project);
    expect(reopen).toHaveBeenCalledTimes(1);
    expect(recovered).not.toHaveBeenCalled();
    pending[0].resolve({ ok: true, id: project.id });
    await settle();
    expect(recovered).toHaveBeenCalledExactlyOnceWith(project);
    // The host restarts again later: a new episode reopens again.
    recovery.lost(project);
    expect(reopen).toHaveBeenCalledTimes(2);
    pending[1].resolve({ ok: true, id: project.id });
    await settle();
    expect(recovered).toHaveBeenCalledTimes(2);
    expect(failed).not.toHaveBeenCalled();
  });

  it('reports a failed episode once, keeps retrying on later losses, and reports again after a recovery', async () => {
    const answers: ProjectSessionReopenResult[] = [
      { ok: false, error: 'Could not open project.' },
      { ok: false, error: 'Could not open project.' },
      { ok: true, id: project.id },
      { ok: false, error: 'The folder is gone.' },
    ];
    const reopen = vi.fn(() => Promise.resolve(answers[reopen.mock.calls.length - 1]));
    const recovered = vi.fn(),
      failed = vi.fn();
    const recovery = createProjectSessionRecovery({ reopen, recovered, failed });
    recovery.lost(project);
    await settle();
    expect(failed).toHaveBeenCalledExactlyOnceWith(project, 'Could not open project.');
    // The stream's next backoff retry finds it still lost: another reopen, but no second notice.
    recovery.lost(project);
    await settle();
    expect(reopen).toHaveBeenCalledTimes(2);
    expect(failed).toHaveBeenCalledTimes(1);
    recovery.lost(project);
    await settle();
    expect(recovered).toHaveBeenCalledExactlyOnceWith(project);
    recovery.lost(project);
    await settle();
    expect(failed).toHaveBeenLastCalledWith(project, 'The folder is gone.');
    expect(failed).toHaveBeenCalledTimes(2);
  });

  it('treats a thrown reopen and a reopen under another id as failures', async () => {
    const reopen = vi
      .fn<() => Promise<ProjectSessionReopenResult>>()
      .mockRejectedValueOnce(new Error('network down'))
      .mockResolvedValueOnce({ ok: true, id: 'other-0123456789ab' });
    const recovered = vi.fn(),
      failed = vi.fn();
    const recovery = createProjectSessionRecovery({ reopen, recovered, failed });
    recovery.lost(project);
    await settle();
    expect(failed).toHaveBeenCalledExactlyOnceWith(project, 'network down');
    // Closing the tab ends the episode, so the next one reports again.
    recovery.forget(project.id);
    recovery.lost(project);
    await settle();
    expect(failed).toHaveBeenLastCalledWith(
      project,
      'The host reopened /Users/synthetic/proj as a different project (other-0123456789ab).',
    );
    expect(recovered).not.toHaveBeenCalled();
  });

  it('does nothing once disposed, including for a reopen that settles afterwards', async () => {
    const pending = deferred();
    const reopen = vi.fn(() => pending.promise);
    const recovered = vi.fn(),
      failed = vi.fn();
    const recovery = createProjectSessionRecovery({ reopen, recovered, failed });
    recovery.lost(project);
    recovery.dispose();
    pending.resolve({ ok: true, id: project.id });
    await settle();
    recovery.lost(project);
    expect(reopen).toHaveBeenCalledTimes(1);
    expect(recovered).not.toHaveBeenCalled();
    expect(failed).not.toHaveBeenCalled();
  });
});

describe('reopening a lost project the way it was opened (HS2-NEABX6)', () => {
  const reopeners = () => ({
    local: vi.fn(async (root: string) => ({ ok: true as const, id: `local:${root}` })),
    remote: vi.fn(async (bindingId: string, checkoutId: string) => ({
      ok: true as const,
      id: remoteProjectId(bindingId, checkoutId),
    })),
  });

  it('reopens a local project by its root', async () => {
    const open = reopeners();
    expect(await reopenProjectSession(project, open)).toEqual({ ok: true, id: `local:${project.root}` });
    expect(open.local).toHaveBeenCalledExactlyOnceWith(project.root);
    expect(open.remote).not.toHaveBeenCalled();
  });

  it('reopens a remote-binding tab through its binding and native checkout id, keeping its id', async () => {
    const open = reopeners(),
      id = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'synthetic project/one');
    // A remote tab's root is its composite id; only the parsed binding and checkout are sent.
    expect(await reopenProjectSession({ id, root: id }, open)).toEqual({ ok: true, id });
    expect(open.remote).toHaveBeenCalledExactlyOnceWith('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'synthetic project/one');
    expect(open.local).not.toHaveBeenCalled();
  });

  it('never opens a malformed remote id as a local folder', async () => {
    const open = reopeners();
    const outcome = await reopenProjectSession({ id: 'remote:not-a-binding:x', root: 'remote:not-a-binding:x' }, open);
    expect(outcome.ok).toBe(false);
    expect(open.local).not.toHaveBeenCalled();
    expect(open.remote).not.toHaveBeenCalled();
  });

  it('a remote reopen the host refuses reports once per episode, then recovers on a later success', async () => {
    const id = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'synthetic');
    const tab = { id, root: id, name: 'peer · synthetic' };
    const remote = vi
      .fn<(bindingId: string, checkoutId: string) => Promise<ProjectSessionReopenResult>>()
      .mockRejectedValueOnce(new Error('This remote project is unavailable. Retry discovery.'))
      .mockRejectedValueOnce(new Error('This remote project is unavailable. Retry discovery.'))
      .mockResolvedValueOnce({ ok: true, id });
    const recovered = vi.fn(),
      failed = vi.fn();
    const recovery = createProjectSessionRecovery({
      reopen: (lost: typeof tab) => reopenProjectSession(lost, { local: vi.fn(), remote }),
      recovered,
      failed,
    });
    recovery.lost(tab);
    await settle();
    recovery.lost(tab);
    await settle();
    expect(failed).toHaveBeenCalledExactlyOnceWith(tab, 'This remote project is unavailable. Retry discovery.');
    recovery.lost(tab);
    await settle();
    expect(recovered).toHaveBeenCalledExactlyOnceWith(tab);
    expect(remote).toHaveBeenCalledTimes(3);
  });
});
