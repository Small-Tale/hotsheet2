import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { Select } from '@kerfjs/ui/select';
import { wireWorkbench } from '@kerfjs/ui/wire-workbench';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { wireOrchestrationTimeline } from '../components/orchestration-timeline-interactions';
import { OrchestrationTimelineView } from '../components/orchestration-timeline-view';
import { TicketRow } from '../components/ticket-row';
import { CI_WATCH_REASONS } from '../orchestration-run-checks';
import type { OrchestrationTimeline, TimelineItem, TimelinePhase } from '../orchestration-timeline';
import { findTimelineItem, timelineCard } from '../orchestration-timeline-board';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { DEMO_NOW, demoClock, demoHomeOutages, demoTemplateHeld, demoTimeline } from './orchestration-fixtures';
import { syncSettingsControls } from './settings-controls';

/** HS2-J89JC7: the Orchestration view's production components with synthetic timelines. */
export const orchestrationDemoSettings = {
  phase: signal<TimelinePhase>('running'),
  selected: signal('step-3'),
  phoneOverviewOpen: signal(false),
  proposeAvailable: signal(true),
  /** HS2-5RYXNN, HS2-FDS95D: the planning session's state: none, working, finished its turn, or waiting. */
  planning: signal(''),
  busy: signal(false),
  /** HS2-YSRT6Y: no explicit goal is open, so planning works through all open tickets. */
  defaultGoal: signal(false),
  /** HS2-R2N33M: placement runs because the policy leaves it Auto and a plan exists. */
  autoPlacement: signal(false),
  /** HS2-D9KP86: no policy is saved, so Start Orchestration saves the defaults and the banner leads to them. */
  policyAbsent: signal(false),
  /** HS2-38R8J2: placement was never on, so a paused plan reads Not Started under its dry-run banner. */
  neverStarted: signal(false),
  /** HS2-FXY5QM: the condition of API-12's run: '' is a worker at work. */
  runCondition: signal(''),
  /** HS2-65AD6J: how the project's integrator stands for a card with a run; '' shows no Integration section. */
  integrator: signal('keep'),
  /** HS2-747WQA: what the ready DOC-9 waits for: a held resource, or a Models pattern that resolves to no model. */
  docWait: signal('resource_held'),
  /** HS2-A7YCB2: API-12's CI gate: '' is pending; an unknown reason offers Link Again. */
  ciGate: signal(''),
  /**
   * HS2-89578K: the done API-11's CI verdict: '' is none linked; `failed` reads as needing repair. HS2-GPABYY:
   * `deploy_failed` and `changes_requested` fail its deployment or its review instead.
   */
  doneCi: signal(''),
  basisReview: signal(false),
  collapsed: signal<string[]>([]),
};

export const ORCHESTRATION_DEMO_PHASES: ReadonlyArray<{ value: TimelinePhase; label: string }> = [
  { value: 'running', label: 'Running' },
  { value: 'paused', label: 'Paused' },
  { value: 'proposed', label: 'Proposed Plan' },
  { value: 'no_plan', label: 'No Plan Yet' },
  { value: 'no_projects', label: 'No Projects Yet' },
];

const PLANNING = [
  { value: '', label: 'None' },
  { value: 'planning', label: 'Working' },
  { value: 'replannable', label: 'Finished Its Turn' },
  { value: 'waiting', label: 'Waiting in Its Terminal' },
  // HS2-190RDX: a plan update drafts while the current plan runs.
  { value: 'updating', label: 'Updating the Plan' },
  // HS2-N5BDE4: the planner asked the person a question on a goal ticket.
  { value: 'asked', label: 'Asked a Question' },
];

const INTEGRATOR = [
  { value: '', label: 'Not Read' },
  { value: 'start', label: 'Starts' },
  { value: 'keep', label: 'Running' },
  { value: 'wind_down', label: 'Winding Down' },
  { value: 'not_started', label: 'Not Started: Session Limit' },
  { value: 'opt_out', label: 'Not Started: Integrates by Hand' },
  // HS2-747WQA: the project's Models pattern resolves to no model its machine reports.
  { value: 'no_model', label: 'Not Started: No Model Resolves' },
  // HS2-GK6HC8: every AI tool it may run is signed out on the home's machine.
  { value: 'signed_out', label: 'Not Started: AI Tool Signed Out' },
  { value: 'unavailable', label: 'Unavailable' },
  { value: 'none', label: 'Not Needed' },
];

const RUN_CONDITIONS = [
  { value: '', label: 'A Worker at Work' },
  { value: 'intervened', label: 'No Worker Holds It' },
  { value: 'paused', label: 'Paused' },
  { value: 'cancelling', label: 'Cancelling' },
  { value: 'unreachable', label: 'Project Unreachable' },
  // HS2-9FS7YX: the scheduler holds the step back: its sessions ended before they took up the work, or the last
  // one is kept for a person.
  { value: 'held', label: 'Held: Sessions Never Joined' },
  { value: 'unjoined', label: 'Session Kept Without Joining' },
  // HS2-JGNCAR: the project's home gave the ticket to its own worker; the session placed here is free.
  { value: 'elsewhere', label: 'Another Worker Took It' },
];

/** HS2-9FS7YX: API-12 as the scheduler holds it back, its latest decision logged after its run started. */
function heldItem(item: TimelineItem, condition: string): TimelineItem {
  const at = DEMO_NOW - 60_000;
  if (condition === 'held')
    return {
      ...item,
      session_state: 'lost',
      placement: {
        at_ms: at,
        decision: 'unplaced',
        reason: 'never_joined',
        detail: 'replacements_exhausted',
        retry_at_ms: DEMO_NOW + 58 * 60_000,
      },
    };
  return {
    ...item,
    placement: { at_ms: at, decision: 'keep', reason: 'never_joined', detail: 'replacements_exhausted' },
  };
}

/** HS2-89578K: the done API-11's run with the chosen CI verdict. */
function withDoneCi(timeline: OrchestrationTimeline): OrchestrationTimeline {
  const ci = orchestrationDemoSettings.doneCi.value;
  if (!ci) return timeline;
  return {
    ...timeline,
    waves: timeline.waves.map((wave) => ({
      ...wave,
      items: wave.items.map((item) =>
        item.step_id === 'step-1' && item.run ? { ...item, run: { ...item.run, ...DONE_GATES[ci] } } : item,
      ),
    })),
  };
}

/** HS2-36XDDX: DOC-9 held for its template's accept, when the settings choose that wait. */
export function withHeldTemplate(timeline: OrchestrationTimeline): OrchestrationTimeline {
  if (orchestrationDemoSettings.docWait.value !== 'template_plan_not_accepted') return timeline;
  return {
    ...timeline,
    waves: timeline.waves.map((wave) => ({
      ...wave,
      items: wave.items.map((item) => (item.step_id === 'step-8' ? demoTemplateHeld(item) : item)),
    })),
  };
}

/** HS2-FXY5QM: the running timeline with API-12's run in the chosen condition. */
export function runningTimeline(phase: TimelinePhase = 'running') {
  const timeline = withSignedOut(withHeldTemplate(withDoneCi(demoTimeline(phase)))),
    condition = orchestrationDemoSettings.runCondition.value;
  if (orchestrationDemoSettings.basisReview.value) {
    for (const wave of timeline.waves) {
      const item = wave.items.find(({ step_id }) => step_id === 'step-5');
      if (item) item.provisional = { state: 'at_risk', basis_review_required: true, gates: [] };
    }
  }
  if (!condition) return timeline;
  if (condition === 'elsewhere')
    return {
      ...timeline,
      waves: timeline.waves.map((wave) => ({
        ...wave,
        items: wave.items.map((item) =>
          item.step_id === 'step-3' && item.run
            ? {
                ...item,
                tool: undefined,
                model: undefined,
                session_id: undefined,
                session_state: undefined,
                worked_elsewhere: true,
                run: { ...item.run, worker_id: 'home-worker-1' },
              }
            : item,
        ),
      })),
    };
  if (condition === 'held' || condition === 'unjoined')
    return {
      ...timeline,
      waves: timeline.waves.map((wave) => ({
        ...wave,
        items: wave.items.map((item) => (item.step_id === 'step-3' ? heldItem(item, condition) : item)),
      })),
    };
  const change = (run: NonNullable<TimelineItem['run']>) => ({
    ...run,
    state: condition === 'intervened' ? 'intervened' : run.state,
    paused: condition === 'paused' || run.paused,
    cancel_requested: condition === 'cancelling' || run.cancel_requested,
    unreachable_since_ms: condition === 'unreachable' ? DEMO_NOW - 600_000 : run.unreachable_since_ms,
  });
  return {
    ...timeline,
    waves: timeline.waves.map((wave) => ({
      ...wave,
      items: wave.items.map((item) =>
        item.step_id === 'step-3' && item.run ? { ...item, run: change(item.run) } : item,
      ),
    })),
  };
}

const DOC_WAITS = [
  { value: 'resource_held', label: 'A Held Resource' },
  { value: 'model_unresolved', label: 'Models Not Reported' },
  { value: 'no_matching_model', label: 'No Matching Model' },
  // HS2-36XDDX: its template holds it until someone accepts the proposed plan.
  { value: 'template_plan_not_accepted', label: 'Its Template’s Accept' },
  // HS2-ZRPZJJ: its AI tool is signed out on its machine (and on API's).
  { value: 'tool_signed_out', label: 'Its AI Tool Signed Out' },
];

/** HS2-ZRPZJJ: the scheduler's detail when DOC-9's AI tool is signed out on its machine. */
export const DEMO_SIGNED_OUT = 'tool_signed_out:claude';

/** HS2-ZRPZJJ: DOC-9's last pass found Claude signed out, when the settings choose that wait. */
function withSignedOut(timeline: OrchestrationTimeline): OrchestrationTimeline {
  if (orchestrationDemoSettings.docWait.value !== 'tool_signed_out') return timeline;
  const placement = {
    at_ms: DEMO_NOW - 60_000,
    decision: 'unplaced' as const,
    reason: 'no_tool_available',
    detail: DEMO_SIGNED_OUT,
  };
  return {
    ...timeline,
    waves: timeline.waves.map((wave) => ({
      ...wave,
      items: wave.items.map((item) => (item.step_id === 'step-8' ? { ...item, placement } : item)),
    })),
  };
}

const CI_GATES = [
  { value: '', label: 'Pending' },
  { value: 'not_watched', label: 'Not Watched' },
  { value: 'watch_ended', label: 'Watch Ended' },
  { value: 'watch_gone', label: 'Watch Gone' },
  // HS2-2751D6: the gate failed, and the Gates section says what to do.
  { value: 'failed', label: 'Failed' },
];

/** HS2-A7YCB2: API-12's CI gate in the chosen state, as the view parses it. */
export function demoCiGate() {
  const reason = orchestrationDemoSettings.ciGate.value,
    commit = '3f9c2a1d00';
  if (!reason) return { kind: 'ci', state: 'pending', provider: 'github-actions', commit, gate_id: 'gate-ci' };
  if (reason === 'failed')
    return { kind: 'ci', state: 'failed', provider: 'github-actions', commit, gate_id: 'gate-ci' };
  return {
    kind: 'ci',
    state: `unknown: ${CI_WATCH_REASONS[reason]}`,
    provider: 'github-actions',
    commit,
    gate_id: 'gate-ci',
    relink: { commit, provider: 'github-actions', repository: 'acme/synthetic-api', workflow: 'CI', branch: 'main' },
  };
}

const DONE_CI = [
  { value: '', label: 'None Linked' },
  { value: 'passed', label: 'Passed' },
  { value: 'failed', label: 'Failed' },
  { value: 'deploy_failed', label: 'Passed, Deploy Failed' },
  { value: 'changes_requested', label: 'Passed, Changes Requested' },
];

/** HS2-GPABYY: the run's gate verdicts each Done API-11 choice sets. */
const DONE_GATES: Readonly<Record<string, { ci_gate: string; deployment_gate?: string; review_gate?: string }>> = {
  passed: { ci_gate: 'passed' },
  failed: { ci_gate: 'failed' },
  deploy_failed: { ci_gate: 'passed', deployment_gate: 'failed' },
  changes_requested: { ci_gate: 'passed', review_gate: 'failed' },
};

const SELECTIONS = [
  { value: 'step-3', label: 'API-12 Running' },
  { value: 'step-5', label: 'DOC-7 Provisional' },
  { value: 'step-6', label: 'API-15 Waits for Permission' },
  { value: 'step-7', label: 'WEB-30 Waits for a Decision' },
  { value: 'step-8', label: 'DOC-9 Ready' },
  { value: 'step-9', label: 'WEB-35 Waits on a Prerequisite' },
  { value: 'step-10', label: 'DOC-11 Waits on a Milestone' },
  { value: 'step-1', label: 'API-11 Done' },
];

export function resetOrchestrationDemo(root?: ParentNode): void {
  const settings = orchestrationDemoSettings;
  settings.phase.value = 'running';
  settings.selected.value = 'step-3';
  settings.phoneOverviewOpen.value = false;
  settings.proposeAvailable.value = true;
  settings.planning.value = '';
  settings.busy.value = false;
  settings.defaultGoal.value = false;
  settings.autoPlacement.value = false;
  settings.policyAbsent.value = false;
  settings.neverStarted.value = false;
  settings.runCondition.value = '';
  settings.integrator.value = 'keep';
  settings.docWait.value = 'resource_held';
  settings.ciGate.value = '';
  settings.doneCi.value = '';
  settings.basisReview.value = false;
  settings.collapsed.value = [];
  if (root)
    syncSettingsControls(root, 'orchestration', {
      values: {
        phase: settings.phase.value,
        selected: settings.selected.value,
        planning: settings.planning.value,
        integrator: settings.integrator.value,
        'doc-wait': settings.docWait.value,
        'ci-gate': settings.ciGate.value,
        'done-ci': settings.doneCi.value,
        'run-condition': settings.runCondition.value,
      },
      checked: {
        'propose-available': settings.proposeAvailable.value,
        busy: settings.busy.value,
        'default-goal': settings.defaultGoal.value,
        'auto-placement': settings.autoPlacement.value,
        'policy-absent': settings.policyAbsent.value,
        'never-started': settings.neverStarted.value,
        'basis-review': settings.basisReview.value,
      },
    });
}

/** The planner's availability, as the settings choose it. */
export const orchestrationDemoPropose = () =>
  orchestrationDemoSettings.proposeAvailable.value
    ? { available: true }
    : { available: false, reason: 'Choose an AI tool for this project in Settings first' };

const card = (step: string) => {
  const timeline = runningTimeline();
  return timelineCard(findTimelineItem(timeline, step)!.item, timeline, undefined, demoClock);
};

/** The work area opens at the right edge on wide screens and on the current wave on phones. */
export function OrchestrationTimelineViewDemo() {
  const timeline = runningTimeline(orchestrationDemoSettings.phase.value),
    view = (layout: 'grid' | 'paged') => (
      <OrchestrationTimelineView
        timeline={timeline}
        layout={layout}
        selectedStep={orchestrationDemoSettings.selected.value}
        collapsedGroups={orchestrationDemoSettings.collapsed.value}
        propose={orchestrationDemoPropose()}
        planning={orchestrationDemoSettings.planning.value}
        showPlanner={orchestrationDemoSettings.planning.value === 'waiting'}
        busy={orchestrationDemoSettings.busy.value}
        defaultGoal={orchestrationDemoSettings.defaultGoal.value}
        templates
        clock={demoClock}
      />
    );
  return (
    <>
      <CatalogExample
        label="Wide, Opens at the End"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        {view('grid')}
      </CatalogExample>
      <CatalogExample
        label="Phone, Opens on the Current Wave"
        viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        {view('paged')}
      </CatalogExample>
      {/* The shared TicketRow's orchestration line, as a list row and as a narrow card. */}
      <CatalogExample label="Card Orchestration Line" viewport={{ width: 'full' }}>
        <TicketRow {...card('step-6')} presentation="list" listEdge="only" />
      </CatalogExample>
      <CatalogExample label="Card Orchestration Line, Narrow" viewport={{ width: 'compact' }}>
        <TicketRow {...card('step-7')} presentation="column" />
      </CatalogExample>
      {/* HS2-F1BKQ0: this machine kept a step differently from the checked-in plan. */}
      <CatalogExample
        label="Plan Conflict"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <OrchestrationTimelineView
          error="plan_conflict"
          planHealth={{
            state: 'conflict',
            conflicts: ['step-3'],
            local: ['step-3'],
            discard_resolves: true,
          }}
          stepName={() => 'API-12'}
        />
      </CatalogExample>
      {/* HS2-EX594V: a multi-site project's home site is unavailable; there is no failover. */}
      <CatalogExample
        label="Home Site Unavailable"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <OrchestrationTimelineView
          timeline={{ ...timeline, home_outages: demoHomeOutages() }}
          propose={orchestrationDemoPropose()}
          clock={demoClock}
        />
      </CatalogExample>
      <CatalogExample
        label="Home Site Unavailable, Phone"
        viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <OrchestrationTimelineView
          timeline={{ ...timeline, home_outages: demoHomeOutages().slice(0, 1) }}
          layout="paged"
          propose={orchestrationDemoPropose()}
          clock={demoClock}
        />
      </CatalogExample>
      <CatalogExample label="Loading" viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}>
        <OrchestrationTimelineView loading />
      </CatalogExample>
      <CatalogExample
        label="Read Failed"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <OrchestrationTimelineView
          timeline={timeline}
          error="The server did not answer."
          propose={orchestrationDemoPropose()}
          clock={demoClock}
        />
      </CatalogExample>
    </>
  );
}

export const PHONE_OVERVIEW_DEMO_ID = 'orchestration-phone-overview-demo';

export function OrchestrationDemoSettings() {
  const settings = orchestrationDemoSettings;
  return (
    <DemoSettingsForm settings="orchestration">
      <Select name="phase" label="Phase" value={settings.phase.value} choices={ORCHESTRATION_DEMO_PHASES} />
      <Select name="selected" label="Selected Card" value={settings.selected.value} choices={SELECTIONS} />
      <Checkbox name="propose-available" checked={settings.proposeAvailable.value} label="Planner Available" />
      <Select name="planning" label="Planning Session" value={settings.planning.value} choices={PLANNING} />
      <Select name="integrator" label="Integrator" value={settings.integrator.value} choices={INTEGRATOR} />
      <Select name="doc-wait" label="DOC-9 Waits For" value={settings.docWait.value} choices={DOC_WAITS} />
      <Select name="ci-gate" label="API-12’s CI Gate" value={settings.ciGate.value} choices={CI_GATES} />
      <Select name="run-condition" label="API-12’s Run" value={settings.runCondition.value} choices={RUN_CONDITIONS} />
      <Select name="done-ci" label="Done API-11’s Gates" value={settings.doneCi.value} choices={DONE_CI} />
      <Checkbox name="basis-review" checked={settings.basisReview.value} label="DOC-7’s CI Evidence Is Ambiguous" />
      <Checkbox name="busy" checked={settings.busy.value} label="Change in Progress" />
      <Checkbox name="default-goal" checked={settings.defaultGoal.value} label="No Goal Ticket Open" />
      <Checkbox name="auto-placement" checked={settings.autoPlacement.value} label="Placement On by Default" />
      <Checkbox name="policy-absent" checked={settings.policyAbsent.value} label="No Policy Saved" />
      <Checkbox name="never-started" checked={settings.neverStarted.value} label="Never Started" />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings form, and the production view wiring with fixture bindings. */
function wireOrchestrationDemo(root: HTMLElement): () => void {
  const settings = orchestrationDemoSettings,
    scope = createScope();
  scope.add(
    delegate(root, 'change', '[data-settings="orchestration"] [name]', (_event, target) => {
      const control = target as FormControl,
        name = control.getAttribute('name');
      if (name === 'phase') settings.phase.value = control.value as TimelinePhase;
      if (name === 'selected') settings.selected.value = control.value;
      if (name === 'propose-available') settings.proposeAvailable.value = control.checked;
      if (name === 'planning') settings.planning.value = control.value;
      if (name === 'integrator') settings.integrator.value = control.value;
      if (name === 'doc-wait') settings.docWait.value = control.value;
      if (name === 'ci-gate') settings.ciGate.value = control.value;
      if (name === 'done-ci') settings.doneCi.value = control.value;
      if (name === 'run-condition') settings.runCondition.value = control.value;
      if (name === 'basis-review') settings.basisReview.value = control.checked;
      if (name === 'busy') settings.busy.value = control.checked;
      if (name === 'default-goal') settings.defaultGoal.value = control.checked;
      if (name === 'auto-placement') settings.autoPlacement.value = control.checked;
      if (name === 'policy-absent') settings.policyAbsent.value = control.checked;
      if (name === 'never-started') settings.neverStarted.value = control.checked;
    }),
  );
  scope.add(
    wireWorkbench(root, {
      id: PHONE_OVERVIEW_DEMO_ID,
      panels: {},
      compactNavigation: {
        active: signal(true),
        onBack: () => {
          settings.phoneOverviewOpen.value = false;
        },
      },
    }),
  );
  scope.add(
    wireOrchestrationTimeline(root, {
      showOverview: () => {
        settings.phoneOverviewOpen.value = true;
      },
      select: (step) => {
        settings.selected.value = step;
      },
      toggleGroup: (group) => {
        const current = settings.collapsed.value;
        settings.collapsed.value = current.includes(group)
          ? current.filter((item) => item !== group)
          : [...current, group];
      },
      start: () => {
        settings.phase.value = 'running';
      },
      pause: () => {
        settings.phase.value = 'paused';
      },
      propose: () => {
        settings.planning.value = 'planning';
      },
      updatePlan: () => {
        settings.planning.value = 'updating';
      },
      cancelPlanUpdate: () => {
        settings.planning.value = '';
      },
      answerQuestion: () => undefined,
      showPlanner: () => undefined,
      chooseProjects: () => undefined,
      runControl: () => undefined,
      showRequest: () => undefined,
      openGoal: () => undefined,
      acceptPlan: () => undefined,
      acceptAllPlans: () => undefined,
      runValidation: () => undefined,
      linkGate: () => undefined,
      reopen: () => undefined,
      showDecisions: () => undefined,
      loadEarlierDecisions: () => undefined,
      closeDecisions: () => undefined,
      keepCheckedInPlan: () => undefined,
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** The catalog entry this file renders (HS2-J89JC7); its wiring also drives the toolbar and inspector entries (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'orchestration-timeline-view': {
      catalogExamples: true,
      stackWidth: 'full',
      Demo: OrchestrationTimelineViewDemo,
      Settings: OrchestrationDemoSettings,
      reset: resetOrchestrationDemo,
    },
  },
  wire: wireOrchestrationDemo,
};
