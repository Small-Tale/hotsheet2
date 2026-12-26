import { describe, expect, it, vi } from 'vitest';

import type { MilestoneSearchSummary, SettingProvenance } from '../api';
import { createMilestoneWorkFocus, WORK_FOCUS_KEY } from './milestone-work-focus';

const beta = '0000000001',
  next = '0000000002',
  closed = '0000000003',
  missing = '0000000004';
const target = { id: 'release', apiPath: '/release' };
const summary = (
  id: string,
  title: string,
  state: MilestoneSearchSummary['state'] = 'open',
): MilestoneSearchSummary => ({
  id,
  title,
  named: true,
  state,
});
const milestones = [summary(beta, 'Beta'), summary(next, 'Next'), summary(closed, 'Closed', 'closed')];
const provenance = (value: unknown, source: SettingProvenance['source'] = 'shared'): SettingProvenance => ({
  key: WORK_FOCUS_KEY,
  scopes: ['shared'],
  default_scope: 'shared',
  effective: value,
  source,
  layers: { global: null, shared: value, local: null },
  built_in: [],
});
function fixture(value: unknown = null) {
  let shared = provenance(value, value === null ? null : 'shared');
  const read = vi.fn(async () => [shared]);
  const save = vi.fn(async (_id: string, _key: string, _scope: 'global' | 'shared' | 'local', nextValue: unknown) => {
    shared = provenance(nextValue);
    return shared;
  });
  const saved = vi.fn();
  const controller = createMilestoneWorkFocus(() => ({ settingsProvenance: read, saveSettingScope: save }), saved);
  return {
    controller,
    read,
    save,
    saved,
    change: (value: unknown) => {
      shared = provenance(value);
    },
    view: () => controller.view(target, milestones),
  };
}

describe('HS2-6HP49D shared milestone work focus', () => {
  it('applies one exact Shared set, preserves the existing restriction while editing, and clears explicitly', async () => {
    const t = fixture();
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({ applied: [], draft: [], dirty: false, canApply: false });
    t.controller.edit(target, [next, beta]);
    expect(t.view()).toMatchObject({ applied: [], draft: [beta, next], dirty: true, canApply: true });
    expect(t.save).not.toHaveBeenCalled();
    await t.controller.apply(target, milestones);
    expect(t.save).toHaveBeenLastCalledWith(target.id, WORK_FOCUS_KEY, 'shared', [beta, next]);
    t.controller.edit(target, []);
    t.controller.edit(target, [next]);
    expect(t.view()).toMatchObject({ applied: [beta, next], draft: [next] });
    expect(t.save).toHaveBeenCalledTimes(1);
    await t.controller.apply(target, milestones);
    expect(t.view()).toMatchObject({ applied: [next], dirty: false });
    t.controller.edit(target, []);
    await t.controller.apply(target, milestones);
    expect(t.save).toHaveBeenLastCalledWith(target.id, WORK_FOCUS_KEY, 'shared', []);
    expect(t.saved).toHaveBeenCalledTimes(3);
  });

  it('keeps unavailable IDs and explicitly stages repair without widening the confirmed scope', async () => {
    const t = fixture([beta, closed, missing]);
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({
      applied: [beta, closed, missing],
      unavailable: [closed, missing],
      unavailableNames: ['Closed', `Milestone ${missing}`],
      draftUnavailable: true,
      canApply: false,
    });
    // HS2-6HP49D: retained IDs stay enabled chosen choices, so the closed Select summarizes them.
    expect(t.view().choices).toContainEqual({ value: closed, label: 'Closed (unavailable)' });
    expect(t.view().choices).toContainEqual({ value: missing, label: `Milestone ${missing} (unavailable)` });
    t.controller.edit(target, [beta, missing]);
    // A removed unavailable ID leaves the choices, so it cannot be chosen again.
    expect(t.view().choices.map((choice) => choice.value)).not.toContain(closed);
    await t.controller.apply(target, milestones);
    expect(t.save).not.toHaveBeenCalled();
    t.controller.repair(target, milestones);
    expect(t.view()).toMatchObject({ applied: [beta, closed, missing], draft: [beta], canApply: true });
    await t.controller.apply(target, milestones);
    expect(t.save).toHaveBeenLastCalledWith(target.id, WORK_FOCUS_KEY, 'shared', [beta]);
    expect(t.view().unavailable).toEqual([]);
  });

  it('shows malformed and duplicate values as unsafe, even if a clean draft is empty', async () => {
    const t = fixture([beta, beta, 7]);
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({ malformed: true, applied: [beta], canApply: false });
    t.controller.repair(target, milestones);
    expect(t.view()).toMatchObject({ malformed: true, dirty: true, canApply: true });
    await t.controller.apply(target, milestones);
    expect(t.view().malformed).toBe(false);
    t.change(null); // Actual explicit null, not an absent Shared value.
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({ malformed: true, applied: [], canApply: false });
    t.controller.repair(target, milestones);
    expect(t.view()).toMatchObject({ malformed: true, draft: [], dirty: true, canApply: true });
    expect(t.save).toHaveBeenCalledTimes(1);
    await t.controller.apply(target, milestones);
    expect(t.view()).toMatchObject({ malformed: false, applied: [] });
  });

  it('preserves the draft when the shared scope changes elsewhere and requires discarding before another edit', async () => {
    const t = fixture([beta]);
    await t.controller.refresh(target);
    t.controller.edit(target, []);
    t.change([next]);
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({ applied: [next], draft: [], conflict: true, canApply: false });
    t.controller.edit(target, [beta, next]);
    await t.controller.apply(target, milestones);
    expect(t.view().draft).toEqual([]);
    expect(t.save).not.toHaveBeenCalled();
    t.controller.discard(target);
    expect(t.view()).toMatchObject({ applied: [next], draft: [next], conflict: false, dirty: false });
    t.controller.edit(target, [beta]);
    t.change([beta, next]); // The before-write read sees a change not delivered by the event yet.
    await t.controller.apply(target, milestones);
    expect(t.save).not.toHaveBeenCalled();
    expect(t.view()).toMatchObject({ applied: [beta, next], draft: [beta], conflict: true });
  });

  it('fails closed on unreadable or older hosts and retains a failed save for retry', async () => {
    const t = fixture([beta]);
    t.read.mockRejectedValueOnce(new Error('offline'));
    await t.controller.refresh(target);
    expect(t.view()).toMatchObject({ readError: 'offline', applied: undefined, canApply: false });
    t.controller.edit(target, []);
    t.read.mockResolvedValueOnce([]);
    await t.controller.refresh(target);
    expect(t.view().readError).toContain('unavailable');
    await t.controller.refresh(target);
    t.controller.edit(target, [next]);
    expect(t.controller.view(target, undefined).canApply).toBe(false);
    t.read.mockRejectedValueOnce(new Error('cannot reread'));
    t.read.mockRejectedValueOnce(new Error('still unavailable'));
    await t.controller.apply(target, milestones);
    expect(t.view()).toMatchObject({
      applied: [beta],
      draft: [next],
      dirty: true,
      readError: 'still unavailable',
      canApply: false,
    });
    expect(t.save).not.toHaveBeenCalled();
    await t.controller.refresh(target);
    t.save.mockRejectedValueOnce(new Error('settings refused'));
    await t.controller.apply(target, milestones);
    expect(t.view()).toMatchObject({ applied: [beta], draft: [next], dirty: true, writeError: 'settings refused' });
    await t.controller.apply(target, milestones);
    expect(t.view()).toMatchObject({ applied: [next], dirty: false, writeError: undefined });
  });

  it('ignores a stale non-Shared override and scopes delayed reads to the exact project route', async () => {
    const t = fixture([beta]);
    let resolve!: (value: SettingProvenance[]) => void;
    const delayed = new Promise<SettingProvenance[]>((done) => {
      resolve = done;
    });
    t.read.mockReturnValueOnce(delayed);
    const older = t.controller.refresh(target);
    const sameIdOtherHost = { ...target, apiPath: '/other' };
    t.read.mockResolvedValueOnce([provenance([next])]);
    await t.controller.refresh(sameIdOtherHost);
    const override = {
      ...provenance([beta], 'local'),
      effective: [missing],
      layers: { global: null, shared: [beta], local: [missing] },
    };
    t.read.mockResolvedValueOnce([override]);
    await t.controller.refresh(target);
    resolve([provenance([missing])]);
    await older;
    expect(t.view()).toMatchObject({ applied: [beta], malformed: false });
    expect(t.controller.view(sameIdOtherHost, milestones).applied).toEqual([next]);
  });
});
