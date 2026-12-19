import { describe, expect, it } from 'vitest';

import type { DevelopmentStrategyReport, IntegrationStrategyReport } from '../api';
import { DevelopmentStrategySettings } from './development-strategy-settings';
import {
  changeDevelopmentStrategyField,
  draftFromDevelopmentReport,
  NEW_CUSTOM,
  selectDevelopmentStrategy,
} from './development-strategy-settings-interactions';

const report: DevelopmentStrategyReport = {
  policy: { version: 2, default: 'steady-main', green_main_goal_minutes: 360, custom: {} },
  effective: {
    preset: 'steady-main',
    source: 'ticket',
    integration: 'ci-staged',
    local_gate: 'targeted',
    require_green_main_sha: true,
    attribute_red_ci_before_completion: true,
    push_without_receipt: false,
    green_main_goal_minutes: 360,
  },
  presets: ['ticket-assured', 'steady-main', 'risk-guided', 'ci-first'],
};

describe('HS2-NBDXPW project strategy settings', () => {
  it('shows all presets, effective override provenance, goal and live source cadence', () => {
    const markup = String(
      DevelopmentStrategySettings({
        report,
        draft: draftFromDevelopmentReport(report),
        cadence: [
          {
            source: 'synthetic-git',
            value: {
              goal_minutes: 360,
              last_green_main_at: 1_700_000_000,
              next_target_at: 1_700_021_600,
              oldest_staging_at: null,
              staging_age_seconds: null,
              ci_failures_since_promotion: 0,
              correction_wall_seconds: null,
              tickets_promoted_in_goal_window: 1,
              ready_batch: null,
              action: 'await_exact_sha_ci',
              missed_goal_reason: null,
            },
          },
        ],
      }),
    );
    expect(markup).toContain('Project Strategy');
    expect(markup).toContain('Ticket Assured');
    expect(markup).toContain('Steady Main');
    expect(markup).toContain('Risk Guided');
    expect(markup).toContain('CI First');
    expect(markup).toContain('ticket');
    expect(markup).toContain('360 minutes');
    expect(markup).toContain('Current cadence');
    expect(markup).toContain('synthetic-git');
    expect(markup).toContain('red CI never');
    expect(markup).toContain('promotes a staged SHA');
    expect(markup).not.toContain('name="development-bestEffortBudget"');
  });

  it('shows the complete Custom form and preserves a visible server refusal', () => {
    const draft = { ...draftFromDevelopmentReport(report), selection: NEW_CUSTOM, name: 'custom-one' };
    const markup = String(
      DevelopmentStrategySettings({
        report,
        draft,
        message: 'CI is not configured for this checkout.',
        customDialog: true,
      }),
    );
    // HS2-XKRY3K: the form lives in its own dialog, titled for a new strategy.
    expect(markup).toContain('data-dialog-component="development-custom-strategy"');
    expect(markup).toContain('New Custom Strategy');
    expect(markup).toContain('cancel-development-custom');
    for (const field of [
      'integration',
      'local_gate',
      'minimum_tier',
      'budget_minutes',
      'browser',
      'platform',
      'perf',
      'test_plan_timing',
      'ci_gate',
      'green_main_goal_minutes',
      'red_ci_recovery',
    ])
      expect(markup).toContain(`name="development-${field}"`);
    expect(markup).toContain('CI is not configured');
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('save-development-strategy');
  });

  it('HS2-XKRY3K keeps the page compact: a saved custom shows a summary and Edit, the dialog holds the form', () => {
    const saved = {
      ...report,
      policy: {
        ...report.policy,
        default_custom: 'reviewed',
        custom: {
          reviewed: {
            integration: 'serial' as const,
            local_gate: 'targeted' as const,
            minimum_tier: 'T1' as const,
            test_plan_timing: 'before-work' as const,
            ci_gate: 'CI',
            red_ci_recovery: 'attribute-and-retry' as const,
            browser: false,
            platform: false,
            perf: false,
          },
        },
      },
    };
    const draft = draftFromDevelopmentReport(saved);
    const page = String(DevelopmentStrategySettings({ report: saved, draft, message: 'Refused.' }));
    expect(page).toContain('data-development-custom-summary="true"');
    expect(page).toContain('Serial integration · Targeted Affected · minimum T1');
    expect(page).toContain('Edit Custom Strategy…');
    expect(page).toContain('open-development-custom');
    expect(page).not.toContain('name="development-local_gate"');
    expect(page).not.toContain('development-custom-strategy');
    expect(page).toContain('Refused.');
    const dialog = String(
      DevelopmentStrategySettings({ report: saved, draft, message: 'Refused.', customDialog: true }),
    );
    expect(dialog).toContain('Edit Custom Strategy');
    expect(dialog).toContain('name="development-local_gate"');
    expect(dialog).not.toContain('name="development-name"');
    expect(dialog).not.toContain('data-development-custom-summary');
    // The refusal shows once, inside the open dialog.
    expect(dialog.split('Refused.').length - 1).toBe(1);
    // A built-in selection never shows the summary or the dialog.
    const builtIn = String(DevelopmentStrategySettings({ report, draft: draftFromDevelopmentReport(report) }));
    expect(builtIn).not.toContain('open-development-custom');
    expect(builtIn).not.toContain('name="development-local_gate"');
  });

  it('HS2-ZGS7JP selecting CI First explains it and offers the best-effort budget', () => {
    const ciFirst: DevelopmentStrategyReport = {
      policy: {
        version: 1,
        default: 'ci-first',
        green_main_goal_minutes: 360,
        best_effort_budget_minutes: 12,
        custom: {},
      },
      effective: {
        preset: 'ci-first',
        source: 'project',
        integration: 'serial',
        local_gate: 'best-effort',
        require_green_main_sha: false,
        attribute_red_ci_before_completion: true,
        push_without_receipt: true,
        local_budget_minutes: 12,
        green_main_goal_minutes: null,
      },
      presets: ['ticket-assured', 'steady-main', 'risk-guided', 'ci-first'],
    };
    const markup = String(DevelopmentStrategySettings({ report: ciFirst, draft: draftFromDevelopmentReport(ciFirst) }));
    expect(markup).toContain('value="ci-first"');
    expect(markup).toContain('CI is the gate; red runs are attributed and reported.');
    expect(markup).toContain('name="development-bestEffortBudget"');
    expect(markup).toContain('value="12"');
    expect(markup).toContain('Local verification: best effort · integration: serial');
    expect(markup).toContain('pushes to main; the covering CI run is the gate');
    expect(markup).toContain('Best-effort local budget: 12 minutes');
  });

  it('shows a readable source and distinguishes an unscheduled target from no promotion', () => {
    const markup = String(
      DevelopmentStrategySettings({
        report,
        cadence: [
          {
            source: 'synthetic-source-0123456789abcdef',
            value: {
              goal_minutes: 360,
              last_green_main_at: null,
              next_target_at: null,
              oldest_staging_at: null,
              staging_age_seconds: null,
              ci_failures_since_promotion: 0,
              correction_wall_seconds: null,
              tickets_promoted_in_goal_window: 0,
              ready_batch: null,
              action: 'none',
              missed_goal_reason: null,
            },
          },
        ],
      }),
    );
    expect(markup).toContain('Source: synthetic-so…');
    expect(markup).toContain('title="synthetic-source-0123456789abcdef"');
    expect(markup).toContain('Last green main promotion: No recorded green promotion yet');
    expect(markup).toContain('Next target: No target scheduled');
  });
});

describe('HS2-N0KNHK integration allowance notice', () => {
  const registry: IntegrationStrategyReport['registry'] = [
    { name: 'serial', implemented: true, ticket: 'HS2-NEY1QH', summary: 'Serial' },
    { name: 'batch', implemented: true, ticket: 'HS2-9G0M3V', summary: 'Batch' },
    { name: 'ci-staged', implemented: true, ticket: 'HS2-GT57BQ', summary: 'Staged' },
  ];
  const serialOnly: IntegrationStrategyReport = { policy: { default: 'serial', allowed: [] }, registry };
  const ticketAssured = { ...report, policy: { ...report.policy, default: 'ticket-assured' as const } };

  it('explains the required mode, asks for a reason, and labels the save as opening a dialog', () => {
    const draft = selectDevelopmentStrategy(
      draftFromDevelopmentReport(ticketAssured),
      'risk-guided',
      ticketAssured.policy,
    );
    const markup = String(DevelopmentStrategySettings({ report: ticketAssured, integration: serialOnly, draft }));
    expect(markup).toContain('data-integration-allowance="required"');
    expect(markup).toContain('CI Staged Integration Not Allowed Yet');
    expect(markup).toContain('The integration default stays Serial');
    expect(markup).toContain('Reason for Allowing CI Staged');
    expect(markup).toContain('name="development-allowReason"');
    expect(markup).toContain('Allow and Save…');
    expect(markup).not.toContain('Save Strategy');
  });

  it('saves directly for a serial selection, an allowed mode, or an unread policy', () => {
    const base = draftFromDevelopmentReport(ticketAssured),
      staged = selectDevelopmentStrategy(base, 'steady-main', ticketAssured.policy),
      allowed: IntegrationStrategyReport = {
        policy: { default: 'serial', allowed: [{ strategy: 'ci-staged', reason: 'Synthetic' }] },
        registry,
      };
    for (const props of [
      { integration: serialOnly, draft: base },
      { integration: allowed, draft: staged },
      { integration: undefined, draft: staged },
    ]) {
      const markup = String(DevelopmentStrategySettings({ report: ticketAssured, ...props }));
      expect(markup).not.toContain('data-integration-allowance');
      expect(markup).not.toContain('development-allowReason');
      expect(markup).toContain('Save Strategy');
    }
  });

  it('HS2-SHA5NM offers PR Review in the Integration select and names it in the allowance and summary', () => {
    const custom = changeDevelopmentStrategyField(
      selectDevelopmentStrategy(draftFromDevelopmentReport(ticketAssured), NEW_CUSTOM, ticketAssured.policy),
      'integration',
      'pr-review',
    );
    const markup = String(
      DevelopmentStrategySettings({ report: ticketAssured, integration: serialOnly, draft: custom }),
    );
    expect(markup).toContain('PR Review Integration Not Allowed Yet');
    expect(markup).toContain('Reason for Allowing PR Review');
    const dialog = String(
      DevelopmentStrategySettings({
        report: ticketAssured,
        integration: serialOnly,
        draft: custom,
        customDialog: true,
      }),
    );
    expect(dialog).toMatch(/data-value="pr-review"[^>]*aria-selected="true">.*?option-label">PR Review</);
    expect(dialog).not.toContain('name="development-staging_branch"');
    const saved = {
      ...ticketAssured,
      policy: {
        ...ticketAssured.policy,
        default_custom: 'reviewed',
        custom: {
          reviewed: {
            integration: 'pr-review' as const,
            local_gate: 'targeted' as const,
            minimum_tier: 'T1' as const,
            test_plan_timing: 'before-handoff' as const,
            ci_gate: 'CI',
            red_ci_recovery: 'attribute-and-retry' as const,
            browser: false,
            platform: false,
            perf: false,
          },
        },
      },
    };
    const page = String(DevelopmentStrategySettings({ report: saved, draft: draftFromDevelopmentReport(saved) }));
    expect(page).toContain('PR Review integration · Targeted Affected · minimum T1');
  });

  it('names Batch for a custom batch profile', () => {
    const custom = changeDevelopmentStrategyField(
      selectDevelopmentStrategy(draftFromDevelopmentReport(ticketAssured), NEW_CUSTOM, ticketAssured.policy),
      'integration',
      'batch',
    );
    const markup = String(
      DevelopmentStrategySettings({ report: ticketAssured, integration: serialOnly, draft: custom }),
    );
    expect(markup).toContain('Batch Integration Not Allowed Yet');
    expect(markup).toContain('Reason for Allowing Batch');
  });
});

describe('HS2-15VJSS release train fields', () => {
  const draft = (...changes: Array<[string, string | boolean]>) =>
    changes.reduce(
      (next, [field, value]) => changeDevelopmentStrategyField(next, field, value),
      selectDevelopmentStrategy(draftFromDevelopmentReport(report), NEW_CUSTOM, report.policy),
    );
  const render = (value: ReturnType<typeof draft>) =>
    String(DevelopmentStrategySettings({ report, draft: { ...value, name: 'nightly' }, customDialog: true }));

  it('offers the train only for ci-staged, and its schedule only once departures are scheduled', () => {
    expect(render(draft())).not.toContain('name="development-releaseTrain"');
    const staged = draft(['integration', 'ci-staged']);
    expect(render(staged)).toContain('name="development-releaseTrain"');
    expect(render(staged)).not.toContain('name="development-trainScheduled"');
    const command = draft(['integration', 'ci-staged'], ['releaseTrain', true]);
    expect(render(command)).toContain('name="development-trainScheduled"');
    expect(render(command)).not.toContain('name="development-train-schedule-time"');
    const scheduled = draft(['integration', 'ci-staged'], ['releaseTrain', true], ['trainScheduled', true]);
    const markup = render(scheduled);
    // The shared recurrence fields, under the train's own names.
    for (const field of ['scheduleType', 'repeats', 'every', 'weekdays', 'time', 'timeZone', 'startDate'])
      expect(markup).toContain(`name="development-train-schedule-${field}"`);
    expect(markup).toContain('data-development-release-train="on"');
  });

  it('names the train in the saved custom summary', () => {
    const saved: DevelopmentStrategyReport = {
      ...report,
      policy: {
        ...report.policy,
        version: 3,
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
            release_train: {},
          },
        },
      },
    };
    expect(String(DevelopmentStrategySettings({ report: saved, draft: draftFromDevelopmentReport(saved) }))).toContain(
      'CI Staged integration · Targeted Affected · minimum T1 · release train on command',
    );
  });
});
