/**
 * HS2-15G5T4: the readiness plan of one Orchestration view card in words (docs/26 §26.15), for the card
 * inspector's Plan section (design HS2-2XJSJK). Pure: it reads the timeline the view already long-polls,
 * so the section adds no request. Reason codes are stable codes; unknown ones read as their words.
 */
import type { OrchestrationTimeline, TimelineItem, TimelineMilestoneWait } from './orchestration-timeline';

const LEVELS: Readonly<Record<string, string>> = {
  confirmed: 'Confirmed',
  provisional: 'Provisional',
  blocked: 'Blocked',
  stale: 'Not confirmed',
  cyclic: 'In a cycle',
  in_progress: 'In progress',
  finished: 'Finished',
};

/** What a reason code says about the prerequisite it names, as a phrase after the prerequisite's slug. */
const REASONS: Readonly<Record<string, string>> = {
  outside_focused_milestones: 'its ticket is outside the project’s focused milestones',
  dependency_outside_focused_milestones: 'a prerequisite is outside the project’s focused milestones',
  milestone_focus_unavailable: 'its project’s work focus is unavailable',
  prerequisite_not_finished: 'not finished yet',
  prerequisite_speculation_held: 'waiting for milestone confirmation',
  prerequisite_ticket_missing: 'its ticket no longer exists',
  prerequisite_in_cycle: 'it is in a cycle',
  gate_pending: 'integrated; its CI is still running',
  gate_failed: 'its CI failed',
  gate_not_linked: 'finished, but no CI gate is linked',
  gate_unknown: 'its CI result is unknown',
  target_unreachable: 'its project could not be reached',
  not_observed: 'not read yet',
  deployment_not_requested: 'no deployment was requested',
  deployment_pending: 'its deployment is pending',
  deployment_failed: 'its deployment failed',
  deployment_unknown: 'its deployment result is unknown',
  validation_step_missing: 'the validation step is missing',
  validation_not_run: 'the validation step has not run',
  validation_step_changed: 'the validation step changed since it ran',
  validation_failed: 'the validation step failed',
  validation_running: 'the validation step is running',
  validation_skipped: 'the validation step was skipped',
  validation_unavailable: 'the validation step could not run',
  validation_cancelled: 'the validation step was cancelled',
  validation_unverified: 'the validation result could not be confirmed',
  plan_cycle: 'its prerequisites lead back to this step',
  // HS2-2CR7H3: a milestone prerequisite's codes, for a surface that shows a code alone.
  milestone_member_open: 'some of its tickets are not finished',
  milestone_member_red_gate: 'the CI of one of its tickets failed',
  milestone_member_provisional: 'some of its tickets wait for CI',
  milestone_member_unverified: 'some of its tickets could not be confirmed',
  milestone_empty: 'it has no tickets',
  milestone_too_large: 'it has more than 256 tickets',
  milestone_source_unavailable: 'a ticket source of its project could not be read',
  milestone_open: 'it is not closed yet',
  milestone_not_planned: 'it was closed as not planned',
  milestone_unavailable: "it is not in its project's milestones",
  milestone_registry_conflict: 'its milestone file has a merge conflict',
};

const words = (code: string) => code.replaceAll('_', ' ');
const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** A readiness level in words: "Confirmed", "In a cycle", or the code's words for a newer level. */
export function readinessLevelText(level: string): string {
  return LEVELS[level] ?? sentence(words(level));
}

/** A reason code as a phrase, such as "its CI failed". */
export function readinessReasonText(code: string): string {
  return REASONS[code] ?? words(code);
}

/** How many member slugs a milestone line names before "and N more". */
const NAMED_MEMBERS = 3;

/** A `YYYY-MM-DD` date as "Fri, Dec 4": the calendar day itself, whatever the viewer's zone. */
export function dueDateText(dueOn: string, includeYear = false): string {
  const date = new Date(`${dueOn}T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return dueOn;
  return date.toLocaleDateString('en-US', {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    ...(includeYear ? { year: 'numeric' } : {}),
    timeZone: 'UTC',
  });
}

/** "Milestone Toolchain 2.0", or its id when the registry gave no title. */
export function milestoneLabel(wait: TimelineMilestoneWait): string {
  return `Milestone ${wait.title ?? wait.milestone_id}`;
}

/** "API-15, WEB-35, DOC-9 and 3 more": the members' slugs (an id's last six when none). */
function memberList(wait: TimelineMilestoneWait, codes?: readonly string[]): string {
  const members = (wait.members ?? []).filter((member) => !codes || codes.includes(member.code));
  const names = members.slice(0, NAMED_MEMBERS).map((member) => member.slug ?? member.native_id.slice(-6));
  const more = members.length - names.length;
  if (more > 0) return `${names.join(', ')} and ${more} more`;
  if (names.length < 2) return names.join('');
  return `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;
}

const RED_GATES = ['gate_failed', 'deployment_failed', 'review_changes_requested'];

/**
 * HS2-2CR7H3 (docs/38 §38.8): what keeps a milestone from holding, after its label: "6 of 20 tickets
 * not finished: API-15, WEB-35, DOC-9 and 3 more. Due Fri, Dec 4", "Waits for it to close", "Has no
 * tickets". The due date is added while the milestone is still being worked toward.
 */
export function milestoneWaitPhrase(wait: TimelineMilestoneWait): string {
  const members = wait.members ?? [];
  const waiting = members.length;
  const of = `${waiting} of ${wait.member_count} tickets`;
  const due = wait.due_on ? `. Due ${dueDateText(wait.due_on)}` : '';
  switch (wait.reason) {
    case 'milestone_member_open':
      return members.every((member) => member.code === 'prerequisite_not_finished')
        ? `${of} not finished: ${memberList(wait)}${due}`
        : `${of} have unmet requirements: ${memberList(wait)}${due}`;
    case 'milestone_member_red_gate':
      if (members.some((member) => member.code === 'deployment_failed' || member.code === 'review_changes_requested'))
        return `Required checks failed for ${memberList(wait, RED_GATES)}${due}`;
      return `CI failed on ${memberList(wait, RED_GATES)}${due}`;
    case 'milestone_member_provisional':
      return members.every((member) => member.code === 'gate_pending')
        ? `${of} wait for CI: ${memberList(wait)}${due}`
        : `${of} await confirmation: ${memberList(wait)}${due}`;
    case 'milestone_member_unverified':
      return `${of} could not be confirmed: ${memberList(wait)}${due}`;
    case 'milestone_empty':
      return `Has no tickets${due}`;
    case 'milestone_too_large':
      return 'Has more than 256 tickets, more than a plan step can wait on';
    case 'milestone_source_unavailable':
      return 'A ticket source of its project could not be read, so some of its tickets are unknown';
    case 'milestone_open':
      return `Waits for it to close${due}`;
    case 'milestone_not_planned':
      return 'Closed as not planned';
    case 'milestone_unavailable':
      return "Not in its project's milestones";
    case 'milestone_registry_conflict':
      return 'Its milestone file has a merge conflict';
    case 'target_unreachable':
      return 'Its project could not be reached';
    case 'not_observed':
      return 'Not read yet';
    default:
      return sentence(readinessReasonText(wait.reason));
  }
}

/** One line for a milestone a step waits on: "Waits for Milestone Toolchain 2.0 to close", or the label and phrase. */
export function milestoneWaitText(wait: TimelineMilestoneWait): string {
  if (wait.reason === 'milestone_open')
    return `Waits for ${milestoneLabel(wait)} to close${wait.due_on ? `. Due ${dueDateText(wait.due_on)}` : ''}`;
  return `${milestoneLabel(wait)}: ${milestoneWaitPhrase(wait)}`;
}

/**
 * Why the step stands at its level: each prerequisite it waits on with its reason ("API-12: its CI is
 * still running"), then the step's own reasons that name no prerequisite ("Its prerequisites lead back
 * to this step" for a cycle). With `omitPrerequisites` the prerequisites are left out because another
 * section of the inspector already lists them. Empty when nothing stands against the step.
 */
export function readinessWhy(item: TimelineItem, options: { omitPrerequisites?: boolean } = {}): string[] {
  const waits = item.waits_on ?? [];
  const milestones = item.waits_on_milestones ?? [];
  const lines = options.omitPrerequisites
    ? []
    : [
        ...waits.map((wait) => `${wait.slug ?? 'A prerequisite'}: ${readinessReasonText(wait.reason)}`),
        // HS2-2CR7H3: each milestone it waits on, in words.
        ...milestones.map(milestoneWaitText),
      ];
  const named = new Set([...waits.map((wait) => wait.reason), ...milestones.map((wait) => wait.reason)]);
  for (const code of item.reasons ?? [])
    if (!named.has(code) && !lines.includes(sentence(readinessReasonText(code))))
      lines.push(sentence(readinessReasonText(code)));
  return lines;
}

/** The unfinished steps that wait on this step's ticket, by their tickets' slugs (titles when no slug). */
export function readinessUnblocks(item: TimelineItem, timeline: OrchestrationTimeline): string[] {
  const labels: string[] = [];
  for (const other of timeline.waves.flatMap((wave) => wave.items)) {
    if (other.step_id === item.step_id || other.state === 'done') continue;
    const waits =
      (other.waits_on ?? []).some((wait) => wait.step_id === item.step_id) ||
      // HS2-2CR7H3: or on a milestone this step's ticket is a member of.
      (other.waits_on_milestones ?? []).some((wait) =>
        (wait.members ?? []).some((member) => member.step_id === item.step_id),
      );
    if (!waits) continue;
    const label = other.slug ?? other.title ?? `${other.project_label} ticket`;
    if (!labels.includes(label)) labels.push(label);
  }
  return labels;
}
