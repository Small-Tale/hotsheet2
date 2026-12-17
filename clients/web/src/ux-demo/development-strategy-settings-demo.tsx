import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { DevelopmentStrategyReport, IntegrationStrategyReport } from '../api';
import { DevelopmentStrategySettings } from '../components/development-strategy-settings';
import {
  changeDevelopmentStrategyField,
  draftFromDevelopmentReport,
  selectDevelopmentStrategy,
} from '../components/development-strategy-settings-interactions';
import { COMMANDS_AND_AI_ACTIONS, DEVELOPMENT_CUSTOM_DIALOG } from '../interaction-attrs/commands-and-ai';
import type { DemoModule } from './demo-module';

/** Synthetic project policy; never reads a running checkout (HS2-NBDXPW). */
export const DEMO_DEVELOPMENT_REPORT: DevelopmentStrategyReport = {
  policy: { version: 2, default: 'steady-main', green_main_goal_minutes: 360, custom: {} },
  effective: {
    preset: 'steady-main',
    source: 'project',
    integration: 'ci-staged',
    local_gate: 'targeted',
    require_green_main_sha: true,
    attribute_red_ci_before_completion: true,
    push_without_receipt: false,
    green_main_goal_minutes: 360,
  },
  presets: ['ticket-assured', 'steady-main', 'risk-guided', 'ci-first'],
};

/** HS2-N0KNHK: a serial-only project choosing Risk Guided, which needs CI Staged allowed first. */
const ALLOWANCE_REPORT: DevelopmentStrategyReport = {
  ...DEMO_DEVELOPMENT_REPORT,
  policy: { ...DEMO_DEVELOPMENT_REPORT.policy, default: 'ticket-assured' },
};
const ALLOWANCE_INTEGRATION: IntegrationStrategyReport = {
  policy: { default: 'serial', allowed: [] },
  registry: [
    { name: 'serial', implemented: true, ticket: 'HS2-NEY1QH', summary: 'One handoff at a time.' },
    { name: 'batch', implemented: true, ticket: 'HS2-9G0M3V', summary: 'Several handoffs per push.' },
    { name: 'ci-staged', implemented: true, ticket: 'HS2-GT57BQ', summary: 'Staged batches, green SHA to main.' },
  ],
};

function AllowanceExample() {
  return (
    <CatalogExample label="Risk Guided Needs CI Staged" viewport={{ width: 'full' }}>
      <DevelopmentStrategySettings
        report={ALLOWANCE_REPORT}
        integration={ALLOWANCE_INTEGRATION}
        draft={changeDevelopmentStrategyField(
          selectDevelopmentStrategy(
            draftFromDevelopmentReport(ALLOWANCE_REPORT),
            'risk-guided',
            ALLOWANCE_REPORT.policy,
          ),
          'allowReason',
          'Synthetic staged CI review',
        )}
      />
    </CatalogExample>
  );
}

/** HS2-XKRY3K: a saved custom strategy is one summary line and Edit; the form opens in its dialog. */
const CUSTOM_REPORT: DevelopmentStrategyReport = {
  ...DEMO_DEVELOPMENT_REPORT,
  policy: {
    ...DEMO_DEVELOPMENT_REPORT.policy,
    default_custom: 'reviewed-fast',
    custom: {
      'reviewed-fast': {
        integration: 'serial',
        local_gate: 'targeted',
        minimum_tier: 'T1',
        budget_minutes: 15,
        test_plan_timing: 'before-work',
        ci_gate: 'CI',
        red_ci_recovery: 'attribute-and-retry',
        browser: true,
        platform: false,
        perf: false,
      },
    },
  },
};

export const customDialogOpen = signal(false);

function CustomExample() {
  return (
    <CatalogExample label="Saved Custom Strategy" viewport={{ width: 'full' }}>
      <DevelopmentStrategySettings
        report={CUSTOM_REPORT}
        draft={draftFromDevelopmentReport(CUSTOM_REPORT)}
        customDialog={customDialogOpen.value}
      />
    </CatalogExample>
  );
}

/** Edit opens the real dialog; its Cancel, Save and Escape close it, as the app's settings do. */
function wireDevelopmentStrategyDemo(root: HTMLElement): () => void {
  const lifetime = createScope();
  const close = () => {
    customDialogOpen.value = false;
  };
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.openDevelopmentCustom.selector, () => {
      customDialogOpen.value = true;
    }),
  );
  lifetime.add(delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.cancelDevelopmentCustom.selector, close));
  lifetime.add(delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.saveDevelopmentStrategy.selector, close));
  lifetime.add(
    delegate(root, 'kui-request-close', DEVELOPMENT_CUSTOM_DIALOG.selector, (event) => {
      event.preventDefault();
      close();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

export function DevelopmentStrategySettingsDemo() {
  return (
    <CatalogExampleStack>
      <SteadyMainExample />
      <CustomExample />
      <AllowanceExample />
    </CatalogExampleStack>
  );
}

function SteadyMainExample() {
  return (
    <CatalogExample label="Steady Main" viewport={{ width: 'full' }}>
      <DevelopmentStrategySettings
        report={DEMO_DEVELOPMENT_REPORT}
        draft={draftFromDevelopmentReport(DEMO_DEVELOPMENT_REPORT)}
        cadence={[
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
              tickets_promoted_in_goal_window: 2,
              ready_batch: null,
              action: 'await_exact_sha_ci',
              missed_goal_reason: null,
            },
          },
        ]}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders; setup-settings-demo.tsx keeps the settings pages' shared wiring
 * (registered here by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'development-strategy-settings': {
      catalogExamples: true,
      Demo: DevelopmentStrategySettingsDemo,
      reset: () => {
        customDialogOpen.value = false;
      },
    },
  },
  wire: wireDevelopmentStrategyDemo,
};
