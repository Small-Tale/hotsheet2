/**
 * HS2-J89JC7: how the orchestration timeline reads on the production ticket board. Pure: it turns the
 * server's waves (oldest first) into board columns with the newest on the left and Done on the right
 * (maintainer: "oldest (like done) should be rightmost and newest should be leftmost"), and each item
 * into the shared ticket-summary props with its orchestration line, grouped by project.
 */
import type { SemanticTone } from '@kerfjs/ui/badge';

import type { TicketStatus } from './components/status-badge';
import type { TicketBoardColumnProps } from './components/ticket-board-column';
import type { TicketRowContextLine, TicketRowProps } from './components/ticket-row';
import type {
  OrchestrationTargetLine,
  OrchestrationTimeline,
  TimelineItem,
  TimelineRun,
  TimelineWave,
} from './orchestration-timeline';
import { priorityFromWire } from './priority-wire';
import { provisionalLine } from './worker-provisional';

/** Formats a time of day, such as "15:00". Injected so tests are independent of the locale. */
export type ClockFormat = (ms: number) => string;

export const clockTime: ClockFormat = (ms) =>
  new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });

/** The prefix every orchestration card's qualified id carries, so selection never meets a ticket of this project. */
export const ORCHESTRATION_CARD_PREFIX = 'orchestration:';
export const orchestrationCardId = (stepId: string) => `${ORCHESTRATION_CARD_PREFIX}${stepId}`;
export const stepOfCard = (qualifiedId: string | undefined) =>
  qualifiedId?.startsWith(ORCHESTRATION_CARD_PREFIX) ? qualifiedId.slice(ORCHESTRATION_CARD_PREFIX.length) : undefined;

const ORDINALS = ['First', 'Second', 'Third', 'Fourth', 'Fifth', 'Sixth', 'Seventh', 'Eighth', 'Ninth', 'Tenth'];

const TOOL_NAMES: Record<string, string> = { claude: 'Claude', codex: 'Codex', gemini: 'Gemini' };
export const toolLabel = (tool: string | undefined) =>
  tool ? (TOOL_NAMES[tool] ?? tool.charAt(0).toUpperCase() + tool.slice(1)) : undefined;

/** The machine an item runs on: the paired server's label, this machine, or not bound here. */
export function machineLabel(item: Pick<TimelineItem, 'location' | 'machine_label'>): string {
  if (item.location === 'local') return 'This machine';
  if (item.location === 'remote') return item.machine_label ?? 'Remote server';
  return 'Not bound on this machine';
}

/**
 * HS2-ZRPZJJ: the machine as the end of a sentence ("signed out on Build Host", "on this machine"); "its
 * machine" when the item is not bound here or the machine is not known.
 */
export function machinePhrase(item: Pick<TimelineItem, 'location' | 'machine_label'> | undefined): string {
  if (item?.location === 'local') return 'this machine';
  if (item?.location === 'remote') return item.machine_label ?? 'its machine';
  return 'its machine';
}

const SIGNED_OUT = 'tool_signed_out:';

/** HS2-ZRPZJJ: the tool a scheduler detail `tool_signed_out:<tool>` names, or undefined for any other detail. */
export function signedOutTool(detail: string | undefined): string | undefined {
  return detail?.startsWith(SIGNED_OUT) && detail.length > SIGNED_OUT.length
    ? detail.slice(SIGNED_OUT.length)
    : undefined;
}

/** HS2-ZRPZJJ: why work waits on a signed-out tool, in plain words: "Claude is signed out on Build Host". */
export function signedOutText(tool: string, machine: string): string {
  return `${toolLabel(tool) ?? tool} is signed out on ${machine}`;
}

/** The ticket's display identity: its slug, or a short form of its native id. */
export const itemSlug = (item: TimelineItem) => item.slug ?? item.target.native_id.slice(-6);

/** A prerequisite named on a card: its slug, or the step's ticket. */
const firstWait = (item: TimelineItem) => item.waits_on?.[0]?.slug ?? item.waits_on?.[0]?.native_id.slice(-6);

/** The state words and tone of an item's orchestration line; running and done say it through the status badge. */
export function stateWords(item: TimelineItem, proposed: boolean): { label: string; tone: SemanticTone } | undefined {
  switch (item.state) {
    case 'running':
    case 'done':
      return undefined;
    case 'provisional':
      return { label: firstWait(item) ? `Provisional on ${firstWait(item)}` : 'Provisional', tone: 'info' };
    case 'ready': {
      // HS2-ZRPZJJ: the scheduler's last pass found its AI tool signed out on its machine. The machine badge
      // beside it names the machine, so the card's line stays short enough for the card at every width; the
      // inspector's Why It Is Not Running says it in full.
      const signedOut = item.placement?.decision === 'unplaced' ? signedOutTool(item.placement.detail) : undefined;
      if (signedOut) return { label: `${toolLabel(signedOut) ?? signedOut} is signed out`, tone: 'warning' };
      return { label: 'Ready', tone: 'success' };
    }
    case 'waits_for_prerequisite': {
      const wait = firstWait(item);
      if (proposed) return { label: wait ? `After ${wait}` : 'After its prerequisites', tone: 'neutral' };
      // HS2-2751D6: a prerequisite whose CI failed is repaired before this can start.
      if (wait && item.waits_on?.[0]?.reason === 'gate_failed')
        return { label: `Waits on ${wait} · CI failed`, tone: 'warning' };
      return { label: wait ? `Waits on ${wait}` : 'Waits on a prerequisite', tone: 'neutral' };
    }
    case 'waits_for_permission':
      return { label: 'Waits for permission', tone: 'warning' };
    case 'waits_for_decision':
      return {
        label: item.goal_slug ? `Waits for your decision on ${item.goal_slug}` : 'Waits for your decision',
        tone: 'warning',
      };
    // HS2-36XDDX: a step its template holds for a person's accept; the inspector says it in full.
    case 'waits_for_accept':
      return { label: 'Waits for the plan to be accepted', tone: 'warning' };
    default:
      return item.state satisfies never;
  }
}

/**
 * HS2-36XDDX: a held template step's plain-language reason, in full in the inspector. The card's line says it
 * shorter so it fits the card at every width.
 */
export const TEMPLATE_ACCEPT_WAIT = 'Waiting for someone to accept the template’s plan';

/**
 * HS2-0YHA2S: what the Orchestration header's one Accept Plan accepts: the steps held for their template's
 * accept, counted once each, and the templates they belong to, in timeline order. `undefined` when nothing is
 * held (placement is off, or every template plan was accepted).
 */
export function heldTemplatePlans(
  timeline: OrchestrationTimeline,
): { steps: number; templates: readonly string[] } | undefined {
  const steps = new Set<string>(),
    templates: string[] = [];
  for (const wave of timeline.waves)
    for (const item of wave.items) {
      if (item.state !== 'waits_for_accept') continue;
      steps.add(item.step_id);
      const name = item.accept?.template_name;
      if (name && !templates.includes(name)) templates.push(name);
    }
  return steps.size === 0 ? undefined : { steps: steps.size, templates };
}

/** HS2-0YHA2S: the header's status addition for held template steps, sentence style. */
export function heldTemplateStatus(held: { steps: number }): string {
  return held.steps === 1 ? ' · 1 step waits for an accept' : ` · ${held.steps} steps wait for an accept`;
}

/** HS2-0YHA2S: the header Accept Plan's tooltip, naming the templates whose plans it accepts. */
export function heldTemplateTitle(held: { steps: number; templates: readonly string[] }): string {
  const names =
    held.templates.length === 0
      ? 'the held templates'
      : held.templates.length === 1
        ? held.templates[0]
        : `${held.templates.slice(0, -1).join(', ')} and ${held.templates[held.templates.length - 1]}`;
  return `Accept the planned steps of ${names} (${held.steps} ${held.steps === 1 ? 'step' : 'steps'}); placement starts them within the Orchestration settings`;
}

/**
 * HS2-H5H9QP: work started ahead of a pending gate words its ledger state exactly as a worker's card does
 * (HS2-N8H97X), through the same `provisionalLine`: provisional with each gate's CI result, at risk naming
 * the failed prerequisites to repair first, or reopened. Confirmed work, or no record, says nothing here.
 */
function ledgerWords(item: TimelineItem): { label: string; tone: SemanticTone } | undefined {
  const record = item.provisional;
  if (!record) return undefined;
  const gates = record.gates.map((gate) => ({ slug: gate.slug ?? gate.native_id.slice(-6), result: gate.result })),
    line = provisionalLine(
      {
        qualified: `${item.target.connection_id}:${item.target.native_id}`,
        slug: itemSlug(item),
        state: record.state,
        basis_review_required: record.basis_review_required,
        gates,
      },
      gates.filter((gate) => gate.result === 'red').map((gate) => gate.slug),
    );
  return line?.state && line.stateTone ? { label: line.state, tone: line.stateTone } : undefined;
}

/**
 * HS2-FXY5QM: an unfinished run that is not plainly at work: its project stopped answering, a cancel waits
 * for the project, nobody holds its claim any more (`intervened`: the worker let go, or a person or another
 * worker took it), or a person paused it. Undefined for healthy work and for a finished run.
 */
export function runAttention(
  run: TimelineRun | undefined,
): { label: string; tone: SemanticTone; next?: string } | undefined {
  if (!run || ['completed', 'failed', 'cancelled'].includes(run.state)) return undefined;
  if (run.unreachable_since_ms !== undefined)
    return { label: 'Project unreachable', tone: 'warning', next: 'It is checked again when the project answers.' };
  if (run.cancel_requested)
    return { label: 'Cancelling', tone: 'neutral', next: 'The project has not confirmed the cancel yet.' };
  if (run.state === 'intervened')
    return {
      label: 'No worker holds it',
      tone: 'warning',
      // HS2-ESVYQH: a released run may be a handoff in review or one returned for corrections.
      next: 'Its handoff may be in review or back for corrections, which are placed again on their own; it is not done until its ticket is completed. Hand it off, record what happened with Correct…, or cancel the run.',
    };
  if (run.paused) return { label: 'Paused', tone: 'neutral', next: 'Resume it to let its worker continue.' };
  return undefined;
}

/**
 * The inspector's Tool row: the step's tool; not known here when another worker took the ticket and the step
 * names none (HS2-JGNCAR), else chosen at placement.
 */
export function toolText(item: TimelineItem): string {
  return toolLabel(item.tool) ?? (item.worked_elsewhere ? 'Not known here' : 'Chosen when the work is placed');
}

/**
 * The inspector's Session row: the step's session and its state; none here when another worker took the
 * ticket (HS2-JGNCAR), ended for finished work, or still to be placed.
 */
export function sessionText(item: TimelineItem): string {
  if (item.worked_elsewhere) return 'None here: another worker took the ticket';
  if (item.session_id) return `${toolLabel(item.tool) ?? 'AI'} session, ${item.session_state ?? 'state unknown'}`;
  return item.state === 'done' ? 'Ended' : 'Starts when the work is placed';
}

/**
 * HS2-9FS7YX: a running card's work that the scheduler holds back, so nobody is at work on it although its run is
 * unfinished. The step's latest logged decision, made after its run was created, either leaves it unplaced while no
 * session runs for it (its sessions ended before they took up the work until the replacements ran out, or a
 * resource stays held), or keeps a session that never took up the work and is left for a person. Undefined for a
 * finished run, a session at work and a decision older than the run.
 */
export function schedulerHold(
  item: TimelineItem,
  clock: ClockFormat = clockTime,
): { label: string; tone: SemanticTone; next: string } | undefined {
  const run = item.run,
    hint = item.placement;
  // HS2-JGNCAR: another worker took the ticket, so no session of this machine is held back for it.
  if ((item.state !== 'running' && item.state !== 'provisional') || item.worked_elsewhere) return undefined;
  if (!run || !hint || ['completed', 'failed', 'cancelled'].includes(run.state) || hint.at_ms < run.created_at_ms)
    return undefined;
  if (hint.decision === 'keep' && hint.reason === 'never_joined' && hint.detail === 'replacements_exhausted')
    return {
      label: 'Session did not join',
      tone: 'warning',
      next: 'Its session never took up the work and is left for you: check it in its terminal, or work the ticket by hand.',
    };
  if (hint.decision !== 'unplaced' || item.session_state === 'running') return undefined;
  return {
    label: hint.retry_at_ms === undefined ? 'Held' : `Held until ${clock(hint.retry_at_ms)}`,
    tone: 'warning',
    next:
      hint.retry_at_ms === undefined
        ? 'No session works it now; the scheduler starts one when what it waits on changes.'
        : `No session works it now; the scheduler starts one again by ${clock(hint.retry_at_ms)}.`,
  };
}

/**
 * HS2-89578K: finished work whose run's CI gate failed (its ticket was completed before its CI went red): the
 * card reads as needing repair, not as plainly done. HS2-GPABYY: so does finished work whose deployment failed,
 * or whose review asks for changes. CI first, then the deployment, then the review. Undefined for any other
 * state or verdict.
 */
export function doneRepair(item: TimelineItem): { label: string; tone: SemanticTone; next: string } | undefined {
  if (item.state !== 'done' || !item.run) return undefined;
  if (item.run.ci_gate === 'failed')
    return {
      label: 'CI failed',
      tone: 'warning',
      next: 'Its ticket is completed, but its CI failed, so the work needs a fix: repair it as the Gates section says.',
    };
  if (item.run.deployment_gate === 'failed')
    return {
      label: 'Deploy failed',
      tone: 'warning',
      next: 'Its ticket is completed, but its deployment failed: fix the deployment and request it again as the Gates section says.',
    };
  if (item.run.review_gate === 'failed')
    return {
      label: 'Changes requested',
      tone: 'warning',
      next: 'Its ticket is completed, but its review asks for changes: make them, then request the review again.',
    };
  return undefined;
}

/** HS2-9FS7YX: what keeps an unfinished run from plain work: its own condition first, then a scheduler hold. */
export function runNotice(
  item: TimelineItem,
  clock: ClockFormat = clockTime,
): { label: string; tone: SemanticTone; next?: string } | undefined {
  if (item.state !== 'running' && item.state !== 'provisional') return undefined;
  return runAttention(item.run) ?? schedulerHold(item, clock);
}

const RUN_STATES: Readonly<Record<string, string>> = {
  requested: 'Requested; its project has not been asked yet',
  queued: 'Queued for its project’s dispatcher',
  dispatched: 'Dispatched to a worker',
  intervened: 'No worker holds it',
  completed: 'Completed',
  failed: 'Failed',
  cancelled: 'Cancelled',
};

/** HS2-FXY5QM: a run's state in words for the inspector, never the bare code. */
export function runStateText(run: Pick<TimelineRun, 'state' | 'paused'>): string {
  const text = RUN_STATES[run.state] ?? run.state.replaceAll('_', ' ').replace(/^./, (first) => first.toUpperCase());
  return run.paused ? `${text}, paused` : text;
}

/** The badge an inspector shows for an item's state. */
export function stateBadge(item: TimelineItem): { label: string; tone: SemanticTone } {
  // HS2-9FS7YX: work the scheduler holds back is not running, though its run is unfinished.
  if (schedulerHold(item)) return { label: 'Held', tone: 'warning' };
  switch (item.state) {
    case 'running':
      return { label: 'Running', tone: 'pop' };
    case 'provisional':
      return { label: 'Provisional', tone: 'info' };
    case 'ready':
      return { label: 'Ready', tone: 'success' };
    case 'waits_for_prerequisite':
      return { label: 'Waits on a prerequisite', tone: 'neutral' };
    case 'waits_for_permission':
      return { label: 'Waits for permission', tone: 'warning' };
    case 'waits_for_decision':
      return { label: 'Waits for your decision', tone: 'warning' };
    case 'waits_for_accept':
      return { label: 'Waits for accept', tone: 'warning' };
    case 'done': {
      // HS2-89578K, HS2-GPABYY: done work whose CI, deployment or review failed needs repair.
      const repair = doneRepair(item);
      return repair ? { label: `Done · ${repair.label}`, tone: 'warning' } : { label: 'Done', tone: 'neutral' };
    }
    default:
      return item.state satisfies never;
  }
}

function relative(ms: number, from: number): string {
  const minutes = Math.round((ms - from) / 60_000);
  if (minutes < 60) return `About +${Math.max(minutes, 1)} min`;
  return `About +${Math.round(minutes / 60)} h`;
}

const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString();

function about(ms: number, now: number, clock: ClockFormat): string {
  return sameDay(ms, now) ? `About ${clock(ms)}` : `Tomorrow ${clock(ms)}`;
}

/** A column title: the wave's name and its estimated start. */
export function waveTitle(wave: TimelineWave, timeline: OrchestrationTimeline, clock: ClockFormat = clockTime): string {
  const at = wave.estimated_start_ms,
    now = timeline.now_ms;
  switch (wave.kind) {
    case 'done':
      return 'Done';
    case 'working_now':
      return 'Working Now';
    case 'next':
      return at === undefined ? 'Next' : `Next · ${about(at, now, clock)}`;
    case 'then':
      return at === undefined ? 'Then' : `Then · ${about(at, now, clock)}`;
    case 'later':
      return at === undefined ? 'Later' : `Later · ${about(at, now, clock)}`;
    case 'planned': {
      const name = ORDINALS[wave.ordinal] ?? `Wave ${wave.ordinal + 1}`;
      return wave.ordinal === 0 || at === undefined ? `${name} · On Start` : `${name} · ${relative(at, now)}`;
    }
    default:
      return wave.kind satisfies never;
  }
}

const STATUSES: readonly TicketStatus[] = ['not_started', 'started', 'completed', 'verified'];

function cardStatus(item: TimelineItem): TicketStatus {
  if (item.state === 'done') return item.status === 'verified' ? 'verified' : 'completed';
  if (item.state === 'running' || item.state === 'provisional') return 'started';
  const known = STATUSES.find((status) => status === item.status);
  return known === 'completed' || known === 'verified' ? 'not_started' : (known ?? 'not_started');
}

/**
 * The orchestration line of an item, as every ticket row shows it: the state in words with a tone,
 * where it runs (machine · tool) and the goal ticket. Shared by the timeline's cards and, through
 * {@link targetLineOrchestration}, a target project's List and Columns (HS2-S3FKJ7).
 */
export function orchestrationLine(
  item: TimelineItem,
  proposed: boolean,
  clock: ClockFormat = clockTime,
): TicketRowContextLine {
  const words = runNotice(item, clock) ?? doneRepair(item) ?? ledgerWords(item) ?? stateWords(item, proposed),
    tool = toolLabel(item.tool);
  return {
    state: words?.label,
    stateTone: words?.tone,
    placement: tool ? `${machineLabel(item)} · ${tool}` : machineLabel(item),
    goal: item.goal_slug,
    goalTitle: item.goal_title,
  };
}

/** HS2-S3FKJ7: the key of a target ticket in its own project, `connection_id:native_id`. */
export const targetLineKey = (connectionId: string, nativeId: string) => `${connectionId}:${nativeId}`;

/**
 * HS2-S3FKJ7: a target ticket's orchestration line in its own project. The goal ticket belongs to the
 * orchestration project, so its tooltip names that project.
 */
export function targetLineOrchestration(line: OrchestrationTargetLine): TicketRowContextLine {
  const base = orchestrationLine(line.item, line.proposed),
    goalTitle = line.item.goal_title ? `${line.item.goal_title}, in ${line.owner_label}` : `In ${line.owner_label}`;
  return { ...base, goalTitle };
}

/** HS2-S3FKJ7: a target project's lines by ticket key. */
export function targetLineMap(lines: readonly OrchestrationTargetLine[]): ReadonlyMap<string, TicketRowContextLine> {
  return new Map(
    lines.map((line) => [
      targetLineKey(line.item.target.connection_id, line.item.target.native_id),
      targetLineOrchestration(line),
    ]),
  );
}

/** The card's trailing time: when it started or finished, or when it is expected to start. */
export function cardTime(item: TimelineItem, timeline: OrchestrationTimeline, clock: ClockFormat = clockTime): string {
  if (item.state === 'done') return item.finished_at_ms === undefined ? 'Done' : `Done ${clock(item.finished_at_ms)}`;
  if (item.started_at_ms !== undefined && (item.state === 'running' || item.state === 'provisional'))
    return `Since ${clock(item.started_at_ms)}`;
  const at = item.estimated_start_ms;
  if (at === undefined) return 'Not estimated';
  if (timeline.phase === 'proposed') return at <= timeline.now_ms ? 'On start' : relative(at, timeline.now_ms);
  return about(at, timeline.now_ms, clock);
}

/** The shared ticket-summary props of one timeline card. */
export function timelineCard(
  item: TimelineItem,
  timeline: OrchestrationTimeline,
  selectedStep: string | undefined,
  clock: ClockFormat = clockTime,
): TicketRowProps {
  // HS2-FXY5QM: a run nobody is plainly working on says so on its line, without the busy spinner. HS2-9FS7YX: so
  // does one the scheduler holds back.
  const working = (item.state === 'running' || item.state === 'provisional') && !runNotice(item, clock),
    tool = toolLabel(item.tool),
    slug = itemSlug(item),
    orchestration = orchestrationLine(item, timeline.phase === 'proposed', clock);
  return {
    slug,
    qualifiedId: orchestrationCardId(item.step_id),
    title: item.title ?? `${slug} in ${item.project_label}`,
    status: cardStatus(item),
    startedPhase: working ? 'working' : undefined,
    priority: priorityFromWire(item.priority),
    category: item.category ?? 'task',
    tags: [],
    upNextEligible: false,
    blocked: item.state === 'waits_for_prerequisite' && timeline.phase !== 'proposed',
    busy: working,
    agentName: tool,
    remoteClaim: working && item.location === 'remote',
    updatedLabel: cardTime(item, timeline, clock),
    selected: item.step_id === selectedStep,
    draggable: false,
    // HS2-6GE7WM: cards gather by the site the work runs on, which the group name describes.
    group: item.site_id ?? item.target.target_id,
    groupName: item.project_label,
    contextLine: orchestration,
  };
}

const waveId = (wave: TimelineWave) => `orchestration-${wave.kind}${wave.kind === 'planned' ? `-${wave.ordinal}` : ''}`;

/**
 * The board's columns, newest on the left and Done on the right. In each column the cards are in the
 * order of the declared projects, so the shared group segments gather them by project.
 */
export function timelineColumns(
  timeline: OrchestrationTimeline,
  {
    selectedStep,
    collapsedGroups = [],
    clock = clockTime,
  }: { selectedStep?: string; collapsedGroups?: readonly string[]; clock?: ClockFormat } = {},
): TicketBoardColumnProps[] {
  return timeline.waves
    .map((wave) => ({
      id: waveId(wave),
      title: waveTitle(wave, timeline, clock),
      collapsedGroups,
      tickets: wave.items.map((item) => timelineCard(item, timeline, selectedStep, clock)),
    }))
    .reverse();
}

/** The id of the current wave: Working Now, or the first proposed wave. */
export function startColumnId(timeline: OrchestrationTimeline): string | undefined {
  const wave =
    timeline.waves.find((candidate) => candidate.kind === 'working_now') ??
    timeline.waves.find((candidate) => candidate.kind === 'planned' && candidate.ordinal === 0);
  return wave && waveId(wave);
}

export function findTimelineItem(timeline: OrchestrationTimeline | undefined, stepId: string | undefined) {
  if (!timeline || !stepId) return undefined;
  for (const wave of timeline.waves) {
    const found = wave.items.find((item) => item.step_id === stepId);
    if (found) return { item: found, wave };
  }
  return undefined;
}

/** HS2-38R8J2: how many items work now. */
function workingNow(timeline: OrchestrationTimeline): number {
  return timeline.waves
    .filter((wave) => wave.kind === 'working_now')
    .reduce((total, wave) => total + wave.items.length, 0);
}

/**
 * HS2-38R8J2: orchestration places nothing and never did: a proposed plan, or one whose work was started by
 * hand. The header labels it a dry run.
 */
export function dryRunPlan(timeline: OrchestrationTimeline): boolean {
  return timeline.phase === 'proposed' || (timeline.phase === 'paused' && timeline.never_started === true);
}

/** The toolbar's account of where orchestration stands. */
export function timelineStatus(timeline: OrchestrationTimeline, clock: ClockFormat = clockTime): string {
  const sessions = `${timeline.sessions} ${timeline.sessions === 1 ? 'Session' : 'Sessions'}`;
  switch (timeline.phase) {
    case 'no_projects':
      return 'No Projects Yet';
    case 'no_plan':
      return 'No Plan Yet';
    case 'proposed':
      return 'Proposed Plan · Not Started';
    case 'running':
      return timeline.running_since_ms === undefined
        ? `Running · ${sessions}`
        : `Running Since ${clock(timeline.running_since_ms)} · ${sessions}`;
    case 'paused':
      // HS2-38R8J2: work started by hand under a plan nobody ever started is not a pause.
      return timeline.never_started ? `Not Started · ${workingNow(timeline)} Working` : `Paused · ${sessions}`;
    default:
      return timeline.phase satisfies never;
  }
}

/** Why Start Orchestration is unavailable, in words. */
export function startBlockedReason(timeline: OrchestrationTimeline): string | undefined {
  switch (timeline.kick_off.start_blocked) {
    case undefined:
    case 'running':
      return undefined;
    case 'no_projects':
      return 'Add projects in Orchestration settings first';
    case 'no_plan':
      return 'There is no plan to start yet';
    case 'project_software':
      return 'Change the Project Type to Orchestration in General settings first';
    default:
      return timeline.kick_off.start_blocked satisfies never;
  }
}

/** HS2-1DC8X1: whether what blocks Start Orchestration is changed in Settings › Orchestration. */
export function startBlockedInSettings(timeline: OrchestrationTimeline): boolean {
  return timeline.kick_off.start_blocked === 'no_projects';
}

/**
 * HS2-D9KP86: what pressing Start Orchestration does, for its title and the dry-run banner. With no saved
 * policy it first saves the default one (the values Settings › Orchestration › Policy shows).
 */
export function startExplanation(timeline: OrchestrationTimeline): string {
  return timeline.kick_off.default_policy
    ? 'Start Orchestration saves the default policy shown in Orchestration settings and starts sessions within it'
    : 'Start Orchestration starts sessions within the Orchestration settings';
}

/**
 * HS2-2Z4M6M: the name Propose Plan's place takes while the press is on its way (`starting`) or a
 * planner starts or works; `replannable` keeps the button, so a press re-plans (HS2-FDS95D).
 */
export function plannerWorkingLabel(planning: string | undefined, busy: boolean): string | undefined {
  if (planning === 'planning') return 'Planning';
  if (planning === 'waiting') return 'Planner Waiting';
  return busy ? 'Starting Planner' : undefined;
}
