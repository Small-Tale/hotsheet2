import { describe, expect, it } from 'vitest';

import {
  parseDevelopmentStrategyReport,
  parseIntegrationStrategyReport,
  ServerResponseShapeError,
} from './server-response-parsers';

const integrationReport = {
  policy: { default: 'serial', future: 'policy', allowed: null },
  registry: [{ name: 'serial', implemented: true, ticket: 'synthetic', summary: 'Test', future: 'registry' }],
  future: 'discarded',
};

const developmentReport = {
  policy: { version: 1, default: 'ci-first', green_main_goal_minutes: 60, custom: null, future: 'policy' },
  effective: {
    preset: 'ci-first',
    source: 'project',
    integration: 'serial',
    local_gate: 'best-effort',
    require_green_main_sha: true,
    attribute_red_ci_before_completion: true,
    push_without_receipt: false,
    future: 'effective',
  },
  presets: ['ci-first'],
  future: 'report',
};

const customStrategy = {
  integration: 'serial',
  local_gate: 'full-local',
  minimum_tier: 'T1',
  browser: true,
  platform: false,
  perf: false,
  test_plan_timing: 'before-work',
  ci_gate: 'CI',
  red_ci_recovery: 'attribute-and-retry',
  future: 'custom',
};

describe('strategy response schemas (HS2-NXF9H7)', () => {
  it('normalizes legacy integration policy and keeps only nested extensions', () => {
    expect(parseIntegrationStrategyReport(integrationReport)).toEqual({
      policy: { ...integrationReport.policy, allowed: [] },
      registry: integrationReport.registry,
    });

    const allowed = [
      {
        strategy: 'batch',
        reason: 'Synthetic policy',
        circuit_breaker: { max_red_batches: 2, max_red_minutes: 10, future: 'breaker' },
        future: 'allowed',
      },
    ];
    const policy = { ...integrationReport.policy, allowed };
    expect(parseIntegrationStrategyReport({ ...integrationReport, policy, revision: 'fixture' })).toEqual({
      policy,
      registry: integrationReport.registry,
      revision: 'fixture',
    });
  });

  it('normalizes legacy development policy and keeps extensions on custom strategies', () => {
    const effective = { ...developmentReport.effective, green_main_goal_minutes: null };
    expect(parseDevelopmentStrategyReport(developmentReport)).toEqual({
      ...developmentReport,
      policy: { ...developmentReport.policy, custom: {} },
      effective,
    });

    const policy = { ...developmentReport.policy, custom: { fixture: customStrategy } };
    expect(
      parseDevelopmentStrategyReport({
        ...developmentReport,
        policy,
        effective: { ...developmentReport.effective, custom: customStrategy },
      }),
    ).toEqual({ ...developmentReport, policy, effective: { ...effective, custom: customStrategy } });
  });

  it('HS2-RCKZSE accepts a version 3 policy and keeps a custom release train', () => {
    const train = { schedule: { time_zone: 'UTC', local_time: '17:00', recurrence: { kind: 'daily' } } };
    const parsed = parseDevelopmentStrategyReport({
      ...developmentReport,
      policy: {
        version: 3,
        default: 'ticket-assured',
        green_main_goal_minutes: 60,
        default_custom: 'nightly',
        custom: {
          nightly: {
            integration: 'ci-staged',
            local_gate: 'targeted',
            minimum_tier: 'T1',
            browser: false,
            platform: false,
            perf: false,
            test_plan_timing: 'before-work',
            ci_gate: 'CI',
            staging_branch: 'integration',
            red_ci_recovery: 'fallback-to-serial',
            release_train: train,
          },
        },
      },
    });
    expect(parsed.policy.version).toBe(3);
    expect(parsed.policy.custom.nightly?.release_train).toEqual(train);
    expect(() =>
      parseDevelopmentStrategyReport({ ...developmentReport, policy: { ...developmentReport.policy, version: 4 } }),
    ).toThrow(ServerResponseShapeError);
  });

  it('HS2-SHA5NM accepts a pr-review custom strategy and effective integration', () => {
    const review = {
      integration: 'pr-review',
      local_gate: 'targeted',
      minimum_tier: 'T1',
      browser: false,
      platform: false,
      perf: false,
      test_plan_timing: 'before-handoff',
      ci_gate: 'CI',
      red_ci_recovery: 'attribute-and-retry',
    };
    const parsed = parseDevelopmentStrategyReport({
      ...developmentReport,
      policy: { ...developmentReport.policy, version: 2, default_custom: 'reviewed', custom: { reviewed: review } },
      effective: { ...developmentReport.effective, preset: 'reviewed', integration: 'pr-review', custom: review },
    });
    expect(parsed.policy.custom.reviewed?.integration).toBe('pr-review');
    expect(parsed.effective.integration).toBe('pr-review');
    expect(
      parseIntegrationStrategyReport({
        ...integrationReport,
        policy: { default: 'pr-review', allowed: [{ strategy: 'pr-review', reason: 'Synthetic review' }] },
      }).policy.default,
    ).toBe('pr-review');
  });

  it('rejects invalid integration revisions and allowed strategies', () => {
    expect(() => parseIntegrationStrategyReport({ ...integrationReport, revision: null })).toThrow(
      ServerResponseShapeError,
    );
    expect(() =>
      parseIntegrationStrategyReport({
        ...integrationReport,
        policy: { ...integrationReport.policy, allowed: [{ strategy: 'serial', reason: 'Invalid fixture' }] },
      }),
    ).toThrow(ServerResponseShapeError);
  });

  it('accepts and validates the CI First circuit breaker on both policy fields (HS2-KW2R9T)', () => {
    const breaker = { max_red_batches: 2, max_red_minutes: 120 };
    const policy = { ...developmentReport.policy, ci_first_circuit_breaker: breaker };
    const effective = { ...developmentReport.effective, ci_first_circuit_breaker: breaker };
    const report = parseDevelopmentStrategyReport({ ...developmentReport, policy, effective });
    expect(report.policy.ci_first_circuit_breaker).toEqual(breaker);
    expect(report.effective.ci_first_circuit_breaker).toEqual(breaker);
    expect(() =>
      parseDevelopmentStrategyReport({
        ...developmentReport,
        policy: { ...policy, ci_first_circuit_breaker: { ...breaker, max_red_batches: 0 } },
        effective,
      }),
    ).toThrow(ServerResponseShapeError);
    expect(() =>
      parseDevelopmentStrategyReport({
        ...developmentReport,
        policy,
        effective: { ...effective, ci_first_circuit_breaker: { ...breaker, max_red_minutes: 1.5 } },
      }),
    ).toThrow(ServerResponseShapeError);
  });

  it('rejects invalid custom strategy values and fractional budgets', () => {
    expect(() =>
      parseDevelopmentStrategyReport({
        ...developmentReport,
        policy: { ...developmentReport.policy, custom: { fixture: { ...customStrategy, ci_gate: 'local' } } },
      }),
    ).toThrow(ServerResponseShapeError);
    expect(() =>
      parseDevelopmentStrategyReport({
        ...developmentReport,
        effective: { ...developmentReport.effective, local_budget_minutes: 1.5 },
      }),
    ).toThrow(ServerResponseShapeError);
  });
});
