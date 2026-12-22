import { describe, expect, it } from 'vitest';

import {
  dueDateText,
  milestoneLabel,
  milestoneWaitPhrase,
  milestoneWaitText,
  readinessLevelText,
  readinessReasonText,
  readinessUnblocks,
  readinessWhy,
} from './orchestration-plan';
import type { TimelineItem, TimelineMilestoneWait } from './orchestration-timeline';
import { findTimelineItem } from './orchestration-timeline-board';
import { defined } from './test-defined';
import { demoTimeline } from './ux-demo/orchestration-fixtures';

const timeline = demoTimeline('running');
const item = (step: string) => findTimelineItem(timeline, step)!.item;

describe('the readiness plan in words (HS2-15G5T4)', () => {
  it('names every level of docs/26 §26.15 and reads a newer level as its words', () => {
    expect(
      ['confirmed', 'provisional', 'blocked', 'stale', 'cyclic', 'in_progress', 'finished'].map(readinessLevelText),
    ).toEqual(['Confirmed', 'Provisional', 'Blocked', 'Not confirmed', 'In a cycle', 'In progress', 'Finished']);
    expect(readinessLevelText('held_back')).toBe('Held back');
  });

  it('reads reason codes as phrases and an unknown code as its words', () => {
    expect(readinessReasonText('gate_pending')).toBe('integrated; its CI is still running');
    expect(readinessReasonText('plan_cycle')).toBe('its prerequisites lead back to this step');
    expect(readinessReasonText('some_new_code')).toBe('some new code');
    expect(readinessReasonText('milestone_focus_unavailable')).toBe('its project’s work focus is unavailable');
    expect(readinessReasonText('dependency_outside_focused_milestones')).toBe(
      'a prerequisite is outside the project’s focused milestones',
    );
  });

  it('HS2-VPD0ZV explains why a completed-looking prerequisite still holds its successor', () => {
    const waiting = item('step-9');
    const prerequisite = { ...defined(waiting.waits_on![0]), reason: 'prerequisite_speculation_held' };
    expect(
      readinessWhy({
        ...waiting,
        reasons: ['prerequisite_speculation_held'],
        waits_on: [prerequisite],
      }),
    ).toEqual([`${prerequisite.slug}: waiting for milestone confirmation`]);
  });

  it('says why per prerequisite, then the step’s own reasons, and nothing for a clear step', () => {
    expect(readinessWhy(item('step-7'))).toEqual(['API-12: integrated; its CI is still running']);
    expect(readinessWhy(item('step-8'))).toEqual([]);
    const cyclic: TimelineItem = { ...item('step-8'), level: 'cyclic', reasons: ['plan_cycle', 'plan_cycle'] };
    expect(readinessWhy(cyclic)).toEqual(['Its prerequisites lead back to this step']);
    const mixed: TimelineItem = {
      ...item('step-9'),
      reasons: ['prerequisite_not_finished', 'validation_failed'],
      waits_on: [...(item('step-9').waits_on ?? []), { ...defined(item('step-9').waits_on![0]), slug: undefined }],
    };
    expect(readinessWhy(mixed)).toEqual([
      'API-15: not finished yet',
      'A prerequisite: not finished yet',
      'The validation step failed',
    ]);
    // The Prerequisites section already lists what it waits on; only the step's own reasons remain.
    expect(readinessWhy(mixed, { omitPrerequisites: true })).toEqual(['The validation step failed']);
  });

  it('lists the unfinished steps that wait on this one, once each, and none for a leaf', () => {
    expect(readinessUnblocks(item('step-3'), timeline)).toEqual(['WEB-30']);
    expect(readinessUnblocks(item('step-4'), timeline)).toEqual(['DOC-7']);
    // HS2-2CR7H3: a step whose ticket is a member of a milestone another step waits on unblocks it.
    expect(readinessUnblocks(item('step-9'), timeline)).toEqual(['DOC-11']);
    expect(readinessUnblocks(item('step-10'), timeline)).toEqual([]);
    // A finished dependent no longer waits; a step without a slug reads by its title.
    const done = demoTimeline('running');
    const dependent = findTimelineItem(done, 'step-7')!.item;
    dependent.state = 'done';
    expect(readinessUnblocks(item('step-3'), done)).toEqual([]);
    const untitled = demoTimeline('running');
    const waiting = findTimelineItem(untitled, 'step-7')!.item;
    waiting.slug = undefined;
    expect(readinessUnblocks(item('step-3'), untitled)).toEqual(['Add the single sign-on login page']);
    waiting.title = undefined;
    expect(readinessUnblocks(item('step-3'), untitled)).toEqual(['Web ticket']);
  });
});

describe('a milestone prerequisite in words (HS2-2CR7H3)', () => {
  const toolchain = defined(item('step-10').waits_on_milestones![0]);
  const wait = (patch: Partial<TimelineMilestoneWait>): TimelineMilestoneWait => ({ ...toolchain, ...patch });
  const member = (slug: string | undefined, code = 'prerequisite_not_finished') => ({
    connection_id: 'tickets',
    native_id: `native-${slug ?? 'ABCDEF123456'}`,
    slug,
    code,
  });

  it('words the members-finished rule with the members that are not finished and the due date', () => {
    expect(milestoneWaitText(toolchain)).toBe(
      'Milestone Toolchain 2.0: 6 of 20 tickets not finished: API-15, WEB-35, DOC-12 and 3 more. Due Fri, Dec 4',
    );
    expect(readinessWhy(item('step-10'))).toEqual([milestoneWaitText(toolchain)]);
    // The Prerequisites section lists it; Why keeps only the step's own reasons.
    expect(readinessWhy(item('step-10'), { omitPrerequisites: true })).toEqual([]);
    const two = wait({ members: [member('API-1'), member(undefined)], member_count: 2, due_on: undefined });
    expect(milestoneWaitPhrase(two)).toBe('2 of 2 tickets not finished: API-1 and 123456');
    const one = wait({ members: [member('API-1')], member_count: 4, due_on: undefined });
    expect(milestoneWaitPhrase(one)).toBe('1 of 4 tickets not finished: API-1');
  });

  it('words the closed rule, both ways it does not hold', () => {
    const open = wait({ rule: 'closed', reason: 'milestone_open', members: [] });
    expect(milestoneWaitText(open)).toBe('Waits for Milestone Toolchain 2.0 to close. Due Fri, Dec 4');
    expect(milestoneWaitText({ ...open, due_on: undefined })).toBe('Waits for Milestone Toolchain 2.0 to close');
    expect(milestoneWaitPhrase(open)).toBe('Waits for it to close. Due Fri, Dec 4');
    expect(milestoneWaitText({ ...open, reason: 'milestone_not_planned' })).toBe(
      'Milestone Toolchain 2.0: Closed as not planned',
    );
  });

  it('words every other reason, and an unknown one as its words', () => {
    const rows: [Partial<TimelineMilestoneWait>, string][] = [
      [
        { reason: 'milestone_member_red_gate', members: [member('API-1'), member('API-2', 'gate_failed')] },
        'CI failed on API-2. Due Fri, Dec 4',
      ],
      [
        { reason: 'milestone_member_red_gate', members: [member('API-1', 'deployment_failed')] },
        'Required checks failed for API-1. Due Fri, Dec 4',
      ],
      [
        { reason: 'milestone_member_open', members: [member('API-1', 'review_pending')], member_count: 2 },
        '1 of 2 tickets have unmet requirements: API-1. Due Fri, Dec 4',
      ],
      [
        { reason: 'milestone_member_provisional', members: [member('API-1', 'gate_pending')], member_count: 3 },
        '1 of 3 tickets wait for CI: API-1. Due Fri, Dec 4',
      ],
      [
        { reason: 'milestone_member_provisional', members: [member('API-1')], member_count: 3 },
        '1 of 3 tickets await confirmation: API-1. Due Fri, Dec 4',
      ],
      [
        { reason: 'milestone_member_unverified', members: [member('API-1', 'gate_unknown')], member_count: 3 },
        '1 of 3 tickets could not be confirmed: API-1. Due Fri, Dec 4',
      ],
      [{ reason: 'milestone_empty', members: [], member_count: 0 }, 'Has no tickets. Due Fri, Dec 4'],
      [{ reason: 'milestone_too_large' }, 'Has more than 256 tickets, more than a plan step can wait on'],
      [
        { reason: 'milestone_source_unavailable' },
        'A ticket source of its project could not be read, so some of its tickets are unknown',
      ],
      [{ reason: 'milestone_unavailable' }, "Not in its project's milestones"],
      [{ reason: 'milestone_registry_conflict' }, 'Its milestone file has a merge conflict'],
      [{ reason: 'target_unreachable' }, 'Its project could not be reached'],
      [{ reason: 'not_observed' }, 'Not read yet'],
      [{ reason: 'milestone_from_the_future' }, 'Milestone from the future'],
    ];
    for (const [patch, phrase] of rows) expect(milestoneWaitPhrase(wait(patch))).toBe(phrase);
    expect(milestoneLabel(wait({ title: undefined }))).toBe('Milestone 7K3M9P2QXA');
    expect(readinessReasonText('milestone_open')).toBe('it is not closed yet');
  });

  it('reads a due date as its own calendar day in any zone, and leaves a malformed one as written', () => {
    expect(dueDateText('2026-12-04')).toBe('Fri, Dec 4');
    expect(dueDateText('2027-01-01')).toBe('Fri, Jan 1');
    expect(dueDateText('soon')).toBe('soon');
  });
});
