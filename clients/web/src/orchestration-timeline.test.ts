import { describe, expect, it } from 'vitest';

import { parseOrchestrationTargetLines, parseOrchestrationTimeline } from './orchestration-timeline';
import { defined } from './test-defined';
import { demoTimeline } from './ux-demo/orchestration-fixtures';

describe('orchestration timeline response contract (HS2-J89JC7)', () => {
  it('accepts every phase the server answers', () => {
    for (const phase of ['no_projects', 'no_plan', 'proposed', 'running', 'paused'] as const) {
      const timeline = demoTimeline(phase);
      expect(parseOrchestrationTimeline(JSON.parse(JSON.stringify(timeline)))).toEqual(timeline);
    }
  });

  it('checks the estimate and individual count values (HS2-D3SXNB)', () => {
    const timeline = demoTimeline('running');
    const future = { ...timeline, extra_hint: true };
    expect(parseOrchestrationTimeline(future)).toBe(future);
    expect(() => parseOrchestrationTimeline({ ...timeline, estimate: undefined })).toThrow(/orchestration timeline/);
    expect(() => parseOrchestrationTimeline({ ...timeline, counts: { done: '2' } })).toThrow(/orchestration timeline/);
  });

  it('refuses a drifted response instead of rendering half a view', () => {
    const valid = JSON.parse(JSON.stringify(demoTimeline('running'))) as Record<string, unknown>;
    const drifted = (change: (value: Record<string, unknown>) => void) => {
      const copy = JSON.parse(JSON.stringify(valid)) as Record<string, unknown>;
      change(copy);
      return () => parseOrchestrationTimeline(copy);
    };
    const firstItem = (value: Record<string, unknown>) =>
      (defined((value.waves as Array<Record<string, unknown>>)[1]).items as Array<Record<string, unknown>>)[0];
    expect(drifted((value) => delete value.declared)).toThrow(/orchestration timeline/);
    expect(drifted((value) => (value.phase = 'launching'))).toThrow();
    expect(drifted((value) => (value.running_since_ms = null))).toThrow();
    expect(drifted((value) => (defined((value.waves as Array<Record<string, unknown>>)[0]).kind = 'soon'))).toThrow();
    expect(drifted((value) => (defined(firstItem(value)).state = 'sleeping'))).toThrow();
    expect(drifted((value) => (defined(firstItem(value)).title = null))).toThrow();
    expect(
      drifted((value) => (defined(firstItem(value)).permission = { kind: 'approval', request_id: 'x', action: 'y' })),
    ).toThrow();
    expect(drifted((value) => ((value.kick_off as Record<string, unknown>).can_start = 'yes'))).toThrow();
    expect(() => parseOrchestrationTimeline([])).toThrow();
    // HS2-R2N33M: `automatic_by_default` is optional and boolean.
    expect(drifted((value) => (value.automatic_by_default = 'yes'))).toThrow();
    const byDefault = { ...demoTimeline('running'), automatic_by_default: true };
    expect(parseOrchestrationTimeline(JSON.parse(JSON.stringify(byDefault)))).toEqual(byDefault);
    // HS2-38R8J2: `never_started` is optional and boolean.
    expect(drifted((value) => (value.never_started = 1))).toThrow();
    const never = { ...demoTimeline('paused'), never_started: true };
    expect(parseOrchestrationTimeline(JSON.parse(JSON.stringify(never)))).toEqual(never);
    // HS2-D9KP86: `kick_off.default_policy` is optional and boolean.
    expect(drifted((value) => ((value.kick_off as Record<string, unknown>).default_policy = 'yes'))).toThrow();
    const defaults = {
      ...demoTimeline('proposed'),
      kick_off: { ...demoTimeline('proposed').kick_off, default_policy: true },
    };
    expect(parseOrchestrationTimeline(JSON.parse(JSON.stringify(defaults)))).toEqual(defaults);
    // HS2-2CR7H3: a milestone wait names its rule, reason and member count.
    const milestoneWait = (value: Record<string, unknown>) =>
      (
        defined(
          (defined((value.waves as Array<Record<string, unknown>>)[4]).items as Array<Record<string, unknown>>)[0],
        ).waits_on_milestones as Array<Record<string, unknown>>
      )[0];
    expect(milestoneWait(valid)?.rule).toBe('members_finished');
    expect(drifted((value) => (defined(milestoneWait(value)).rule = 'soon'))).toThrow();
    expect(drifted((value) => delete defined(milestoneWait(value)).member_count)).toThrow();
    expect(drifted((value) => (defined(milestoneWait(value)).due_on = 123))).toThrow();
    expect(drifted((value) => (defined(milestoneWait(value)).members = [{ native_id: 'x' }]))).toThrow();
  });
});

describe('orchestration target lines response contract (HS2-S3FKJ7)', () => {
  const item = () =>
    JSON.parse(JSON.stringify(defined(demoTimeline('running').waves[1]).items[0])) as Record<string, unknown>;
  const valid = () => ({
    version: 'v1',
    orchestrated: true,
    lines: [{ owner_checkout_id: 'launch-0123', owner_label: 'Launch', proposed: false, item: item() }],
  });

  it('accepts lines, an orchestrated project with none, and one nothing orchestrates', () => {
    expect(parseOrchestrationTargetLines(valid())).toEqual(valid());
    expect(parseOrchestrationTargetLines({ version: 'v', orchestrated: true, lines: [] }).lines).toEqual([]);
    expect(parseOrchestrationTargetLines({ version: 'v', orchestrated: false, lines: [] }).orchestrated).toBe(false);
    const counted = valid();
    (counted.lines[0] as Record<string, unknown>).also_planned = 2;
    expect(parseOrchestrationTargetLines(counted).lines[0]?.also_planned).toBe(2);
    // HS2-KB2Y51: a line another machine pushed names that machine.
    const pushed = valid();
    (pushed.lines[0] as Record<string, unknown>).observed_from = '01ARZ3NDEKTSV4RRFFQ69G5FA0';
    expect(parseOrchestrationTargetLines(pushed).lines[0]?.observed_from).toBe('01ARZ3NDEKTSV4RRFFQ69G5FA0');
  });

  it('refuses a drifted response', () => {
    const drifted = (change: (value: ReturnType<typeof valid>) => void) => {
      const copy = valid();
      change(copy);
      return () => parseOrchestrationTargetLines(copy);
    };
    expect(drifted((value) => delete (value as Partial<typeof value>).orchestrated)).toThrow(/orchestration timeline/);
    expect(drifted((value) => ((value.lines[0] as Record<string, unknown>).proposed = 'no'))).toThrow();
    expect(drifted((value) => ((value.lines[0] as Record<string, unknown>).owner_label = null))).toThrow();
    expect(drifted((value) => ((value.lines[0] as Record<string, unknown>).also_planned = -1))).toThrow();
    expect(drifted((value) => ((value.lines[0] as Record<string, unknown>).observed_from = 7))).toThrow();
    expect(drifted((value) => (defined(value.lines[0]).item.state = 'sleeping'))).toThrow();
    expect(() => parseOrchestrationTargetLines({ version: 'v', orchestrated: true })).toThrow();
  });

  it('checks the full ticket identity and a present run (HS2-D3SXNB)', () => {
    const view = valid();
    const line = defined(view.lines[0]);
    const parseWith = (item: Record<string, unknown>) =>
      parseOrchestrationTargetLines({ ...view, lines: [{ ...line, item }] });
    expect(() => parseWith({ ...line.item, goal: { native_id: 'fixture' } })).toThrow(/orchestration timeline/);
    expect(() => parseWith({ ...line.item, target: { target_id: 'fixture', native_id: 'fixture' } })).toThrow(
      /orchestration timeline/,
    );
    expect(() => parseWith({ ...line.item, run: { run_id: 'fixture', state: 'running', created_at_ms: 1 } })).toThrow(
      /orchestration timeline/,
    );
  });
});
