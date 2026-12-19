import { signal } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import type { TicketRowContextLine } from '../components/ticket-row';
import type { Project } from '../interactions/types';
import type { TargetLinesChannel } from '../orchestration-target-lines-feed';
import type { OrchestrationTargetLines } from '../orchestration-timeline';
import { findTimelineItem, machineLabel } from '../orchestration-timeline-board';
import type { RealtimeSubscriber } from '../realtime-channel';
import { ORCHESTRATION_TARGET_LINES_TOPIC } from '../realtime-protocol';
import { remoteHostLabel, remoteProjectTabName } from '../remote-projects/identity';
import { defined } from '../test-defined';
import { demoTimeline } from '../ux-demo/orchestration-fixtures';
import {
  createOrchestrationTargetLines,
  fromRemoteServer,
  mergeTargetLines,
  type TargetLinesApi,
  targetLinesHalvesFor,
} from './orchestration-target-lines';

const project = (id: string) => ({ id, name: id, apiPath: `/api/${id}` }) as Project;
const waiting = findTimelineItem(demoTimeline('running'), 'step-6')!.item;
const lines = (version: string, orchestrated = true, state = waiting.state): OrchestrationTargetLines => ({
  version,
  orchestrated,
  lines: orchestrated
    ? [{ owner_checkout_id: 'launch', owner_label: 'Launch', proposed: false, item: { ...waiting, state } }]
    : [],
});
const ticket = { connection_id: waiting.target.connection_id, native_id: waiting.target.native_id };
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const now = (run: () => void) => {
  run();
  return () => undefined;
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

/** A server double: answers queue in order; a read with nothing queued stays open until stopped. */
function server(answers: Array<OrchestrationTargetLines | Error>, onRead?: (after?: string) => void) {
  const asked: Array<{ checkout: string; after?: string }> = [];
  const open: AbortSignal[] = [];
  return {
    asked,
    open,
    client: () => ({
      orchestrationTargetLines: (checkout: string, after?: string, abort?: AbortSignal) => {
        asked.push({ checkout, after });
        onRead?.(after);
        const next = answers.shift();
        if (next === undefined) {
          if (abort) open.push(abort);
          return new Promise<OrchestrationTargetLines>(() => undefined);
        }
        return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
      },
    }),
  };
}

/** A tickets channel double for one topic: the test decides what is advertised and what arrives. */
function ticketsChannel(topic: string) {
  let offered: boolean | undefined;
  let subscriber: RealtimeSubscriber | undefined;
  let observe: (() => void) | undefined;
  const unsubscribe = vi.fn();
  const fake: TargetLinesChannel = {
    topicAvailable: (asked) => (asked === topic ? offered : undefined),
    onAvailableTopics(listener) {
      observe = listener;
      return () => {
        observe = undefined;
      };
    },
    subscribe(asked, follower) {
      expect(asked).toBe(topic);
      subscriber = follower;
      return unsubscribe;
    },
  };
  let version = 0;
  return {
    fake,
    unsubscribe,
    offer(value: boolean) {
      offered = value;
      observe?.();
    },
    latest(data: unknown) {
      version += 1;
      subscriber?.onLatest?.({ topic, version, data });
    },
  };
}

/** A local project's one half, read from a server double. */
const local = (fake: { client: () => Pick<TargetLinesApi, 'orchestrationTargetLines'> }) => (current: Project) =>
  targetLinesHalvesFor(current, [current], () => ({
    ...fake.client(),
    orchestrationRemoteTargetLines: () => Promise.reject(new Error('not asked')),
  }));

describe('a target project’s orchestration lines (HS2-S3FKJ7)', () => {
  it('reads once and holds no request open for a project nothing orchestrates', async () => {
    const fake = server([lines('v0', false)]);
    const shown = signal<Project | undefined>(project('api'));
    const controller = createOrchestrationTargetLines({ shown, halves: local(fake), afterPaint: now });
    await settle();
    expect(fake.asked).toEqual([{ checkout: 'api', after: undefined }]);
    expect(controller.lineFor('api', ticket)).toBeUndefined();
    controller.dispose();
  });

  it('long polls an orchestrated project by version and shows each change on the ticket it names', async () => {
    const fake = server([lines('v1'), lines('v2', true, 'running')]);
    const shown = signal<Project | undefined>(project('api'));
    const controller = createOrchestrationTargetLines({ shown, halves: local(fake), afterPaint: now });
    await settle();
    await settle();
    expect(fake.asked.map((read) => read.after)).toEqual([undefined, 'v1', 'v2']);
    // The running state speaks through the status badge, so the line keeps its place and goal only.
    expect(controller.lineFor('api', ticket)).toMatchObject({ state: undefined, goal: waiting.goal_slug });
    expect(controller.lineFor('other', ticket)).toBeUndefined();
    expect(controller.lineFor('api', { ...ticket, native_id: 'nope' })).toBeUndefined();
    // Leaving the ticket views stops the open read; the lines last read stay for the next cached paint.
    shown.value = undefined;
    expect(fake.open.at(-1)?.aborted).toBe(true);
    expect(controller.lineFor('api', ticket)).toMatchObject({ goal: waiting.goal_slug });
    controller.dispose();
  });

  it('switches projects, keeps lines through a failure, and refills after empty', async () => {
    const retryStarted = deferred<undefined>();
    const retryAllowed = deferred<undefined>();
    const refillApplied = deferred<undefined>();
    const emptySnapshot = deferred<TicketRowContextLine | undefined>();
    const fake = server(
      [lines('a1'), new Error('offline'), lines('a2'), { version: 'a3', orchestrated: true, lines: [] }, lines('a4')],
      (after) => {
        // The next cursor is requested only after the previous snapshot was applied.
        if (after === 'a3') emptySnapshot.resolve(controller.lineFor('api', ticket));
        if (after === 'a4') refillApplied.resolve(undefined);
      },
    );
    const delays: number[] = [];
    const shown = signal<Project | undefined>(project('api'));
    const controller = createOrchestrationTargetLines({
      shown,
      halves: local(fake),
      afterPaint: now,
      delay: (ms) => {
        delays.push(ms);
        retryStarted.resolve(undefined);
        return retryAllowed.promise;
      },
    });
    try {
      await retryStarted.promise;
      expect(fake.asked.map((read) => read.after)).toEqual([undefined, 'a1']);
      expect(controller.lineFor('api', ticket)?.state).toBe('Waits for permission');
      retryAllowed.resolve(undefined);

      expect(await emptySnapshot.promise).toBeUndefined();
      await refillApplied.promise;
      expect(delays).toEqual([1_000]);
      // After a failure the read starts again without a cursor (HS2-PYP3P1).
      expect(fake.asked.map((read) => read.after)).toEqual([undefined, 'a1', undefined, 'a2', 'a3', 'a4']);
      expect(controller.lineFor('api', ticket)?.state).toBe('Waits for permission');
      shown.value = project('web');
      expect(fake.asked.at(-1)).toEqual({ checkout: 'web', after: undefined });
      // The other project's lines stay cached for switching back; they never show for this one.
      expect(controller.lineFor('api', ticket)?.state).toBe('Waits for permission');
      expect(controller.lineFor('web', ticket)).toBeUndefined();
    } finally {
      controller.dispose();
      retryAllowed.resolve(undefined);
    }
    expect(fake.open.every((abort) => abort.aborted)).toBe(true);
  });

  it('reads only after the paint, and a switch before then reads nothing for the old project (HS2-8YHY6V)', async () => {
    const fake = server([lines('b1', false)]);
    const scheduled: Array<{ run: () => void; cancelled: boolean }> = [];
    const shown = signal<Project | undefined>(project('api'));
    const controller = createOrchestrationTargetLines({
      shown,
      halves: local(fake),
      afterPaint: (run) => {
        const entry = { run, cancelled: false };
        scheduled.push(entry);
        return () => {
          entry.cancelled = true;
        };
      },
    });
    expect(fake.asked).toEqual([]);
    shown.value = project('web');
    expect(scheduled.map((entry) => entry.cancelled)).toEqual([true, false]);
    expect(fake.asked).toEqual([]);
    defined(scheduled[1]).run();
    await settle();
    expect(fake.asked).toEqual([{ checkout: 'web', after: undefined }]);
    controller.dispose();
  });
});

describe('the lines of a remote project’s tab (HS2-3D8D6V, HS2-SHBSQF)', () => {
  const binding = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const remote = { id: `remote:${binding}:api-0123456789ab`, name: 'peer · API', apiPath: '/api/remote' } as Project;
  const other = { ...waiting, target: { ...waiting.target, native_id: 'other-ticket' }, step_id: 'step-other' };
  const answer = (
    version: string,
    owner: string,
    items = [waiting],
    orchestrated = true,
  ): OrchestrationTargetLines => ({
    version,
    orchestrated,
    lines: items.map((item) => ({ owner_checkout_id: owner, owner_label: owner, proposed: false, item })),
  });

  /** Both servers: answers queue per half; a read with nothing queued stays open until aborted. */
  function halves(here: Array<OrchestrationTargetLines | Error>, there: Array<OrchestrationTargetLines | Error>) {
    const asked: string[] = [];
    const aborted: string[] = [];
    const next = (queue: Array<OrchestrationTargetLines | Error>, label: string, abort?: AbortSignal) => {
      const value = queue.shift();
      if (value === undefined)
        return new Promise<OrchestrationTargetLines>((_, reject) => {
          abort?.addEventListener('abort', () => {
            aborted.push(label);
            reject(new DOMException('aborted', 'AbortError'));
          });
        });
      return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
    };
    const api = (apiPath: string) => ({
      orchestrationTargetLines: (_checkout: string, after?: string, abort?: AbortSignal) => {
        asked.push(`there ${after ?? '-'}`);
        expect(apiPath).toBe('/api/remote');
        return next(there, `there ${after ?? '-'}`, abort);
      },
      orchestrationRemoteTargetLines: (registration: string, checkout: string, after?: string, abort?: AbortSignal) => {
        asked.push(`here ${after ?? '-'}`);
        expect([apiPath, registration, checkout]).toEqual(['/api/owner', binding, 'api-0123456789ab']);
        return next(here, `here ${after ?? '-'}`, abort);
      },
    });
    return { asked, aborted, api };
  }

  it('merges this machine’s lines with the pushed ones, this machine winning per ticket', () => {
    const merged = mergeTargetLines(answer('h1', 'mine'), answer('t1', 'pushed', [waiting, other]));
    expect(merged.version).toBe('h1~t1');
    expect(merged.orchestrated).toBe(true);
    expect(merged.lines.map((line) => [line.owner_checkout_id, line.item.target.native_id])).toEqual([
      ['mine', waiting.target.native_id],
      ['pushed', 'other-ticket'],
    ]);
    expect(mergeTargetLines(undefined, answer('t', 'x', [], false))).toMatchObject({
      version: '-~t',
      orchestrated: false,
      lines: [],
    });
    expect(mergeTargetLines(answer('h', 'x', [], false), answer('t', 'pushed', [other])).orchestrated).toBe(true);
  });

  /** A controller over both halves of the remote tab, with an optional channel per API path. */
  function follow(
    fake: ReturnType<typeof halves>,
    channel?: (apiPath: string) => ReturnType<typeof ticketsChannel>['fake'] | undefined,
  ) {
    const shown = signal<Project | undefined>(remote);
    const controller = createOrchestrationTargetLines({
      shown,
      halves: (current) => targetLinesHalvesFor(current, [remote, project('owner')], fake.api),
      ...(channel ? { channel } : {}),
      afterPaint: now,
    });
    return { shown, controller };
  }

  it('reads both halves first, then each half waits on its own cursor', async () => {
    const fake = halves([answer('h1', 'mine')], [answer('t1', 'pushed', [other]), answer('t2', 'pushed', [])]);
    const { controller } = follow(fake);
    await settle();
    await settle();
    // The remote half changes first; this machine's wait stays open on its own version.
    expect(fake.asked).toEqual(['here -', 'there -', 'here h1', 'there t1', 'there t2']);
    expect(fake.aborted).toEqual([]);
    expect(
      controller.lineFor(remote.id, { connection_id: other.target.connection_id, native_id: 'other-ticket' }),
    ).toBeUndefined();
    expect(controller.lineFor(remote.id, ticket)?.goal).toBe(waiting.goal_slug);
    controller.dispose();
    expect(fake.aborted.sort()).toEqual(['here h1', 'there t2']);
  });

  it('keeps following one half while the other fails, and shows nothing when both first reads fail', async () => {
    const fake = halves(
      [answer('h1', 'mine'), answer('h2', 'mine', [other])],
      [new Error('remote server unavailable'), new Error('still unavailable')],
    );
    const delays: number[] = [];
    const shown = signal<Project | undefined>(remote);
    const controller = createOrchestrationTargetLines({
      shown,
      halves: (current) => targetLinesHalvesFor(current, [remote, project('owner')], fake.api),
      afterPaint: now,
      delay: (ms) => {
        delays.push(ms);
        return new Promise(() => undefined);
      },
    });
    await settle();
    await settle();
    // The unread remote half is asked again with no cursor and backs off; this machine's half moves on.
    expect(fake.asked).toEqual(['here -', 'there -', 'here h1', 'there -', 'here h2']);
    expect(delays).toEqual([1_000]);
    expect(
      controller.lineFor(remote.id, { connection_id: other.target.connection_id, native_id: 'other-ticket' })?.goal,
    ).toBe(waiting.goal_slug);
    controller.dispose();
    const down = halves([new Error('down')], [new Error('down too')]);
    const quiet = follow(down);
    await settle();
    expect(down.asked).toEqual(['here -', 'there -']);
    expect(quiet.controller.lineFor(remote.id, ticket)).toBeUndefined();
    quiet.controller.dispose();
  });

  it('keeps a local project on its own server, and a remote tab with no local project on the remote one', async () => {
    const asked: string[] = [];
    const api = (apiPath: string) => ({
      orchestrationTargetLines: (checkout: string) => {
        asked.push(`${apiPath} ${checkout}`);
        return Promise.resolve(lines('v1'));
      },
      orchestrationRemoteTargetLines: () => Promise.reject(new Error('not asked')),
    });
    const own = targetLinesHalvesFor(project('api'), [project('api')], api);
    expect(own.map((half) => [half.half, half.live])).toEqual([
      ['here', { apiPath: '/api/api', topic: ORCHESTRATION_TARGET_LINES_TOPIC }],
    ]);
    await defined(own[0]).read(undefined, new AbortController().signal);
    const alone = targetLinesHalvesFor(remote, [remote], api);
    expect(alone.map((half) => [half.half, half.live])).toEqual([['there', undefined]]);
    await defined(alone[0]).read(undefined, new AbortController().signal);
    expect(asked).toEqual(['/api/api api', `/api/remote ${remote.id}`]);
    // With a local project open, this machine's half follows that project's channel under the remote topic.
    const both = targetLinesHalvesFor(remote, [remote, project('owner')], api);
    expect(both.map((half) => [half.half, half.live])).toEqual([
      ['here', { apiPath: '/api/owner', topic: `orchestration_remote_target_lines:${binding}:api-0123456789ab` }],
      ['there', undefined],
    ]);
  });

  it('shows both halves on the remote tab’s tickets and follows each half’s changes', async () => {
    const fake = halves(
      [answer('h1', 'mine')],
      [answer('t1', 'pushed', [other]), answer('t2', 'pushed', [{ ...other, goal_slug: 'OTHER-2' }])],
    );
    const { shown, controller } = follow(fake);
    await settle();
    await settle();
    expect(controller.lineFor(remote.id, ticket)?.goal).toBe(waiting.goal_slug);
    expect(
      controller.lineFor(remote.id, { connection_id: other.target.connection_id, native_id: 'other-ticket' })?.goal,
    ).toBe('OTHER-2');
    expect(fake.asked.slice(-2)).toEqual(['there t1', 'there t2']);
    // Leaving the ticket views ends both open waits.
    shown.value = undefined;
    await settle();
    expect(fake.aborted.sort()).toEqual(['here h1', 'there t2']);
    controller.dispose();
  });

  it('pushes this machine’s half on its tickets channel while the remote half long polls (HS2-PYP3P1)', async () => {
    const topic = `orchestration_remote_target_lines:${binding}:api-0123456789ab`;
    const fake = halves([answer('h1', 'mine')], [answer('t1', 'pushed', [other])]);
    const host = ticketsChannel(topic);
    const asked: string[] = [];
    const { shown, controller } = follow(fake, (apiPath) => {
      asked.push(apiPath);
      return apiPath === '/api/owner' ? host.fake : undefined;
    });
    await settle();
    await settle();
    expect(asked).toEqual(['/api/owner']);
    host.offer(true);
    host.latest({ state: 'ready', lines: answer('h2', 'mine', [{ ...waiting, goal_slug: 'MINE-2' }]) });
    expect(controller.lineFor(remote.id, ticket)?.goal).toBe('MINE-2');
    // Only the remote server's half holds a request; this machine's half never long polls.
    expect(fake.asked).toEqual(['here -', 'there -', 'there t1']);
    shown.value = undefined;
    expect(host.unsubscribe).toHaveBeenCalledTimes(1);
    controller.dispose();
  });
});

describe('a local project’s lines on its tickets channel (HS2-PYP3P1)', () => {
  it('follows the advertised topic instead of the long poll, and falls back when it is not offered', async () => {
    const fake = server([lines('v1')]);
    const host = ticketsChannel(ORCHESTRATION_TARGET_LINES_TOPIC);
    const shown = signal<Project | undefined>(project('api'));
    const controller = createOrchestrationTargetLines({
      shown,
      halves: local(fake),
      channel: (apiPath) => (apiPath === '/api/api' ? host.fake : undefined),
      afterPaint: now,
    });
    await settle();
    host.offer(true);
    host.latest({ state: 'ready', lines: lines('v1') });
    host.latest({ state: 'ready', lines: lines('v2', true, 'waits_for_decision') });
    expect(controller.lineFor('api', ticket)?.state).toContain('decision');
    host.latest({ state: 'ready', lines: { version: 'v3', orchestrated: false, lines: [] } });
    expect(controller.lineFor('api', ticket)).toBeUndefined();
    host.latest({ state: 'ready', lines: lines('v4') });
    expect(controller.lineFor('api', ticket)?.state).toBe('Waits for permission');
    expect(fake.asked).toEqual([{ checkout: 'api', after: undefined }]);
    // A reconnect to a host that no longer offers the topic resumes the long poll from the last version.
    host.offer(false);
    expect(fake.asked.at(-1)).toEqual({ checkout: 'api', after: 'v4' });
    controller.dispose();
    expect(host.unsubscribe).toHaveBeenCalledTimes(1);
    expect(fake.open.every((abort) => abort.aborted)).toBe(true);
  });

  it('subscribes nothing for a project nothing orchestrates', async () => {
    const fake = server([lines('v0', false)]);
    const channel = vi.fn();
    const controller = createOrchestrationTargetLines({
      shown: signal<Project | undefined>(project('api')),
      halves: local(fake),
      channel,
      afterPaint: now,
    });
    await settle();
    expect(channel).not.toHaveBeenCalled();
    controller.dispose();
  });
});

describe('the machine a remote server’s line runs on (HS2-CW8EY3)', () => {
  const binding = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const remote = {
    id: `remote:${binding}:api-0123456789ab`,
    name: 'build-box · API',
    apiPath: '/api/remote',
    remoteHost: 'build-box',
  } as Project;
  const at = (location: 'local' | 'remote' | 'unbound', machine?: string) => ({
    ...waiting,
    location,
    ...(machine ? { machine_label: machine } : { machine_label: undefined }),
  });
  const answer = (version: string, items: (typeof waiting)[]): OrchestrationTargetLines => ({
    version,
    orchestrated: true,
    lines: items.map((item) => ({ owner_checkout_id: 'atlas', owner_label: 'Atlas', proposed: false, item })),
  });

  it('reads the remote server’s own machine as the remote host and keeps every other placement', () => {
    const relabelled = fromRemoteServer(
      answer('t1', [at('local'), at('remote', 'third-box'), at('unbound')]),
      'build-box',
    );
    expect(relabelled.version).toBe('t1');
    expect(relabelled.lines.map((line) => [line.item.location, line.item.machine_label])).toEqual([
      ['remote', 'build-box'],
      ['remote', 'third-box'],
      ['unbound', undefined],
    ]);
    expect(machineLabel(defined(relabelled.lines[0]).item)).toBe('build-box');
    // A host the tab cannot name reads as a remote server, never as this machine.
    expect(machineLabel(defined(fromRemoteServer(answer('t1', [at('local')]), undefined).lines[0]).item)).toBe(
      'Remote server',
    );
  });

  it('names the host on the remote half only, with and without a local project open', async () => {
    const api = (apiPath: string) => ({
      orchestrationTargetLines: () => Promise.resolve(answer(`${apiPath}-t`, [at('local')])),
      orchestrationRemoteTargetLines: () =>
        Promise.resolve(answer('h', [{ ...at('remote', 'build-box'), target: { ...waiting.target, native_id: 'x' } }])),
    });
    const signal = new AbortController().signal;
    const read = async (open: Project[]) => {
      const answers = await Promise.all(
        targetLinesHalvesFor(remote, open, api).map(async (half) => ({
          half: half.half,
          value: await half.read(undefined, signal),
        })),
      );
      const value = (half: string) => answers.find((answer) => answer.half === half)?.value;
      return mergeTargetLines(value('here'), value('there'));
    };
    const merged = await read([remote, project('owner')]);
    expect(merged.lines.map((line) => [line.item.target.native_id, machineLabel(line.item)])).toEqual([
      ['x', 'build-box'],
      [waiting.target.native_id, 'build-box'],
    ]);
    const alone = await read([remote]);
    expect(machineLabel(defined(alone.lines[0]).item)).toBe('build-box');
    // A local project's own lines stay this machine's.
    const own = await defined(targetLinesHalvesFor(project('api'), [project('api')], api)[0]).read(undefined, signal);
    expect(machineLabel(defined(own.lines[0]).item)).toBe('This machine');
  });

  it('names the host as the tab does: the live host name, else the reviewed origin’s host', () => {
    expect(remoteHostLabel(' build-box ', 'https://10.0.0.5:4175')).toBe('build-box');
    expect(remoteHostLabel(null, 'https://10.0.0.5:4175')).toBe('10.0.0.5');
    expect(remoteHostLabel('', 'not a url')).toBe('not a url');
    expect(remoteProjectTabName('build-box', 'https://10.0.0.5:4175', 'API')).toBe('build-box · API');
  });
});
