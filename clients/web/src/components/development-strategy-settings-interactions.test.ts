import { describe, expect, it } from 'vitest';

import type { DevelopmentStrategyReport } from '../api';
import {
  allowanceReason,
  allowIntegration,
  changeDevelopmentStrategyField,
  draftFromDevelopmentReport,
  INTEGRATION_LABELS,
  integrationAllowed,
  NEW_CUSTOM,
  policyFromDevelopmentDraft,
  RED_CI_RECOVERY,
  releaseTrainDraft,
  releaseTrainFromDraft,
  requiredIntegration,
  selectDevelopmentStrategy,
} from './development-strategy-settings-interactions';

const report: DevelopmentStrategyReport = {
  policy: { version: 2, default: 'ticket-assured', green_main_goal_minutes: 360, custom: {} },
  effective: {
    preset: 'ticket-assured',
    source: 'project',
    integration: 'serial',
    local_gate: 'full-local',
    require_green_main_sha: true,
    attribute_red_ci_before_completion: true,
    push_without_receipt: false,
    green_main_goal_minutes: null,
  },
  presets: ['ticket-assured', 'steady-main', 'risk-guided', 'ci-first'],
};

describe('HS2-RCKZSE release train survives the strategy editor', () => {
  const train = { schedule: { time_zone: 'UTC', local_time: '17:00', recurrence: { kind: 'daily' } } };
  const nightly = {
    integration: 'ci-staged' as const,
    local_gate: 'targeted' as const,
    minimum_tier: 'T1' as const,
    browser: false,
    platform: false,
    perf: false,
    test_plan_timing: 'before-work' as const,
    ci_gate: 'CI',
    staging_branch: 'integration',
    red_ci_recovery: 'fallback-to-serial' as const,
    release_train: train,
  };
  const withTrain: DevelopmentStrategyReport = {
    ...report,
    policy: { ...report.policy, version: 3, default_custom: 'nightly', custom: { nightly } },
  };

  it('keeps the train and version 3 through an unrelated edit, and after choosing a built-in', () => {
    const edited = policyFromDevelopmentDraft(
      withTrain.policy,
      changeDevelopmentStrategyField(draftFromDevelopmentReport(withTrain), 'browser', true),
    );
    expect(edited.version).toBe(3);
    expect(edited.custom.nightly).toMatchObject({ browser: true, release_train: train });
    const builtIn = policyFromDevelopmentDraft(
      withTrain.policy,
      selectDevelopmentStrategy(draftFromDevelopmentReport(withTrain), 'steady-main', withTrain.policy),
    );
    expect(builtIn.version).toBe(3);
    expect(builtIn.custom.nightly?.release_train).toEqual(train);
  });

  it('drops the train and returns to version 2 when the strategy leaves ci-staged', () => {
    let draft = changeDevelopmentStrategyField(draftFromDevelopmentReport(withTrain), 'integration', 'serial');
    draft = changeDevelopmentStrategyField(draft, 'red_ci_recovery', 'attribute-and-retry');
    const saved = policyFromDevelopmentDraft(withTrain.policy, draft);
    expect(saved.custom.nightly?.release_train).toBeUndefined();
    expect(saved.version).toBe(2);
  });
});

describe('HS2-15VJSS release train editor', () => {
  const nightly = {
    integration: 'ci-staged' as const,
    local_gate: 'targeted' as const,
    minimum_tier: 'T1' as const,
    browser: false,
    platform: false,
    perf: false,
    test_plan_timing: 'before-work' as const,
    ci_gate: 'CI',
    staging_branch: 'integration',
    red_ci_recovery: 'fallback-to-serial' as const,
  };
  const staged: DevelopmentStrategyReport = {
    ...report,
    policy: { ...report.policy, default_custom: 'nightly', custom: { nightly } },
  };
  const weekly = {
    time_zone: 'America/New_York',
    local_time: '17:00',
    recurrence: { kind: 'weekly' as const, start_date: '2027-01-04', every: 1, weekdays: [1, 2, 3, 4, 5] },
  };
  const edit = (
    draft: ReturnType<typeof draftFromDevelopmentReport>,
    ...changes: Array<[string, string | boolean | string[]]>
  ) => changes.reduce((next, [field, value]) => changeDevelopmentStrategyField(next, field, value), draft);

  it('reads no train, a command-only train and a scheduled train into the draft', () => {
    expect(draftFromDevelopmentReport(staged).train).toMatchObject({ enabled: false, scheduled: false, edited: false });
    expect(releaseTrainDraft({})).toMatchObject({ enabled: true, scheduled: false, saved: {} });
    const scheduled = releaseTrainDraft({ schedule: weekly });
    expect(scheduled).toMatchObject({ enabled: true, scheduled: true, edited: false });
    expect(scheduled.schedule).toMatchObject({
      scheduleType: 'repeating',
      repeats: 'weekly',
      weekdays: [1, 2, 3, 4, 5],
      time: '17:00',
      timeZone: 'America/New_York',
      startDate: '2027-01-04',
    });
    // The custom draft never carries the policy object itself.
    expect(
      'release_train' in
        draftFromDevelopmentReport({
          ...staged,
          policy: { ...staged.policy, custom: { nightly: { ...nightly, release_train: {} } } },
        }).custom,
    ).toBe(false);
  });

  it('writes a command-only train at version 3, and unchecking returns to version 2', () => {
    const on = policyFromDevelopmentDraft(
      staged.policy,
      edit(draftFromDevelopmentReport(staged), ['releaseTrain', true]),
    );
    expect(on.version).toBe(3);
    expect(on.custom.nightly?.release_train).toEqual({});
    const reread: DevelopmentStrategyReport = { ...staged, policy: on };
    const off = policyFromDevelopmentDraft(on, edit(draftFromDevelopmentReport(reread), ['releaseTrain', false]));
    expect(off.custom.nightly?.release_train).toBeUndefined();
    expect(off.version).toBe(2);
  });

  it('round-trips a scheduled train through the shared recurrence fields', () => {
    const draft = edit(
      draftFromDevelopmentReport(staged),
      ['releaseTrain', true],
      ['trainScheduled', true],
      ['train-schedule-timeZone', 'Europe/Berlin'],
      ['train-schedule-time', '18:30'],
      ['train-schedule-weekdays', ['1', '3', '5']],
      ['train-schedule-startDate', '2027-02-01'],
    );
    const saved = policyFromDevelopmentDraft(staged.policy, draft);
    expect(saved.version).toBe(3);
    expect(saved.custom.nightly?.release_train).toEqual({
      schedule: {
        time_zone: 'Europe/Berlin',
        local_time: '18:30',
        recurrence: { kind: 'weekly', start_date: '2027-02-01', every: 1, weekdays: [1, 3, 5] },
      },
    });
    // Read back, then saved without a train edit, the schedule is written exactly as it was read.
    const reread = draftFromDevelopmentReport({ ...staged, policy: saved });
    expect(reread.train).toMatchObject({ enabled: true, scheduled: true, edited: false });
    expect(policyFromDevelopmentDraft(saved, edit(reread, ['browser', true])).custom.nightly?.release_train).toEqual(
      saved.custom.nightly?.release_train,
    );
    // Turning the schedule off leaves a command-only train.
    expect(
      policyFromDevelopmentDraft(saved, edit(reread, ['trainScheduled', false])).custom.nightly?.release_train,
    ).toEqual({});
  });

  it('clears the train when integration leaves ci-staged, and keeps it off on return', () => {
    const withTrain = edit(draftFromDevelopmentReport(staged), ['releaseTrain', true], ['trainScheduled', true]);
    const serial = edit(withTrain, ['integration', 'serial']);
    expect(serial.train).toMatchObject({ enabled: false, scheduled: false });
    const back = edit(serial, ['integration', 'ci-staged'], ['staging_branch', 'integration']);
    const saved = policyFromDevelopmentDraft(staged.policy, back);
    expect(saved.custom.nightly?.release_train).toBeUndefined();
    expect(saved.version).toBe(2);
  });

  it('names the field to fix for a bad time, a missing zone or no weekday', () => {
    const scheduled = edit(draftFromDevelopmentReport(staged), ['releaseTrain', true], ['trainScheduled', true]);
    expect(() => policyFromDevelopmentDraft(staged.policy, edit(scheduled, ['train-schedule-time', '5pm']))).toThrow(
      'Departure time must be 24-hour HH:mm, such as 17:00.',
    );
    expect(() => policyFromDevelopmentDraft(staged.policy, edit(scheduled, ['train-schedule-time', '24:00']))).toThrow(
      'HH:mm',
    );
    expect(() => policyFromDevelopmentDraft(staged.policy, edit(scheduled, ['train-schedule-timeZone', ' ']))).toThrow(
      'Choose a time zone for scheduled departures.',
    );
    expect(() => policyFromDevelopmentDraft(staged.policy, edit(scheduled, ['train-schedule-weekdays', []]))).toThrow(
      'Choose at least one weekday for scheduled departures.',
    );
    // A command-only train needs no schedule fields.
    expect(releaseTrainFromDraft({ ...scheduled.train, scheduled: false })).toEqual({});
  });

  it('ignores a list value for an ordinary field', () => {
    const draft = draftFromDevelopmentReport(staged);
    expect(changeDevelopmentStrategyField(draft, 'name', ['x'])).toBe(draft);
  });
});

describe('HS2-NBDXPW development strategy draft', () => {
  it('selects a built-in without deleting saved named policies', () => {
    const draft = selectDevelopmentStrategy(draftFromDevelopmentReport(report), 'steady-main', report.policy);
    expect(policyFromDevelopmentDraft(report.policy, draft)).toEqual({
      ...report.policy,
      version: 2,
      default: 'steady-main',
      green_main_goal_minutes: 360,
      custom: {},
    });
  });

  it('keeps custom edits local, validates numeric shape, and sends required fields to the shared server', () => {
    let draft = selectDevelopmentStrategy(draftFromDevelopmentReport(report), NEW_CUSTOM, report.policy);
    draft = changeDevelopmentStrategyField(draft, 'name', 'reviewed-fast');
    draft = changeDevelopmentStrategyField(draft, 'integration', 'ci-staged');
    draft = changeDevelopmentStrategyField(draft, 'staging_branch', 'integration');
    draft = changeDevelopmentStrategyField(draft, 'red_ci_recovery', 'fallback-to-serial');
    draft = changeDevelopmentStrategyField(draft, 'browser', true);
    draft = changeDevelopmentStrategyField(draft, 'budget_minutes', '5');
    const saved = policyFromDevelopmentDraft(report.policy, draft);
    expect(saved.default_custom).toBe('reviewed-fast');
    expect(saved.custom['reviewed-fast']).toMatchObject({
      integration: 'ci-staged',
      staging_branch: 'integration',
      browser: true,
      budget_minutes: 5,
      red_ci_recovery: 'fallback-to-serial',
    });
    expect(report.policy.custom).toEqual({});
    expect(() => policyFromDevelopmentDraft(report.policy, { ...draft, greenGoal: 'NaN' })).toThrow('Green main goal');
    expect(() => policyFromDevelopmentDraft(report.policy, { ...draft, name: 'Ticket Assured' })).toThrow(
      'Custom strategy name',
    );
  });

  it('HS2-ZGS7JP selects CI First, sets or clears its budget, and refuses an out-of-range budget', () => {
    let draft = selectDevelopmentStrategy(draftFromDevelopmentReport(report), 'ci-first', report.policy);
    expect(draft.bestEffortBudget).toBe('');
    expect(policyFromDevelopmentDraft(report.policy, draft)).toEqual({
      ...report.policy,
      version: 2,
      default: 'ci-first',
      custom: {},
    });
    draft = changeDevelopmentStrategyField(draft, 'bestEffortBudget', '15');
    const saved = policyFromDevelopmentDraft(report.policy, draft);
    expect(saved.default).toBe('ci-first');
    expect(saved.best_effort_budget_minutes).toBe(15);
    expect(saved.default_custom).toBeUndefined();
    // Reloading the saved policy restores the field; clearing it returns to the default.
    const reloaded = draftFromDevelopmentReport({ ...report, policy: saved });
    expect(reloaded.bestEffortBudget).toBe('15');
    const cleared = policyFromDevelopmentDraft(saved, changeDevelopmentStrategyField(reloaded, 'bestEffortBudget', ''));
    expect(cleared.best_effort_budget_minutes).toBeUndefined();
    for (const invalid of ['0', '1441', '2.5'])
      expect(() =>
        policyFromDevelopmentDraft(report.policy, changeDevelopmentStrategyField(draft, 'bestEffortBudget', invalid)),
      ).toThrow('Best-effort local budget');
    expect(() =>
      policyFromDevelopmentDraft(report.policy, { ...draft, selection: NEW_CUSTOM, name: 'ci-first' }),
    ).toThrow('distinct custom strategy name');
  });

  it('loads an existing custom profile and allows returning to a built-in', () => {
    const profile = policyFromDevelopmentDraft(report.policy, {
      ...draftFromDevelopmentReport(report),
      selection: NEW_CUSTOM,
      name: 'focused',
    });
    const customReport = { ...report, policy: profile };
    const existing = draftFromDevelopmentReport(customReport);
    expect(existing.selection).toBe('focused');
    expect(existing.custom.integration).toBe('serial');
    const builtIn = selectDevelopmentStrategy(existing, 'risk-guided', profile);
    expect(policyFromDevelopmentDraft(profile, builtIn).default_custom).toBeUndefined();
    expect(policyFromDevelopmentDraft(profile, builtIn).custom['focused']).toBeDefined();
  });
});

describe('HS2-N0KNHK integration allowance for a strategy selection', () => {
  const serialOnly = { default: 'serial' as const, allowed: [] };

  it('names the integration mode each preset and custom profile runs', () => {
    const draft = draftFromDevelopmentReport(report);
    expect(requiredIntegration(draft)).toBe('serial');
    for (const [preset, mode] of [
      ['ticket-assured', 'serial'],
      ['steady-main', 'ci-staged'],
      ['risk-guided', 'ci-staged'],
      ['ci-first', 'serial'],
    ] as const)
      expect(requiredIntegration(selectDevelopmentStrategy(draft, preset, report.policy))).toBe(mode);
    const custom = changeDevelopmentStrategyField(
      selectDevelopmentStrategy(draft, NEW_CUSTOM, report.policy),
      'integration',
      'batch',
    );
    expect(requiredIntegration(custom)).toBe('batch');
  });

  it('HS2-SHA5NM runs a custom pr-review profile, labels it PR Review and pairs it with attribute-and-retry', () => {
    let draft = selectDevelopmentStrategy(draftFromDevelopmentReport(report), NEW_CUSTOM, report.policy);
    draft = changeDevelopmentStrategyField(draft, 'integration', 'ci-staged');
    draft = changeDevelopmentStrategyField(draft, 'staging_branch', 'integration');
    expect(draft.custom.red_ci_recovery).toBe('fallback-to-serial');
    draft = changeDevelopmentStrategyField(draft, 'integration', 'pr-review');
    expect(draft.custom).toMatchObject({
      integration: 'pr-review',
      red_ci_recovery: 'attribute-and-retry',
      staging_branch: '',
    });
    expect(requiredIntegration(draft)).toBe('pr-review');
    expect(INTEGRATION_LABELS['pr-review']).toBe('PR Review');
    expect(RED_CI_RECOVERY).toEqual({
      serial: 'attribute-and-retry',
      batch: 'fallback-to-serial',
      'ci-staged': 'fallback-to-serial',
      'pr-review': 'attribute-and-retry',
    });
    const saved = policyFromDevelopmentDraft(report.policy, changeDevelopmentStrategyField(draft, 'name', 'reviewed'));
    expect(saved.custom.reviewed).toMatchObject({ integration: 'pr-review', red_ci_recovery: 'attribute-and-retry' });
    expect(saved.custom.reviewed?.staging_branch).toBeUndefined();
    // Reloading the saved profile and switching back to batch restores batch's own pairing.
    const reloaded = draftFromDevelopmentReport({ ...report, policy: saved });
    expect(reloaded.custom.integration).toBe('pr-review');
    expect(changeDevelopmentStrategyField(reloaded, 'integration', 'batch').custom.red_ci_recovery).toBe(
      'fallback-to-serial',
    );
    // An explicit recovery choice after the mode still applies.
    expect(changeDevelopmentStrategyField(draft, 'red_ci_recovery', 'fallback-to-serial').custom.red_ci_recovery).toBe(
      'fallback-to-serial',
    );
  });

  it('HS2-SHA5NM allows pr-review only when listed, and adds its allowance', () => {
    const serial = { default: 'serial' as const, allowed: [] };
    expect(integrationAllowed(serial, 'pr-review')).toBe(false);
    const reviewed = allowIntegration(serial, 'pr-review', ' Review required ');
    expect(reviewed).toEqual({ default: 'serial', allowed: [{ strategy: 'pr-review', reason: 'Review required' }] });
    expect(integrationAllowed(reviewed, 'pr-review')).toBe(true);
  });

  it('treats serial as always allowed and other modes as allowed only when listed', () => {
    expect(integrationAllowed(serialOnly, 'serial')).toBe(true);
    expect(integrationAllowed(serialOnly, 'ci-staged')).toBe(false);
    const staged = { default: 'serial' as const, allowed: [{ strategy: 'ci-staged' as const, reason: 'r' }] };
    expect(integrationAllowed(staged, 'ci-staged')).toBe(true);
    expect(integrationAllowed(staged, 'batch')).toBe(false);
  });

  it('adds one trimmed allowance while keeping the default and other entries', () => {
    const batch = {
      default: 'batch' as const,
      allowed: [{ strategy: 'batch' as const, reason: 'Batch reason', circuit_breaker: { max_red_batches: 3 } }],
    };
    expect(allowIntegration(batch, 'ci-staged', '  Staged review  ')).toEqual({
      default: 'batch',
      allowed: [...batch.allowed, { strategy: 'ci-staged', reason: 'Staged review' }],
    });
    // An already allowed mode is returned unchanged, whatever the reason.
    expect(allowIntegration(batch, 'batch', '')).toBe(batch);
  });

  it('requires a 1-500 character reason', () => {
    expect(() => allowanceReason('   ')).toThrow('Give a reason for allowing this integration mode.');
    expect(() => allowanceReason('x'.repeat(501))).toThrow('The reason must be 500 characters or fewer.');
    expect(allowanceReason(` ${'x'.repeat(500)} `)).toHaveLength(500);
    expect(() => allowIntegration(serialOnly, 'ci-staged', '')).toThrow('Give a reason');
  });

  it('keeps the reason in the draft and clears it on reload from a report', () => {
    const draft = changeDevelopmentStrategyField(draftFromDevelopmentReport(report), 'allowReason', 'Why');
    expect(draft.allowReason).toBe('Why');
    expect(selectDevelopmentStrategy(draft, 'risk-guided', report.policy).allowReason).toBe('Why');
    expect(draftFromDevelopmentReport(report).allowReason).toBe('');
  });
});
