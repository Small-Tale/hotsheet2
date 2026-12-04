import { describe, expect, it, vi } from 'vitest';

import type { MilestoneSettingsListing } from '../api';
import { parseMilestoneSettingsListing } from '../server-response-parsers';
import { createMilestoneSettings } from './milestone-settings';

const project = { id: 'release', apiPath: '/release' };
const mirror = { id: 'release', apiPath: '/other-server/release' };
const alpha = { id: 'alpha', title: 'Alpha' };
const beta = { id: 'beta', title: 'Beta' };
const canonical: MilestoneSettingsListing = { milestones: [alpha, beta], pinned_ids: [] };
const pinned = { ...canonical, pinned_ids: [alpha.id] };
const moved = { ...pinned, milestones: [beta, alpha] };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function setup() {
  const client = {
    milestoneSettings: vi.fn(() => Promise.resolve(canonical)),
    setMilestonePin: vi.fn(() => Promise.resolve(pinned)),
    moveMilestoneOrder: vi.fn(() => Promise.resolve(moved)),
  };
  return { client, settings: createMilestoneSettings(() => client) };
}

describe('Milestone Settings (HS2-VNQ4AS)', () => {
  it('decodes shared rows and viewer pins through the wire contract', () => {
    expect(parseMilestoneSettingsListing(pinned)).toEqual(pinned);
    expect(() => parseMilestoneSettingsListing({ ...pinned, pinned_ids: [3] })).toThrow();
    expect(() => parseMilestoneSettingsListing({ milestones: [{ id: 'no-title' }], pinned_ids: [] })).toThrow();
  });

  it('replays queued intent on each authoritative response and refreshes after a change event', async () => {
    const { client, settings } = setup();
    const first = deferred<MilestoneSettingsListing>();
    const second = deferred<MilestoneSettingsListing>();
    client.setMilestonePin.mockReturnValueOnce(first.promise);
    client.moveMilestoneOrder.mockReturnValueOnce(second.promise);
    await settings.refresh(project);
    settings.pin(project, alpha.id, true);
    settings.move(project, { milestone_id: beta.id, target_id: alpha.id, placement: 'before' });
    expect(settings.view(project).listing).toEqual(moved);
    expect(client.moveMilestoneOrder).not.toHaveBeenCalled();
    await settings.refresh(project);
    expect(client.milestoneSettings).toHaveBeenCalledTimes(1);
    first.resolve(pinned);
    await vi.waitFor(() => {
      expect(client.moveMilestoneOrder).toHaveBeenCalledTimes(1);
    });
    expect(settings.view(project).listing).toEqual(moved);
    client.milestoneSettings.mockResolvedValueOnce(moved);
    second.resolve(moved);
    await vi.waitFor(() => {
      expect(client.milestoneSettings).toHaveBeenCalledTimes(2);
    });
    expect(settings.view(project)).toMatchObject({ listing: moved, announcement: 'Beta moved to position 1 of 2.' });
  });

  it('isolates same-ID projects on different routes and ignores reads superseded by a write', async () => {
    const { client, settings } = setup();
    await settings.refresh(project);
    const stale = deferred<MilestoneSettingsListing>();
    client.milestoneSettings.mockReturnValueOnce(stale.promise);
    const outdated = settings.refresh(project);
    settings.pin(project, alpha.id, true);
    await settings.refresh(mirror);
    stale.resolve(canonical);
    await outdated;
    expect(settings.view(project).listing).toEqual(pinned);
    expect(settings.view(mirror).listing).toEqual(canonical);
  });

  it('keeps the previous data visible after rejection and retries the same explicit pin', async () => {
    const { client, settings } = setup();
    client.setMilestonePin.mockRejectedValueOnce(Error('Pin rejected'));
    await settings.refresh(project);
    settings.pin(project, alpha.id, true);
    await vi.waitFor(() => {
      expect(settings.view(project).problem).toContain('Pin rejected');
    });
    expect(settings.view(project).listing).toEqual(canonical);
    settings.retry(project);
    await vi.waitFor(() => {
      expect(settings.view(project).announcement).toBe('Pinned Alpha.');
    });
    expect(client.setMilestonePin.mock.calls).toEqual([
      [project.id, alpha.id, true],
      [project.id, alpha.id, true],
    ]);
    expect(settings.view(project).problem).toBeUndefined();
  });

  it('reloads instead of resending a move when another writer has removed its target', async () => {
    const { client, settings } = setup();
    const withoutBeta = { milestones: [alpha], pinned_ids: [] };
    await settings.refresh(project);
    client.moveMilestoneOrder.mockRejectedValueOnce(Error('Milestone not found'));
    client.milestoneSettings.mockResolvedValue(withoutBeta);
    settings.move(project, { milestone_id: alpha.id, target_id: beta.id, placement: 'after' });
    await vi.waitFor(() => {
      expect(settings.view(project)).toMatchObject({
        listing: withoutBeta,
        problem: expect.stringContaining('not found'),
      });
    });
    settings.retry(project);
    await vi.waitFor(() => {
      expect(client.milestoneSettings).toHaveBeenCalledTimes(3);
    });
    expect(client.moveMilestoneOrder).toHaveBeenCalledTimes(1);
    expect(settings.view(project).problem).toBeUndefined();
  });

  it('discards a failed old pin after a newer unpin while retaining an independent pin failure', async () => {
    const { client, settings } = setup();
    const old = deferred<MilestoneSettingsListing>();
    const betaPinned = { ...canonical, pinned_ids: [beta.id] };
    client.setMilestonePin
      .mockReturnValueOnce(old.promise)
      .mockResolvedValueOnce(canonical)
      .mockRejectedValueOnce(Error('Beta pin rejected'))
      .mockResolvedValueOnce(betaPinned);
    await settings.refresh(project);
    settings.pin(project, alpha.id, true);
    settings.pin(project, alpha.id, false);
    settings.pin(project, beta.id, true);
    old.reject(Error('Alpha pin rejected'));
    await vi.waitFor(() => {
      expect(settings.view(project)).toMatchObject({
        listing: canonical,
        problem: expect.stringContaining('Beta pin rejected'),
      });
    });
    settings.retry(project);
    await vi.waitFor(() => {
      expect(settings.view(project)).toMatchObject({ listing: betaPinned, problem: undefined });
    });
    expect(client.setMilestonePin.mock.calls).toEqual([
      [project.id, alpha.id, true],
      [project.id, alpha.id, false],
      [project.id, beta.id, true],
      [project.id, beta.id, true],
    ]);
  });

  it('discards a failed old move when a different row has a newer shared-order move', async () => {
    const { client, settings } = setup();
    const old = deferred<MilestoneSettingsListing>();
    const newest = { ...canonical, milestones: [beta, alpha] };
    const moveAlpha = { milestone_id: alpha.id, target_id: beta.id, placement: 'before' as const };
    const moveBeta = { milestone_id: beta.id, target_id: alpha.id, placement: 'before' as const };
    client.moveMilestoneOrder.mockReturnValueOnce(old.promise).mockResolvedValueOnce(newest);
    await settings.refresh(project);
    client.milestoneSettings.mockResolvedValue(newest);
    settings.move(project, moveAlpha);
    settings.move(project, moveBeta);
    old.reject(Error('Old shared order rejected'));
    await vi.waitFor(() => {
      expect(settings.view(project)).toMatchObject({ listing: newest, announcement: 'Beta moved to position 1 of 2.' });
    });
    expect(settings.view(project).problem).toBeUndefined();
    settings.retry(project);
    expect(client.moveMilestoneOrder.mock.calls).toEqual([
      [project.id, moveAlpha],
      [project.id, moveBeta],
    ]);
  });
});
