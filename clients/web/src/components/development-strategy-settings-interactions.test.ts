import { describe, expect, it } from 'vitest';

import type { DevelopmentStrategyReport } from '../api';
import {
  allowanceReason,
  allowIntegration,
  changeDevelopmentStrategyField,
  draftFromDevelopmentReport,
  integrationAllowed,
  NEW_CUSTOM,
  policyFromDevelopmentDraft,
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
