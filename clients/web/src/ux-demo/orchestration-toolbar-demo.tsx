import { CatalogExample } from '@kerfjs/ui/catalog';
import { Workbench } from '@kerfjs/ui/workbench';

import { orchestrationInspectorPanel } from '../components/orchestration-inspector';
import {
  OrchestrationTemplateDialog,
  type OrchestrationTemplateDialogState,
} from '../components/orchestration-template-dialog';
import { OrchestrationToolbar } from '../components/orchestration-toolbar';
import {
  OrchestrationTriggerDialog,
  type OrchestrationTriggerDialogState,
} from '../components/orchestration-trigger-dialog';
import { panelNavigationView } from '../components/ticket-reader-view';
import { newTriggerForm } from '../orchestration-triggers';
import type { DemoModule } from './demo-module';
import {
  ORCHESTRATION_DEMO_PHASES as PHASES,
  orchestrationDemoPropose as propose,
  OrchestrationDemoSettings,
  orchestrationDemoSettings,
  PHONE_OVERVIEW_DEMO_ID,
  resetOrchestrationDemo,
  withHeldTemplate,
} from './orchestration-demo';
import {
  DEMO_NOW,
  demoClock,
  demoDecisions,
  demoOverlapTrigger,
  demoRoles,
  demoSummary,
  demoTemplateApply,
  demoTemplatePreview,
  demoTemplates,
  demoTimeline,
  demoTriggerReview,
  demoTriggers,
} from './orchestration-fixtures';

/** The page header: status and the one kick-off action of each phase. */
export function OrchestrationToolbarDemo() {
  const phoneTimeline = demoTimeline('no_plan');
  const overview = orchestrationInspectorPanel({
    compact: true,
    timeline: phoneTimeline,
    projectName: 'Launch',
    clock: demoClock,
    overview: { decisions: demoDecisions(), summary: demoSummary(), roles: demoRoles() },
  });
  return (
    <>
      {PHASES.map(({ value, label }) => (
        <CatalogExample label={label}>
          <OrchestrationToolbar
            timeline={{
              // HS2-0YHA2S: with DOC-9 held for its template's accept, the running header counts it and
              // offers Accept Plan (a held step exists only while placement is on).
              ...(value === 'running' ? withHeldTemplate(demoTimeline(value)) : demoTimeline(value)),
              automatic_by_default: value === 'running' && orchestrationDemoSettings.autoPlacement.value,
              never_started: value === 'paused' && orchestrationDemoSettings.neverStarted.value,
              ...((value === 'proposed' || value === 'paused') && orchestrationDemoSettings.policyAbsent.value
                ? { kick_off: { ...demoTimeline(value).kick_off, default_policy: true } }
                : {}),
            }}
            propose={propose()}
            update={propose()}
            question={orchestrationDemoSettings.planning.value === 'asked' ? 'LCH-1' : undefined}
            defaultGoal={orchestrationDemoSettings.defaultGoal.value}
            busy={orchestrationDemoSettings.busy.value}
            planning={orchestrationDemoSettings.planning.value || undefined}
            showPlanner={orchestrationDemoSettings.planning.value === 'waiting'}
            templates
            triggers
            clock={demoClock}
          />
        </CatalogExample>
      ))}
      <CatalogExample label="Phone Overview" viewport={{ width: 'compact', height: 'app', frame: 'solid' }}>
        <Workbench
          id={PHONE_OVERVIEW_DEMO_ID}
          label="Orchestration"
          main={<OrchestrationToolbar timeline={phoneTimeline} clock={demoClock} showOverview />}
          compactNavigation={{
            active: true,
            backLabel: 'Back to Orchestration',
            views: orchestrationDemoSettings.phoneOverviewOpen.value ? [panelNavigationView('overview', overview)] : [],
          }}
        />
      </CatalogExample>
      <OrchestrationTemplateDialogDemo />
      <OrchestrationTriggerDialogDemo />
    </>
  );
}

/** HS2-A4RVYA: the Use Template… dialog the header opens, in place, in each of its states. */
function templateState(change: Partial<OrchestrationTemplateDialogState> = {}): OrchestrationTemplateDialogState {
  const templates = demoTemplates();
  return {
    loading: false,
    templates,
    selected: templates[0]?.template_id,
    mode: 'template',
    detailActive: false,
    inputs: { feature: 'Rate limits', priority: 'high', api: 'api', web: 'web', contract: true },
    changed: [],
    choices: {},
    preview: demoTemplatePreview(),
    previewing: false,
    busy: false,
    projects: [
      { target_id: 'api', label: 'API · Build host' },
      { target_id: 'web', label: 'Web · This computer' },
      { target_id: 'docs', label: 'Docs · This computer' },
    ],
    save: { goal: 'ticket-LCH-1', name: '', description: '', targetsAsInputs: true },
    goals: [
      {
        connection_id: 'launch-tickets',
        native_id: 'ticket-LCH-1',
        slug: 'LCH-1',
        title: 'Launch the synthetic sign-on',
        steps: 3,
      },
    ],
    session: 1,
    ...change,
  };
}

function OrchestrationTemplateDialogDemo() {
  const milestonePreview = demoTemplatePreview();
  milestonePreview.steps = milestonePreview.steps.map((step) =>
    step.key === 'web'
      ? {
          ...step,
          milestones: [
            { target: 'api', milestone_id: 'API readiness', rule: 'members_finished', gates: 'ci' },
            { target: 'web', milestone_id: 'Release checklist', rule: 'closed' },
          ],
        }
      : step,
  );
  const examples: Array<[string, OrchestrationTemplateDialogState, boolean]> = [
    ['Use Template…', templateState(), false],
    ['Use Template…: Milestone Prerequisites', templateState({ preview: milestonePreview }), false],
    [
      'Use Template…: Problems',
      templateState({
        inputs: { feature: '', priority: 'high', api: 'api', web: 'docs', contract: true },
        preview: { ...demoTemplatePreview(), problems: [{ code: 'target_unknown', at: 'steps[1].target' }] },
        choices: { web: 'create' },
      }),
      false,
    ],
    [
      'Use Template…: Test Profile Problems',
      templateState({
        preview: {
          ...demoTemplatePreview(),
          problems: [{ code: 'validation_profile_unknown', at: 'steps[0].validation[0]' }],
        },
      }),
      false,
    ],
    [
      'Use Template…: Test Profiles Not Checked',
      templateState({
        preview: {
          ...demoTemplatePreview(),
          targets: demoTemplatePreview().targets.map((target) =>
            target.target_id === 'api' ? { ...target, profiles: 'unverified' as const } : target,
          ),
        },
      }),
      false,
    ],
    ['Use Template…: Applied', templateState({ mode: 'result', result: demoTemplateApply('planning') }), false],
    [
      'Use Template…: Waiting for the Planner',
      templateState({ mode: 'result', result: demoTemplateApply('waiting_planner') }),
      false,
    ],
    [
      // HS2-4BQACQ: the machine refused the planner's admission; the banner says why, with its numbers.
      'Use Template…: Machine Refused the Planner',
      templateState({
        mode: 'result',
        result: {
          ...demoTemplateApply('waiting_planner'),
          reason: 'session_admission_refused',
          admission: { reason: 'above_cpu_ceiling', setting: 'max_cpu_percent', limit: 90, observed: 96 },
        },
      }),
      false,
    ],
    [
      'Save a Goal as Template…',
      templateState({
        mode: 'save',
        save: { goal: 'ticket-LCH-1', name: 'Rate limits again', description: '', targetsAsInputs: true },
      }),
      false,
    ],
    [
      'Use Template…: No Templates Yet',
      templateState({ templates: [], selected: undefined, preview: undefined }),
      false,
    ],
    ['Use Template…: Loading', templateState({ loading: true, templates: [], selected: undefined }), false],
    ['Use Template…: Phone', templateState({ detailActive: true }), true],
  ];
  return (
    <>
      {examples.map(([label, state, compact]) => (
        <CatalogExample label={label} viewport={{ width: compact ? 'compact' : 'full' }}>
          <OrchestrationTemplateDialog state={state} compact={compact} embedded />
        </CatalogExample>
      ))}
    </>
  );
}

/** HS2-KXKA7X: the Triggers… dialog the header opens, in place, in each of its states. */
function triggerState(change: Partial<OrchestrationTriggerDialogState> = {}): OrchestrationTriggerDialogState {
  const triggers = demoTriggers();
  return {
    loading: false,
    triggers,
    selected: triggers[1]?.trigger_id,
    mode: 'detail',
    detailActive: false,
    form: newTriggerForm({ tool: 'claude', target: 'api' }),
    fixedInputs: {},
    templates: demoTemplates(),
    projects: [
      { target_id: 'api', label: 'API · Build host' },
      { target_id: 'web', label: 'Web · This computer' },
      { target_id: 'docs', label: 'Docs · This computer' },
    ],
    ownerName: 'Launch',
    review: demoTriggerReview(),
    reviewing: false,
    busy: false,
    now: DEMO_NOW,
    session: 1,
    ...change,
  };
}

function OrchestrationTriggerDialogDemo() {
  const triggers = demoTriggers();
  const setup = {
    ...newTriggerForm({ tool: 'claude', target: 'api' }),
    name: 'Repair API main CI',
    when: 'event' as const,
    event: 'branch_ci_failed' as const,
    repository: 'small/api',
    workflow: 'ci.yml',
    template: demoTemplates()[0]?.template_id ?? '',
    eventInputs: { feature: 'commit' as const },
  };
  // HS2-SEEMXR: a schedule trigger offers every recurrence field the command-schedule dialog has.
  const base = newTriggerForm({ tool: 'claude', target: 'api' });
  const scheduled = {
    ...base,
    name: 'Dependency bump on weekdays',
    placement: 'start' as const,
    schedule: {
      ...base.schedule,
      repeats: 'weekly' as const,
      startDate: '2026-11-02',
      weekdays: [1, 3, 5],
      time: '06:30',
      timeZone: 'UTC',
      endDate: '2027-03-01',
      excludeDates: '2026-12-25, 2027-01-01',
    },
  };
  const examples: Array<[string, OrchestrationTriggerDialogState, boolean]> = [
    // HS2-40GPZK: fixed values in Use Template…'s typed controls (a priority, projects and a checkbox).
    [
      'Triggers…: New Trigger',
      triggerState({
        mode: 'setup',
        form: setup,
        detailActive: true,
        fixedInputs: { priority: 'low', web: 'api', contract: false },
      }),
      false,
    ],
    [
      'Triggers…: New Schedule Trigger',
      triggerState({ mode: 'setup', form: scheduled, detailActive: true, review: undefined }),
      false,
    ],
    ['Triggers…: On', triggerState({ selected: triggers[0]?.trigger_id }), false],
    ['Triggers…: Dry Run', triggerState(), false],
    [
      'Triggers…: Overlapping Run Skipped',
      triggerState({
        triggers: [demoOverlapTrigger(), ...triggers.slice(1)],
        selected: triggers[0]?.trigger_id,
      }),
      false,
    ],
    ['Triggers…: Needs Review', triggerState({ selected: triggers[3]?.trigger_id }), false],
    ['Triggers…: Paused', triggerState({ selected: triggers[2]?.trigger_id }), false],
    ['Triggers…: No Triggers Yet', triggerState({ triggers: [], selected: undefined, review: undefined }), false],
    ['Triggers…: Loading', triggerState({ loading: true, triggers: [], selected: undefined }), false],
    ['Triggers…: Phone', triggerState({ detailActive: true }), true],
  ];
  return (
    <>
      {examples.map(([label, state, compact]) => (
        <CatalogExample label={label} viewport={{ width: compact ? 'compact' : 'full' }}>
          <OrchestrationTriggerDialog state={state} compact={compact} embedded />
        </CatalogExample>
      ))}
    </>
  );
}

/** The catalog entry this file renders; orchestration-demo.tsx wires the header's actions (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'orchestration-toolbar': {
      catalogExamples: true,
      stackWidth: 'full',
      Demo: OrchestrationToolbarDemo,
      Settings: OrchestrationDemoSettings,
      reset: resetOrchestrationDemo,
    },
  },
};
