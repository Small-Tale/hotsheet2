import './development-strategy-settings.css';

import { Button } from '@kerfjs/ui/button';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import type { DevelopmentStrategyReport, IntegrationStrategyReport } from '../api';
import { COMMANDS_AND_AI_ACTIONS, DEVELOPMENT_CUSTOM_DIALOG } from '../interaction-attrs/commands-and-ai';
import type { WorkerCadence } from '../worker-view-model';
import {
  type DevelopmentStrategyDraft,
  INTEGRATION_LABELS,
  integrationAllowed,
  NEW_CUSTOM,
  requiredIntegration,
  TRAIN_SCHEDULE_FIELD,
} from './development-strategy-settings-interactions';
import { IntegrationPolicySettings, type IntegrationPolicySettingsProps } from './integration-policy-settings';
import { ScheduleRecurrenceFields } from './schedule-recurrence-fields';

export interface DevelopmentStrategySettingsProps {
  report?: DevelopmentStrategyReport;
  /** The project's integration-strategy policy; undefined while unread (HS2-N0KNHK). */
  integration?: IntegrationStrategyReport;
  draft?: DevelopmentStrategyDraft;
  loading?: boolean;
  saving?: boolean;
  /** A read failure, or the persistent record of a failed save; a save's outcome is a toast (HS2-1K6122). */
  message?: string;
  /** One live cadence per linked Git source, from the same event stream as Workers. */
  cadence?: readonly { source: string; value: WorkerCadence }[];
  /** The custom strategy dialog is open over the page (HS2-XKRY3K). */
  customDialog?: boolean;
  /** The integration policy section's write state and Allow dialog (HS2-NJZ495). */
  integrationEdit?: Omit<IntegrationPolicySettingsProps, 'report'>;
}

const PRESET_COPY = {
  'ticket-assured': 'Full local verification and serial integration. Each ticket waits for a green main CI run.',
  'steady-main': 'Targeted affected verification with staged CI and a six-hour green-main goal by default.',
  'risk-guided': 'Risk-selected local checks with staged CI and exact-SHA promotion.',
  'ci-first':
    'Best-effort affected checks within a time budget, then a direct push to main. CI is the gate; red runs are attributed and reported.',
} as const;

function time(seconds: number | null, empty: string): string {
  return seconds === null ? empty : new Date(seconds * 1000).toLocaleString();
}

/** Project Settings → Development workflow (HS2-NBDXPW, HS2-NJZ495). All writes go through the shared policy REST route. */
const LOCAL_GATE_LABELS = {
  'full-local': 'Full Local',
  targeted: 'Targeted Affected',
  'risk-selected': 'Risk Selected',
};

/** The selected custom strategy in one line on the page; the dialog edits it (HS2-XKRY3K). */
function customSummary(draft: DevelopmentStrategyDraft): string {
  const { custom, train } = draft;
  // HS2-15VJSS: a ci-staged strategy names its release train.
  const trainText =
    custom.integration === 'ci-staged' && train.enabled
      ? ` · ${train.scheduled ? 'scheduled release train' : 'release train on command'}`
      : '';
  return `${INTEGRATION_LABELS[custom.integration]} integration · ${LOCAL_GATE_LABELS[custom.local_gate]} · minimum ${custom.minimum_tier}${trainText}`;
}

/**
 * HS2-15VJSS: a ci-staged strategy's release train. Main moves only when the train departs: on a schedule, through
 * the shared recurrence fields the command-schedule dialog uses, or on command from the Workers view.
 */
function ReleaseTrainFields({ train }: { train: DevelopmentStrategyDraft['train'] }) {
  return (
    <List gap="m" rootAttributes={{ 'data-development-release-train': train.enabled ? 'on' : 'off' }}>
      <Checkbox
        name="development-releaseTrain"
        label="Release Train"
        checked={train.enabled}
        hint="Main moves only when a train departs, never after every green staged run."
      />
      {train.enabled && (
        <Checkbox
          name="development-trainScheduled"
          label="Scheduled Departures"
          checked={train.scheduled}
          hint="Off, the train departs only when someone chooses Depart Now in Workers."
        />
      )}
      {train.enabled && train.scheduled && (
        <ScheduleRecurrenceFields draft={train.schedule} namePrefix={`development-${TRAIN_SCHEDULE_FIELD}`} />
      )}
    </List>
  );
}

interface Allowance {
  mode: string;
  projectDefault: string;
}

function AllowanceFields({ allowance, reason }: { allowance: Allowance; reason: string }) {
  return (
    <>
      <StateBanner
        tone="warning"
        title={`${allowance.mode} Integration Not Allowed Yet`}
        detail={`This strategy integrates through ${allowance.mode}, which this project has not allowed. Saving asks you to confirm, records your reason in the project's integration policy, and then saves the strategy. The integration default stays ${allowance.projectDefault}, and a running integrator keeps its strategy.`}
        copyLayout="stacked"
        rootAttributes={{ 'data-integration-allowance': 'required' }}
      />
      <TextField
        name="development-allowReason"
        label={`Reason for Allowing ${allowance.mode}`}
        value={reason}
        maxLength={500}
        required
        hint="Shared with everyone working on this project."
      />
    </>
  );
}

/**
 * Create or edit a custom development strategy (HS2-XKRY3K), so the Settings page stays compact. The
 * fields keep their names, so the page's change delegate updates the same draft; Save runs the existing
 * strategy save and Cancel restores the draft from before the dialog opened.
 */
function CustomStrategyDialog({
  draft,
  isNew,
  allowance,
  saving,
  message,
}: {
  draft: DevelopmentStrategyDraft;
  isNew: boolean;
  allowance?: Allowance;
  saving: boolean;
  message: string;
}) {
  const { custom } = draft;
  return (
    <DialogSurface
      label={isNew ? 'New Custom Strategy' : 'Edit Custom Strategy'}
      size="medium"
      rootAttributes={{
        ...DEVELOPMENT_CUSTOM_DIALOG.attrs,
        'data-key': 'development-custom-strategy',
        'data-controlled-open': 'true',
      }}
      footer={
        <Row vAlign="middle" gap="xs" flex wrap>
          <Button type="button" emphasis="secondary" action={COMMANDS_AND_AI_ACTIONS.cancelDevelopmentCustom.value}>
            Cancel
          </Button>
          <Spacer flex />
          <Button
            type="button"
            emphasis="primary"
            action={COMMANDS_AND_AI_ACTIONS.saveDevelopmentStrategy.value}
            loading={saving}
            disabled={saving}
          >
            {allowance ? 'Allow and Save…' : 'Save Strategy'}
          </Button>
        </Row>
      }
    >
      <List gap="m" className="development-strategy-settings__custom">
        {isNew && (
          <TextField
            name="development-name"
            label="Custom Name"
            value={draft.name}
            hint="Use a distinct lowercase name with hyphens."
          />
        )}
        <Grid minColumnWidth={rem(14)} gap="m">
          <Select
            name="development-integration"
            label="Integration"
            value={custom.integration}
            choices={[
              { value: 'serial', label: 'Serial' },
              { value: 'batch', label: 'Batch' },
              { value: 'ci-staged', label: 'CI Staged' },
              { value: 'pr-review', label: 'PR Review' },
            ]}
          />
          <Select
            name="development-local_gate"
            label="Local Verification"
            value={custom.local_gate}
            choices={[
              { value: 'full-local', label: 'Full Local' },
              { value: 'targeted', label: 'Targeted Affected' },
              { value: 'risk-selected', label: 'Risk Selected' },
            ]}
          />
          <Select
            name="development-minimum_tier"
            label="Minimum Risk Tier"
            value={custom.minimum_tier}
            choices={[
              { value: 'T0', label: 'T0' },
              { value: 'T1', label: 'T1' },
              { value: 'T2', label: 'T2' },
            ]}
          />
          <TextField
            name="development-budget_minutes"
            label="Local Budget (Minutes, Optional)"
            type="number"
            min={1}
            max={1440}
            value={custom.budget_minutes}
          />
          <Select
            name="development-test_plan_timing"
            label="Test Plan Timing"
            value={custom.test_plan_timing}
            choices={[
              { value: 'before-work', label: 'Before Work' },
              { value: 'before-handoff', label: 'Before Handoff' },
            ]}
          />
          <TextField
            name="development-ci_gate"
            label="Connected CI Gate"
            value={custom.ci_gate}
            hint="Only CI is currently supported."
          />
          {custom.integration === 'ci-staged' && (
            <TextField
              name="development-staging_branch"
              label="Staging Branch"
              value={custom.staging_branch}
              hint="Must match the already allowed integration staging branch."
            />
          )}
          <TextField
            name="development-green_main_goal_minutes"
            label="Custom Green Main Goal (Minutes, Optional)"
            type="number"
            min={1}
            max={10080}
            value={custom.green_main_goal_minutes}
          />
          <Select
            name="development-red_ci_recovery"
            label="Red CI Recovery"
            value={custom.red_ci_recovery}
            choices={[
              { value: 'attribute-and-retry', label: 'Attribute and Retry' },
              { value: 'fallback-to-serial', label: 'Fallback to Serial' },
            ]}
          />
        </Grid>
        <Grid minColumnWidth={rem(12)} gap="xs">
          <Checkbox name="development-browser" label="Require Browser Checks" checked={custom.browser} />
          <Checkbox name="development-platform" label="Require Platform Checks" checked={custom.platform} />
          <Checkbox name="development-perf" label="Require Performance Checks" checked={custom.perf} />
        </Grid>
        {custom.integration === 'ci-staged' && <ReleaseTrainFields train={draft.train} />}
        <Text tone="quiet" size="compact">
          T2 and full-local checks cannot have a time budget. Batch, CI staged and PR review require prior permission;
          the server refuses unsupported branch, CI, and recovery combinations.
        </Text>
        {allowance && <AllowanceFields allowance={allowance} reason={draft.allowReason} />}
        {message ? (
          <Text tone="danger" role="alert">
            {message}
          </Text>
        ) : null}
      </List>
    </DialogSurface>
  );
}

export function DevelopmentStrategySettings({
  report,
  integration,
  draft,
  loading = false,
  saving = false,
  message = '',
  cadence = [],
  customDialog = false,
  integrationEdit = {},
}: DevelopmentStrategySettingsProps) {
  const selection = draft?.selection ?? report?.policy.default_custom ?? report?.policy.default ?? 'ticket-assured',
    editingCustom = selection === NEW_CUSTOM || Boolean(report?.policy.custom[selection]),
    custom = draft?.custom,
    // HS2-N0KNHK: the selection runs an integration mode this project has not allowed yet. Say so before the
    // save, collect the reason the shared policy requires, and confirm before allowing it.
    required = draft && requiredIntegration(draft),
    allowance =
      integration && required && required !== 'serial' && !integrationAllowed(integration.policy, required)
        ? { mode: INTEGRATION_LABELS[required], projectDefault: INTEGRATION_LABELS[integration.policy.default] }
        : undefined;
  return (
    <section class="development-strategy-settings" data-component="development-strategy-settings">
      <List gap="l">
        <List gap="xs">
          <Text tone="quiet">
            Choose how this project verifies work before it reaches main. A green-main deadline is a goal; red CI never
            promotes a staged SHA.
          </Text>
        </List>
        {loading && <Text role="status">Loading development strategy…</Text>}
        {report && draft && (
          <List gap="m">
            <Select
              name="development-selection"
              label="Project Strategy"
              value={selection}
              choices={[
                { value: 'ticket-assured', label: 'Ticket Assured' },
                { value: 'steady-main', label: 'Steady Main' },
                { value: 'risk-guided', label: 'Risk Guided' },
                { value: 'ci-first', label: 'CI First' },
                ...Object.keys(report.policy.custom).map((name) => ({ value: name, label: `Custom · ${name}` })),
                { value: NEW_CUSTOM, label: 'New Custom…' },
              ]}
            />
            <Text tone="quiet" size="compact" data-development-description="true">
              {selection in PRESET_COPY
                ? PRESET_COPY[selection as keyof typeof PRESET_COPY]
                : 'Custom policy; the server validates every required gate and allowed integration strategy.'}
            </Text>
            <TextField
              name="development-greenGoal"
              label="Green Main Goal (Minutes)"
              type="number"
              min={1}
              max={10080}
              value={draft.greenGoal}
              hint="Steady Main defaults to 360 minutes (6 hours). This target never bypasses CI or promotion checks."
            />
            {selection === 'ci-first' && (
              <TextField
                name="development-bestEffortBudget"
                label="Local Budget (Minutes)"
                type="number"
                min={1}
                max={1440}
                value={draft.bestEffortBudget}
                placeholder="10"
                hint="Checks that do not start within this budget are deferred to CI. Leave blank for 10 minutes."
              />
            )}
            {editingCustom && custom && !customDialog && selection !== NEW_CUSTOM && (
              <Row gap="xs" vAlign="middle" wrap rootAttributes={{ 'data-development-custom-summary': 'true' }}>
                <Text tone="quiet" size="compact">
                  {customSummary(draft)}
                </Text>
                <Spacer flex />
                <Button type="button" emphasis="secondary" action={COMMANDS_AND_AI_ACTIONS.openDevelopmentCustom.value}>
                  Edit Custom Strategy…
                </Button>
              </Row>
            )}
            {allowance && !customDialog && (
              <StateBanner
                tone="warning"
                title={`${allowance.mode} Integration Not Allowed Yet`}
                detail={`This strategy integrates through ${allowance.mode}, which this project has not allowed. Saving asks you to confirm, records your reason in the project's integration policy, and then saves the strategy. The integration default stays ${allowance.projectDefault}, and a running integrator keeps its strategy.`}
                copyLayout="stacked"
                rootAttributes={{ 'data-integration-allowance': 'required' }}
              />
            )}
            {allowance && !customDialog && (
              <TextField
                name="development-allowReason"
                label={`Reason for Allowing ${allowance.mode}`}
                value={draft.allowReason}
                maxLength={500}
                required
                hint="Shared with everyone working on this project."
              />
            )}
            <Button action={COMMANDS_AND_AI_ACTIONS.saveDevelopmentStrategy.value} emphasis="primary" disabled={saving}>
              {saving ? 'Saving…' : allowance ? 'Allow and Save…' : 'Save Strategy'}
            </Button>
            {message && !customDialog ? (
              <Text tone="danger" role="alert">
                {message}
              </Text>
            ) : null}
          </List>
        )}
        {report && draft && customDialog && editingCustom && custom && (
          <CustomStrategyDialog
            draft={draft}
            isNew={selection === NEW_CUSTOM}
            allowance={allowance}
            saving={saving}
            message={message}
          />
        )}
        {report && (
          <List gap="xs" className="development-strategy-settings__effective">
            <Text variant="h3">Saved policy</Text>
            <Text>{`Selection: ${report.effective.preset} · ${report.effective.source.replaceAll('-', ' ')}`}</Text>
            <Text>{`Local verification: ${report.effective.local_gate.replaceAll('-', ' ')} · integration: ${report.effective.integration}`}</Text>
            <Text>{`Connected CI: ${report.effective.custom?.ci_gate ?? 'CI'} · ${report.effective.require_green_main_sha ? 'exact green main SHA required' : report.effective.push_without_receipt ? 'pushes to main; the covering CI run is the gate' : 'main SHA requirement absent'}`}</Text>
            {report.effective.local_budget_minutes !== undefined && (
              <Text>{`Best-effort local budget: ${report.effective.local_budget_minutes} minutes`}</Text>
            )}
            <Text>{`${report.effective.attribute_red_ci_before_completion ? 'Red CI must be attributed before completion' : 'Red CI attribution requirement absent'}${report.effective.custom ? ` · ${report.effective.custom.red_ci_recovery.replaceAll('-', ' ')}` : ''}`}</Text>
            {report.effective.green_main_goal_minutes !== null && (
              <Text>{`Green main goal: ${report.effective.green_main_goal_minutes} minutes`}</Text>
            )}
          </List>
        )}
        <IntegrationPolicySettings report={integration} {...integrationEdit} />
        {cadence.map(({ source, value }) => (
          <div class="development-strategy-settings__cadence" data-cadence-source={source}>
            <List gap="xs">
              <Text variant="h3">Current cadence</Text>
              <div class="development-strategy-settings__source" title={source}>
                Source: {source.length > 16 ? `${source.slice(0, 12)}…` : source}
              </div>
              <Text>{`Last green main promotion: ${time(value.last_green_main_at, 'No recorded green promotion yet')}`}</Text>
              <Text>{`Next target: ${time(value.next_target_at, 'No target scheduled')}`}</Text>
              <Text>{`Current action: ${value.action.replaceAll('_', ' ')}`}</Text>
              {value.missed_goal_reason ? (
                <Text tone="quiet">{`Missed goal: ${value.missed_goal_reason.replaceAll('_', ' ')}`}</Text>
              ) : null}
            </List>
          </div>
        ))}
      </List>
    </section>
  );
}
