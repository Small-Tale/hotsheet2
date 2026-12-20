import { effect, signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { beginConversationTurn, type ConversationState, EMPTY_CONVERSATION } from '../ai-conversation';
import {
  ApiHttpError,
  type ChangeEvent,
  type CheckoutTicketQuery,
  type PollResponse,
  type TicketRow,
  TurnStreamReplayGuard,
} from '../api';
import { ticketReadCursors } from '../change-read-gap';
import { checkoutTicketCountsFixture } from '../checkout-ticket-counts-fixture';
import type { ProjectCloseDialogState } from '../components/project-close-dialog';
import type { ProjectRestoreFailure } from '../components/project-restore-error';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import { HOST_LATEST_TOPICS } from '../host-channel-changes';
import type { InlineSearchToken } from '../inline-search';
import type { Project } from '../interactions/types';
import { createLiveStateStore } from '../live-state';
import { LocalTicketChangeAcknowledgements } from '../local-ticket-changes';
import { PROJECT_SESSION_LOST_MESSAGE } from '../project-session-recovery';
import { RealtimeChannel, type RealtimeSocket } from '../realtime-channel';
import { createRefreshBarrier } from '../refresh-barrier';
import { createRemoteHostHealth } from '../remote-host-health';
import { createRemoteLiveStates } from '../remote-live-states';
import { remoteProjectId } from '../remote-projects/identity';
import { defined } from '../test-defined';
import { replaceTicketSearch } from '../ticket-search-model';
import type { TicketView } from '../ticket-views';
import { demoHostHealth } from '../ux-demo/live-section-fixtures';
import {
  CHANGE_STREAM_WORKER_READY_TIMEOUT_SETTING,
  changeStreamWorkerReadyTimeoutMs,
  createProjectChangeStreamsController,
} from './project-change-streams';
import { createProjectCloseController } from './project-close';
import { createWorkspaceSearchController, type SidebarSearchCounts } from './workspace-search';

const streams = vi.hoisted(() => ({
  started: [] as string[],
  stopped: [] as string[],
  onEvents: new Map<string, (response: unknown) => Promise<void>>(),
  onResync: new Map<string, (reason: 'initial' | 'reconnect' | 'overflow', cursor?: number) => Promise<void>>(),
  refresh: new Map<string, () => Promise<void>>(),
  onError: new Map<string, (reason: unknown) => void>(),
  filterEvents: new Map<string, (response: PollResponse) => PollResponse>(),
}));
vi.mock('../project-change-poll', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../project-change-poll')>()),
  startProjectChangeStream: (options: {
    client: { origin?: string };
    onEvents: (response: unknown) => Promise<void>;
    onResync: (reason: 'initial' | 'reconnect' | 'overflow', cursor?: number) => Promise<void>;
    refresh: () => Promise<void>;
    onError?: (reason: unknown) => void;
    filterEvents?: (response: PollResponse) => PollResponse;
  }) => {
    const id = (options.client as unknown as { origin: string }).origin;
    streams.started.push(id);
    streams.onEvents.set(id, options.onEvents);
    streams.onResync.set(id, options.onResync);
    streams.refresh.set(id, options.refresh);
    if (options.onError) streams.onError.set(id, options.onError);
    if (options.filterEvents) streams.filterEvents.set(id, options.filterEvents);
    return () => streams.stopped.push(id);
  },
}));

const project = (id: string): Project => ({
  id,
  name: id,
  root: `/work/${id}`,
  apiPath: `/api/${id}`,
  stores: [],
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
});

beforeEach(() => {
  vi.useFakeTimers();
  streams.started.length = 0;
  streams.stopped.length = 0;
  streams.onEvents.clear();
  streams.onResync.clear();
  streams.refresh.clear();
  vi.stubGlobal('window', { setTimeout, clearTimeout });
  vi.stubGlobal('requestAnimationFrame', (callback: () => void) => setTimeout(callback, 0));
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('runtime-split feature owners (HS2-3JGWTV)', () => {
  it('project close: walks the confirmation queue, skips vanished projects, and cancels cleanly', async () => {
    const projects = signal([project('a'), project('b'), project('c')]),
      projectCloseDialog = signal<ProjectCloseDialogState | undefined>(undefined),
      closeProjectIds = vi.fn((ids: readonly string[]) => {
        projects.value = projects.value.filter((item) => !ids.includes(item.id));
      }),
      owner = createProjectCloseController({
        projects,
        projectRestoreFailures: signal<ProjectRestoreFailure[]>([]),
        projectCloseDialog,
        terminalGroups: signal<TerminalDashboardGroup[]>([
          {
            projectId: 'a',
            projectName: 'a',
            sessions: [
              { id: 't1', alive: true, title: 'shell' },
              { id: 't2', alive: false },
            ],
          } as unknown as TerminalDashboardGroup,
        ]),
        terminalDrawerChatsByProject: signal({}),
        driveConnectionsByProject: signal({}),
        conversationStates: signal({}),
        aiToolLabel: (tool) => tool,
        closeProjectIds,
      });
    owner.requestProjectClose(['a', 'a', 'missing', 'c']);
    expect(projectCloseDialog.value).toMatchObject({ projectId: 'a', resources: [{ kind: 'terminal', id: 't1' }] });
    owner.confirmProjectClose();
    expect(closeProjectIds).toHaveBeenCalledWith(['a']);
    expect(projectCloseDialog.value).toBeUndefined();
    await Promise.resolve();
    expect(projectCloseDialog.value).toMatchObject({ projectId: 'c', resources: [] });
    owner.cancelProjectClose();
    expect(projectCloseDialog.value).toBeUndefined();
    // A cancelled queue does not resurface on the next microtask.
    await Promise.resolve();
    expect(projectCloseDialog.value).toBeUndefined();
    expect(closeProjectIds).toHaveBeenCalledTimes(1);
  });

  it('change streams: starts one stream per open project and stops closed ones (empty-then-refill)', () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
      });
    owner.syncProjectChangeStreams();
    owner.syncProjectChangeStreams();
    expect(streams.started).toEqual(['/api/a', '/api/b']);
    projects.value = [];
    owner.syncProjectChangeStreams();
    expect(streams.stopped).toEqual(['/api/a', '/api/b']);
    projects.value = [project('b')];
    owner.syncProjectChangeStreams();
    expect(streams.started).toEqual(['/api/a', '/api/b', '/api/b']);
  });

  it('HS2-WHW46N routes checkout-qualified advisory invalidations and resyncs without polling', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      refreshAdvisoryClaim = vi.fn().mockResolvedValue(undefined);
    const owner = createProjectChangeStreamsController({
      projects,
      project: () => projects.value[0],
      shellMode: signal('project'),
      statsProjectId: signal(undefined),
      localTicketMutationBarrier: createRefreshBarrier(),
      localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
      projectTabRefresh: { request: noop },
      turnStreamEvents: () => [],
      conversationPersistence: { flush: vi.fn() } as never,
      updateConversation: vi.fn(),
      deliverConversationActivity: vi.fn(),
      refreshDriveConnections: noop,
      refreshPermissions: noop,
      refreshAdvisoryClaim,
      serverResolvedPermission: vi.fn(),
      permissionRulesChanged: vi.fn(),
      applyTerminalRenamed: vi.fn(),
      refreshTerminalDashboard: noop,
      refreshProviderOutbox: noop,
      refreshCommands: noop,
      refreshCustomViews: noop,
      refreshRepositoryStatus: noop,
      loadConfidenceReport: noop,
      loadRepositorySize: noop,
    });
    owner.syncProjectChangeStreams();
    const event = { cursor: 7, kind: 'advisory_claim_changed', store: 'a', id: 'jira', slug: 'ENG-1' };
    await streams.onEvents.get('/api/a')!({ cursor: 7, overflow: false, events: [event, event] });
    await streams.onEvents.get('/api/b')!({ cursor: 7, overflow: false, events: [event] });
    expect(
      refreshAdvisoryClaim.mock.calls.map(([project, connection, nativeId]) => [project.id, connection, nativeId]),
    ).toEqual([['a', 'jira', 'ENG-1']]);
    await streams.onResync.get('/api/a')!('reconnect');
    expect(refreshAdvisoryClaim.mock.calls.at(-1)?.[0].id).toBe('a');
    expect(refreshAdvisoryClaim.mock.calls.at(-1)?.slice(1)).toEqual([]);
    owner.dispose();
  });

  it('change streams: burst refreshes are bounded per project while other events keep flowing', async () => {
    const projects = signal([project('a'), project('b')]);
    const noop = vi.fn(async () => undefined);
    const refreshed: string[] = [];
    const refreshTab = vi.fn(async (target: Project) => {
      refreshed.push(target.id);
    });
    const owner = createProjectChangeStreamsController({
      projects,
      project: () => projects.value[0],
      shellMode: signal('project'),
      statsProjectId: signal(undefined),
      localTicketMutationBarrier: createRefreshBarrier(),
      localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
      projectTabRefresh: { request: refreshTab },
      turnStreamEvents: () => [],
      conversationPersistence: { flush: vi.fn() } as never,
      updateConversation: vi.fn(),
      deliverConversationActivity: vi.fn(),
      refreshDriveConnections: noop,
      refreshPermissions: noop,
      serverResolvedPermission: vi.fn(),
      permissionRulesChanged: vi.fn(),
      applyTerminalRenamed: vi.fn(),
      refreshTerminalDashboard: noop,
      refreshProviderOutbox: noop,
      refreshCommands: noop,
      refreshCustomViews: noop,
      refreshRepositoryStatus: noop,
      loadConfidenceReport: noop,
      loadRepositorySize: noop,
    });
    owner.syncProjectChangeStreams();
    for (let index = 0; index < 20; index += 1) {
      await streams.refresh.get('/api/a')!();
      await streams.refresh.get('/api/b')!();
    }
    expect(refreshTab).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(180);
    expect(refreshed.sort()).toEqual(['a', 'b']);
    projects.value = [project('a')];
    owner.syncProjectChangeStreams();
    await streams.refresh.get('/api/b')!();
    owner.dispose();
    await vi.advanceTimersByTimeAsync(1000);
    expect(refreshTab).toHaveBeenCalledTimes(2);
  });

  it('change streams: a development build reads the worker ready timeout setting, production ignores it (HS2-5598QK)', () => {
    const store = new Map<string, string>();
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => store.get(key) ?? null,
    });
    expect(changeStreamWorkerReadyTimeoutMs(true)).toBeUndefined();
    store.set(CHANGE_STREAM_WORKER_READY_TIMEOUT_SETTING, '30000');
    expect(changeStreamWorkerReadyTimeoutMs(true)).toBe(30_000);
    expect(changeStreamWorkerReadyTimeoutMs(false)).toBeUndefined();
    for (const invalid of ['0', '-5', '1.5', 'soon', '']) {
      store.set(CHANGE_STREAM_WORKER_READY_TIMEOUT_SETTING, invalid);
      expect(changeStreamWorkerReadyTimeoutMs(true), invalid).toBeUndefined();
    }
    vi.stubGlobal('localStorage', {
      getItem: () => {
        throw new Error('storage blocked');
      },
    });
    expect(changeStreamWorkerReadyTimeoutMs(true)).toBeUndefined();
  });

  it('change streams: permission events and resyncs refresh only their own project', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      refreshPermissions = vi.fn(async () => undefined),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get('/api/b')!('reconnect');
    await streams.onEvents.get('/api/b')!({
      events: [
        { kind: 'permission_asked', id: '1' },
        { kind: 'permission_resolved', id: '2' },
      ],
    });
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'permission_asked', id: '3' }] });
    expect(refreshPermissions.mock.calls).toEqual([['a'], ['b'], ['b'], ['a']]);
    owner.dispose();
  });

  it('change streams: a ticket read stamped before the first handshake replays only its gap, never re-reads idle (HS2-SQKJYG)', async () => {
    const projects = signal([project('a'), project('b'), project('c')]),
      noop = vi.fn(async () => undefined),
      refreshed: string[] = [],
      barrier = createRefreshBarrier(),
      acknowledgements = new LocalTicketChangeAcknowledgements(),
      polls: string[] = [],
      log: Record<string, unknown[]> = {
        '/api/a': [{ cursor: 4, kind: 'updated', store: 's', id: 'A2', slug: 'A2' }],
        '/api/c': [{ cursor: 9, kind: 'created', store: 's', id: 'C2', slug: 'C2' }],
      };
    vi.stubGlobal(
      'fetch',
      vi.fn(async (input: string) => {
        polls.push(input);
        const base = input.slice(0, input.indexOf('/ws/poll'));
        return new Response(JSON.stringify({ cursor: 10, events: log[base] ?? [], overflow: false }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }),
    );
    // `a` and `c` loaded their tickets before their streams started; `b` is a cold tab.
    ticketReadCursors.note('/api/a', 3);
    ticketReadCursors.note('/api/c', 8);
    const owner = createProjectChangeStreamsController({
      projects,
      project: () => projects.value[0],
      shellMode: signal('project'),
      statsProjectId: signal(undefined),
      localTicketMutationBarrier: barrier,
      localTicketChangeAcknowledgements: acknowledgements,
      projectTabRefresh: {
        request: vi.fn(async (target: Project) => {
          refreshed.push(target.id);
        }),
      },
      turnStreamEvents: () => [],
      conversationPersistence: { flush: vi.fn() } as never,
      updateConversation: vi.fn(),
      deliverConversationActivity: vi.fn(),
      refreshDriveConnections: noop,
      refreshPermissions: noop,
      serverResolvedPermission: vi.fn(),
      permissionRulesChanged: vi.fn(),
      applyTerminalRenamed: vi.fn(),
      refreshTerminalDashboard: noop,
      refreshProviderOutbox: noop,
      refreshCommands: noop,
      refreshCustomViews: noop,
      refreshRepositoryStatus: noop,
      loadConfidenceReport: noop,
      loadRepositorySize: noop,
    });
    owner.syncProjectChangeStreams();
    // `c`'s gap holds only this client's own acknowledged create: it never reconciles.
    acknowledgements.acknowledge('c', { store: 's', id: 'C2', kind: 'created' });
    // A local mutation in flight holds `a`'s reconcile until it settles, like any stream refresh.
    const release = barrier.begin();
    await streams.onResync.get('/api/a')!('initial', 5);
    await streams.onResync.get('/api/b')!('initial', 5);
    await streams.onResync.get('/api/c')!('initial', 9);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(polls.map((url) => url.replace(/&client=.*/u, ''))).toEqual([
      '/api/a/ws/poll?timeout_ms=0&since=3',
      '/api/c/ws/poll?timeout_ms=0&since=8',
    ]);
    expect(refreshed).toEqual([]);
    release();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(refreshed).toEqual(['a']);
    // Idle and later reads at or after the handshake: no replay and no read, ever.
    ticketReadCursors.note('/api/a', 5);
    ticketReadCursors.note('/api/b', 7);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(polls).toHaveLength(2);
    expect(refreshed).toEqual(['a']);
    // A reconnect reconciles through the transport's forced delivery, not a replay.
    await streams.onResync.get('/api/b')!('reconnect', 20);
    ticketReadCursors.note('/api/b', 6);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(polls).toHaveLength(2);
    owner.dispose();
  });

  it('change streams: live_state events apply, each resync reads live state once, idle time reads nothing (HS2-JTTQMY)', async () => {
    const snapshot = (revision: number, state: string) => ({
      store: 's1',
      root: '/work/a.hs2',
      name: 'a',
      checkouts: ['a'],
      epoch_ms: 1,
      revision,
      state,
      activity: {
        word: state === 'waiting_on_you' ? 'active' : state,
        active_since_ms: 1,
        stopped_at_ms: null,
        last_progress_ms: 1,
        idle_deadline_ms: null,
        stalled: [],
        halted: [],
        causes: [],
      },
      claims: [],
      workers: { live: 0, expected: 0 },
      waiting: { count: 0, tickets: [] },
      rates: {
        tokens: { window_minutes: 5, minutes: [], peak_per_minute: 0 },
        tickets_updated: { window_minutes: 60, at_ms: [], peak_per_hour: 0 },
      },
    });
    const reads: string[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (url: string) => {
        reads.push(url);
        return new Response(JSON.stringify({ epoch_ms: 1, stores: [snapshot(2, 'active')] }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        });
      }),
    );
    const projects = signal([project('a')]),
      noop = vi.fn(async () => undefined),
      liveStates = createLiveStateStore(),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        liveStates,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    expect(reads.filter((url) => url.endsWith('/live-state'))).toEqual(['/api/a/live-state']);
    expect(liveStates.forProject('a')[0]?.revision).toBe(2);
    await streams.onEvents.get('/api/a')!({
      cursor: 9,
      overflow: false,
      events: [{ kind: 'live_state', store: 's1', id: 's1', slug: '', live: snapshot(3, 'stalled') }],
    });
    expect(liveStates.states.value.get('s1')?.state).toBe('stalled');
    // An hour without events: no live-state read at all.
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(reads.filter((url) => url.endsWith('/live-state'))).toHaveLength(1);
    // A reconnect reads once more; its older snapshot does not undo the pushed one.
    await streams.onResync.get('/api/a')!('reconnect');
    expect(reads.filter((url) => url.endsWith('/live-state'))).toHaveLength(2);
    expect(liveStates.states.value.get('s1')).toMatchObject({ revision: 3, state: 'stalled' });
    owner.dispose();
  });

  it('change streams: a remote project feeds its own live store, never the local one (HS2-4R99XY)', async () => {
    const snapshot = (store: string, checkout: string, state: string) => ({
      store,
      root: `/work/${store}.hs2`,
      name: store,
      checkouts: [checkout],
      epoch_ms: 1,
      revision: 1,
      state,
      activity: {
        word: state,
        active_since_ms: 1,
        stopped_at_ms: null,
        last_progress_ms: 1,
        idle_deadline_ms: null,
        stalled: [],
        halted: [],
        causes: [],
      },
      claims: [],
      workers: { live: 0, expected: 0 },
      waiting: { count: 0, tickets: [] },
      rates: {
        tokens: { window_minutes: 5, minutes: [], peak_per_minute: 0 },
        tickets_updated: { window_minutes: 60, at_ms: [], peak_per_hour: 0 },
      },
    });
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'far-ab12cd'),
      reads: string[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (url: string) => {
        reads.push(url);
        // The remote server hosts a store with the same id as the local one.
        const stores = url.includes('remote:')
          ? [snapshot('s1', 'far-ab12cd', 'halted')]
          : [snapshot('s1', 'a', 'active')];
        return new Response(JSON.stringify({ epoch_ms: 1, stores }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        });
      }),
    );
    const projects = signal([project('a'), project(remoteId)]),
      noop = vi.fn(async () => undefined),
      liveStates = createLiveStateStore(),
      remoteLiveStates = createRemoteLiveStates(),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        liveStates,
        remoteLiveStates,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get(`/api/${remoteId}`)!('initial');
    // Each server's snapshot lands in its own store, so the shared store id never overwrites.
    expect(liveStates.forProject('a').map((state) => state.state)).toEqual(['active']);
    expect(liveStates.states.value.size).toBe(1);
    expect(remoteLiveStates.forProject(remoteId).map((state) => state.state)).toEqual(['halted']);
    await streams.onEvents.get(`/api/${remoteId}`)!({
      cursor: 4,
      overflow: false,
      events: [
        {
          kind: 'live_state',
          store: 's1',
          id: 's1',
          slug: '',
          live: { ...snapshot('s1', 'far-ab12cd', 'stalled'), revision: 2 },
        },
      ],
    });
    expect(remoteLiveStates.forProject(remoteId).map((state) => state.state)).toEqual(['stalled']);
    expect(liveStates.forProject('a').map((state) => state.state)).toEqual(['active']);
    // Closing the remote tab forgets its snapshots; the local project is untouched.
    projects.value = [project('a')];
    owner.syncProjectChangeStreams();
    expect(remoteLiveStates.forProject(remoteId)).toEqual([]);
    expect(liveStates.forProject('a')).toHaveLength(1);
    owner.dispose();
  });

  it('change streams: a remote project reads its own server host health, never the local resource (HS2-K4DY5G)', async () => {
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'far-ab12cd'),
      reads: string[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (url: string) => {
        reads.push(url);
        const body = url.endsWith('/host-health')
          ? { ...demoHostHealth('battery'), host: { name: 'far-host', os: 'linux', arch: 'x86_64' } }
          : { epoch_ms: 1, stores: [] };
        return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
      }),
    );
    const projects = signal([project('a'), project(remoteId)]),
      noop = vi.fn(async () => undefined),
      hostHealth = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      remoteHostHealth = createRemoteHostHealth(),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        hostHealth,
        remoteHostHealth,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get(`/api/${remoteId}`)!('initial');
    // The remote tab's resync read its own server's health and left the local resource alone.
    expect(reads.filter((url) => url.endsWith('/host-health'))).toEqual([`/api/${remoteId}/host-health`]);
    expect(remoteHostHealth.snapshot(remoteId)?.host.name).toBe('far-host');
    expect(hostHealth.resync).not.toHaveBeenCalled();
    // A remote host_health event reads the remote again and never the local resource.
    const events = [{ kind: 'host_health', store: '', id: 'h', slug: '', cursor: 1 }];
    await streams.onEvents.get(`/api/${remoteId}`)!({ cursor: 1, overflow: false, events });
    await vi.advanceTimersByTimeAsync(0);
    expect(reads.filter((url) => url.endsWith('/host-health'))).toHaveLength(2);
    expect(hostHealth.applyEvents).not.toHaveBeenCalled();
    // The local project's stream still feeds the local resource.
    await streams.onResync.get('/api/a')!('initial');
    await streams.onEvents.get('/api/a')!({ cursor: 2, overflow: false, events });
    expect(hostHealth.resync).toHaveBeenCalledTimes(1);
    expect(hostHealth.applyEvents).toHaveBeenCalledWith(events);
    // Closing the remote tab drops its resource.
    projects.value = [project('a')];
    owner.syncProjectChangeStreams();
    expect(remoteHostHealth.snapshot(remoteId)).toBeUndefined();
    owner.dispose();
  });

  it('change streams: host_health events and resyncs feed the host health resource, idle time reads nothing (HS2-NS0AYR)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      hostHealth = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        hostHealth,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get('/api/b')!('reconnect');
    expect(hostHealth.resync).toHaveBeenCalledTimes(2);
    const events = [
      { cursor: 4, store: '', kind: 'host_health', id: 'disk', slug: 'warning', message: 'low_free_space' },
    ];
    await streams.onEvents.get('/api/a')!({ cursor: 4, overflow: false, events });
    expect(hostHealth.applyEvents).toHaveBeenCalledWith(events);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(hostHealth.resync).toHaveBeenCalledTimes(2);
    expect(hostHealth.applyEvents).toHaveBeenCalledTimes(1);
    owner.dispose();
  });

  it('change streams: standby_settings events and resyncs feed the standby settings, idle time reads nothing (HS2-A5BTTK)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      standbySettings = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        standbySettings,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get('/api/b')!('reconnect');
    expect(standbySettings.resync).toHaveBeenCalledTimes(2);
    const events = [{ cursor: 4, store: '', kind: 'standby_settings', id: '', slug: '' }];
    await streams.onEvents.get('/api/a')!({ cursor: 4, overflow: false, events });
    expect(standbySettings.applyEvents).toHaveBeenCalledWith(events);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(standbySettings.resync).toHaveBeenCalledTimes(2);
    expect(standbySettings.applyEvents).toHaveBeenCalledTimes(1);
    owner.dispose();
  });

  it('change streams: browser_grants events and every resync re-check this page grants, idle time reads nothing (HS2-A3TDNH)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      browserGrants = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        browserGrants,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get('/api/b')!('reconnect');
    // A reconnect after an outage, or an overflow, may have missed a grants event: it re-reads too.
    await streams.onResync.get('/api/a')!('overflow');
    expect(browserGrants.resync).toHaveBeenCalledTimes(3);
    const events = [{ cursor: 4, store: '', kind: 'browser_grants', id: '', slug: '' }];
    await streams.onEvents.get('/api/a')!({ cursor: 4, overflow: false, events });
    expect(browserGrants.applyEvents).toHaveBeenCalledWith(events);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(browserGrants.resync).toHaveBeenCalledTimes(3);
    expect(browserGrants.applyEvents).toHaveBeenCalledTimes(1);
    // HS2-HFEZ96: a session that expires while open sends no event. A live stream that drops re-reads
    // this page's session once; retries that keep failing read nothing more until it is live again.
    streams.onError.get('/api/a')!(new Error('401'));
    streams.onError.get('/api/a')!(new Error('401'));
    expect(browserGrants.resync).toHaveBeenCalledTimes(4);
    await streams.onResync.get('/api/a')!('reconnect');
    expect(browserGrants.resync).toHaveBeenCalledTimes(5);
    streams.onError.get('/api/a')!(new Error('offline'));
    expect(browserGrants.resync).toHaveBeenCalledTimes(6);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(browserGrants.resync).toHaveBeenCalledTimes(6);
    owner.dispose();
  });

  it('change streams: a stream that fails before its first handshake re-reads this page session once (HS2-F7FARH)', async () => {
    const projects = signal([project('a')]),
      noop = vi.fn(async () => undefined),
      browserGrants = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        browserGrants,
      });
    owner.syncProjectChangeStreams();
    // The host revoked this browser between opening the project and the stream's first request: every
    // attempt answers 401 and no grants event can reach the page. The first failure re-reads once.
    streams.onError.get('/api/a')!(new Error('Change multiplex failed with 401.'));
    expect(browserGrants.resync).toHaveBeenCalledTimes(1);
    // Backed-off retries in the same failing streak read nothing more, even over an hour.
    streams.onError.get('/api/a')!(new Error('Change multiplex failed with 401.'));
    streams.onError.get('/api/a')!(new Error('offline'));
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(browserGrants.resync).toHaveBeenCalledTimes(1);
    // Continuity returns (its handshake re-reads), then a later streak re-reads once more.
    await streams.onResync.get('/api/a')!('initial');
    expect(browserGrants.resync).toHaveBeenCalledTimes(2);
    streams.onError.get('/api/a')!(new Error('offline'));
    streams.onError.get('/api/a')!(new Error('offline'));
    expect(browserGrants.resync).toHaveBeenCalledTimes(3);
    // Events alone also end a streak: the next failure re-reads once.
    await streams.onEvents.get('/api/a')!({ cursor: 2, overflow: false, events: [] });
    streams.onError.get('/api/a')!(new Error('offline'));
    expect(browserGrants.resync).toHaveBeenCalledTimes(4);
    owner.dispose();
  });

  it('change streams: a remote tab re-reads its server session on grants events, later resyncs and a drop, never idle (HS2-X8E1M2)', async () => {
    const remote = { ...project('remote'), id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:launch' };
    const projects = signal([project('a'), remote]),
      noop = vi.fn(async () => undefined),
      remoteSessionChanged = vi.fn(),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        remoteSessionChanged,
      });
    owner.syncProjectChangeStreams();
    const grants = [{ cursor: 4, store: '', kind: 'browser_grants', id: '', slug: '' }],
      other = [{ cursor: 5, store: 'x', kind: 'ticket_updated', id: 't', slug: 'HS2-1' }];
    // Opening already read the session: the first handshake reads nothing more.
    await streams.onResync.get('/api/remote')!('initial');
    await streams.onResync.get('/api/a')!('initial');
    expect(remoteSessionChanged).not.toHaveBeenCalled();
    // A grants event reaches only the remote tab's server; other events and local tabs read nothing.
    await streams.onEvents.get('/api/remote')!({ cursor: 5, overflow: false, events: [...other, ...grants] });
    await streams.onEvents.get('/api/remote')!({ cursor: 5, overflow: false, events: other });
    await streams.onEvents.get('/api/a')!({ cursor: 4, overflow: false, events: grants });
    expect(remoteSessionChanged.mock.calls).toEqual([[remote.id]]);
    // A drop after it was live reads once; retries that keep failing do not read again.
    streams.onError.get('/api/remote')!(new Error('401'));
    streams.onError.get('/api/remote')!(new Error('401'));
    streams.onError.get('/api/remote')!(new Error('401'));
    expect(remoteSessionChanged).toHaveBeenCalledTimes(2);
    // The reconnect resync may have missed an event: it reads again, and a later drop reads once more.
    await streams.onResync.get('/api/remote')!('reconnect');
    expect(remoteSessionChanged).toHaveBeenCalledTimes(3);
    streams.onError.get('/api/remote')!(new Error('offline'));
    expect(remoteSessionChanged).toHaveBeenCalledTimes(4);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(remoteSessionChanged).toHaveBeenCalledTimes(4);
    owner.dispose();
  });

  it('change streams: a stream that finds no host session asks to reopen only that project, local or remote (HS2-6DPA11, HS2-NEABX6)', () => {
    const remote = { ...project('remote'), id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:launch' };
    const projects = signal([project('a'), project('b'), remote]),
      noop = vi.fn(async () => undefined),
      projectSessionLost = vi.fn(),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        remoteSessionChanged: vi.fn(),
        projectSessionLost,
      });
    owner.syncProjectChangeStreams();
    // The host is down: connection failures are ordinary outages.
    streams.onError.get('/api/a')!(new TypeError('Failed to fetch'));
    streams.onError.get('/api/a')!(new Error('Change poll failed with 502.'));
    expect(projectSessionLost).not.toHaveBeenCalled();
    // The host is back without the session: each such failure asks, for its own project only.
    streams.onError.get('/api/a')!(new Error(PROJECT_SESSION_LOST_MESSAGE));
    streams.onError.get('/api/a')!(new ApiHttpError(PROJECT_SESSION_LOST_MESSAGE, 404));
    expect(projectSessionLost.mock.calls).toEqual([[projects.value[0]], [projects.value[0]]]);
    // A remote-binding tab's session lives in the same host registry, so it asks too (HS2-NEABX6);
    // an outage of its peer is still an ordinary failure.
    streams.onError.get('/api/remote')!(new Error('Change poll failed with 503.'));
    expect(projectSessionLost).toHaveBeenCalledTimes(2);
    streams.onError.get('/api/remote')!(new Error(PROJECT_SESSION_LOST_MESSAGE));
    expect(projectSessionLost).toHaveBeenCalledTimes(3);
    expect(projectSessionLost).toHaveBeenLastCalledWith(remote);
    owner.dispose();
  });

  it('change streams: pairing_requests events and every resync re-read the waiting requests, idle time reads nothing (HS2-BZHMEV)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      pairingRequests = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('stats'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        pairingRequests,
      });
    owner.syncProjectChangeStreams();
    await streams.onResync.get('/api/a')!('initial');
    await streams.onResync.get('/api/b')!('reconnect');
    // An overflow may have dropped a pairing event: it re-reads too.
    await streams.onResync.get('/api/a')!('overflow');
    expect(pairingRequests.resync).toHaveBeenCalledTimes(3);
    const events = [{ cursor: 8, store: '', kind: 'pairing_requests', id: '', slug: '' }];
    await streams.onEvents.get('/api/b')!({ cursor: 8, overflow: false, events });
    expect(pairingRequests.applyEvents).toHaveBeenCalledWith(events);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(pairingRequests.resync).toHaveBeenCalledTimes(3);
    expect(pairingRequests.applyEvents).toHaveBeenCalledTimes(1);
    owner.dispose();
  });

  it('change streams: report each stream health for standby freshness, not handler failures (HS2-EQVZTZ)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      health: [string, boolean | undefined][] = [],
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        // A resync whose own reads fail leaves the connection healthy.
        refreshPermissions: vi.fn(() => Promise.reject(new Error('permissions unavailable'))),
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        onStreamHealth: (id, live) => {
          health.push([id, live]);
        },
      });
    owner.syncProjectChangeStreams();
    await expect(streams.onResync.get('/api/a')!('initial')).resolves.toBeUndefined();
    streams.onError.get('/api/a')!(new Error('Project change WebSocket closed.'));
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'updated', id: 'x' }] });
    streams.onError.get('/api/b')!(new Error('offline'));
    projects.value = [project('a')];
    owner.syncProjectChangeStreams();
    expect(health).toEqual([
      ['a', true],
      ['a', false],
      ['a', true],
      ['b', false],
      ['b', undefined],
    ]);
    owner.dispose();
  });

  it('change streams: a repository_size event reloads only that project size report (HS2-KKFEY5)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      loadRepositorySize = vi.fn(async () => undefined),
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize,
        permissionRulesChanged: vi.fn(),
      });
    owner.syncProjectChangeStreams();
    await streams.onEvents.get('/api/a')!({
      events: [{ kind: 'repository_size', id: 'a', slug: 'warning', message: 'over the soft limit' }],
    });
    expect(loadRepositorySize).toHaveBeenCalledTimes(1);
    expect(loadRepositorySize).toHaveBeenCalledWith(projects.value[0]);
    // Another checkout's crossing, or an unrelated event, reloads nothing here.
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'repository_size', id: 'b' }] });
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'repository_changed', id: 'a' }] });
    expect(loadRepositorySize).toHaveBeenCalledTimes(1);
    owner.dispose();
  });

  it('change streams: a stamped turn event samples that project server clock and times the event by it (HS2-GA5ASE)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      observe = vi.fn(),
      updateConversation = vi.fn(),
      turn = {
        connection_id: 'chat-1',
        turn_id: 't1',
        at_ms: 1_800_000_180_000,
        event: { type: 'output', content: 'hi', truncated: false },
      },
      owner = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: (response) => (response.events as { turn?: unknown }[]).map((event) => event.turn),
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation,
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        serverClocks: { observe, now: () => 1_800_000_200_000, offset: () => 180_000 },
      });
    owner.syncProjectChangeStreams();
    await streams.onEvents.get('/api/b')!({ events: [{ kind: 'turn_event', id: '', turn }] });
    expect(observe).toHaveBeenCalledWith('b', 1_800_000_180_000);
    // An older server's unstamped event is timed at the project's server clock, not the device's.
    const unstamped = { connection_id: turn.connection_id, turn_id: turn.turn_id, event: turn.event };
    await streams.onEvents.get('/api/b')!({ events: [{ kind: 'turn_event', id: '', turn: unstamped }] });
    type Update = (state: { messages: never[] }) => { turnTiming?: { lastEventAt?: number } };
    const [stamped, fallback] = updateConversation.mock.calls.map((call): Update => call[1]);
    expect(stamped?.({ messages: [] }).turnTiming?.lastEventAt).toBe(1_800_000_180_000);
    expect(fallback?.({ messages: [] }).turnTiming?.lastEventAt).toBe(1_800_000_200_000);
    owner.dispose();
  });

  it('change streams: dispose stops every stream and pending repository refresh; restart builds a fresh owner (HS2-A9E7QB)', async () => {
    const projects = signal([project('a'), project('b')]),
      noop = vi.fn(async () => undefined),
      refreshRepositoryStatus = vi.fn(async () => undefined),
      permissionRulesChanged = vi.fn(),
      build = () =>
        createProjectChangeStreamsController({
          projects,
          project: () => projects.value[0],
          shellMode: signal('project'),
          statsProjectId: signal(undefined),
          localTicketMutationBarrier: createRefreshBarrier(),
          localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
          projectTabRefresh: { request: noop },
          turnStreamEvents: () => [],
          conversationPersistence: { flush: vi.fn() } as never,
          updateConversation: vi.fn(),
          deliverConversationActivity: vi.fn(),
          refreshDriveConnections: noop,
          refreshPermissions: noop,
          serverResolvedPermission: vi.fn(),
          permissionRulesChanged,
          applyTerminalRenamed: vi.fn(),
          refreshTerminalDashboard: noop,
          refreshProviderOutbox: noop,
          refreshCommands: noop,
          refreshCustomViews: noop,
          refreshRepositoryStatus,
          loadConfidenceReport: noop,
          loadRepositorySize: noop,
        });
    const owner = build();
    owner.syncProjectChangeStreams();
    // A repository change schedules the debounced refresh; disposing before it fires cancels it.
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'repository_changed', id: 'a' }] });
    owner.dispose();
    expect(streams.stopped).toEqual(['/api/a', '/api/b']);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(refreshRepositoryStatus).not.toHaveBeenCalled();
    // Repeated dispose, a late sync (startup restore), and a late stream event are all inert.
    owner.dispose();
    owner.syncProjectChangeStreams();
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'repository_changed', id: 'a' }] });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(streams.started).toEqual(['/api/a', '/api/b']);
    expect(streams.stopped).toEqual(['/api/a', '/api/b']);
    expect(refreshRepositoryStatus).not.toHaveBeenCalled();
    // Restart: a new runtime's owner opens fresh streams and schedules refreshes again.
    const restarted = build();
    restarted.syncProjectChangeStreams();
    expect(streams.started).toEqual(['/api/a', '/api/b', '/api/a', '/api/b']);
    await streams.onEvents.get('/api/a')!({ events: [{ kind: 'repository_changed', id: 'a' }] });
    await vi.advanceTimersByTimeAsync(200);
    expect(refreshRepositoryStatus).toHaveBeenCalledTimes(1);
    // A remembered answer added or revoked elsewhere marks only that project's rules stale (HS2-KYK1S7).
    await streams.onEvents.get('/api/b')!({ events: [{ kind: 'permission_rules_changed', id: '' }] });
    expect(permissionRulesChanged).toHaveBeenCalledExactlyOnceWith('b');
    restarted.dispose();
  });
  it('workspace search: debounces repeated edits into one search and clears when the query empties', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      tickets = signal<TicketRow[]>([]),
      refreshProject = vi.fn(async () => undefined),
      fetchMock = vi.fn<typeof fetch>(async () => Response.json({ items: [], next_cursor: null })),
      ticketPageQuery = signal<CheckoutTicketQuery>({}),
      ticketNextCursor = signal<string | undefined>(undefined),
      persist = vi.fn();
    vi.stubGlobal('fetch', fetchMock);
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView: signal<TicketView>('all'),
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery,
      ticketNextCursor,
      tickets,
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject,
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: persist,
    });
    expect(owner.workspaceSearchActive()).toBe(false);
    // Edits arrive through Kerf's search model; its effect projects them and schedules the search.
    replaceTicketSearch(owner.workspaceSearchModel, 'a');
    replaceTicketSearch(owner.workspaceSearchModel, 'ab');
    expect(searchQuery.value).toBe('ab');
    expect(owner.searchBarActive()).toBe(true);
    await vi.advanceTimersByTimeAsync(200);
    const searches = fetchMock.mock.calls.filter(([url]) => typeof url === 'string' && url.includes('/tickets'));
    expect(searches.length).toBeGreaterThanOrEqual(1);
    expect(searchMatchKeys.value).toEqual(new Set());
    expect(persist).toHaveBeenCalledTimes(2);
    // A search page left a continuation bound to the search query.
    ticketNextCursor.value = 'search-cursor';
    ticketPageQuery.value = { text: 'ab' };
    replaceTicketSearch(owner.workspaceSearchModel, '');
    await owner.refreshTicketSearch();
    expect(searchMatchKeys.value).toBeUndefined();
    // The search cursor leaves with its query, so Load more cannot send it with the base query (HS2-38MPMC).
    expect(ticketNextCursor.value).toBeUndefined();
    expect(ticketPageQuery.value).toEqual({});
    expect(refreshProject).toHaveBeenCalledWith({ showLoading: false });
  });
  it('HS2-XQ3FZW typed search text, first character included, reaches app state once at the typing pause', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      fetchMock = vi.fn<typeof fetch>(async () => Response.json({ items: [], next_cursor: null })),
      searches = () =>
        fetchMock.mock.calls.filter(
          (call): call is [string, RequestInit?] => typeof call[0] === 'string' && call[0].includes('/tickets'),
        ),
      appWrites: string[] = [];
    vi.stubGlobal('fetch', fetchMock);
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView: signal<TicketView>('all'),
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    const stop = effect(() => {
      appWrites.push(searchQuery.value);
    });
    appWrites.length = 0;
    const type = (text: string) => {
      owner.workspaceSearchModel.edit({ query: text, tokens: [] });
    };
    // Typing from empty leaves the app (and its list) alone until the pause.
    type('f');
    type('fo');
    await vi.advanceTimersByTimeAsync(100);
    type('fox');
    expect(appWrites).toEqual([]);
    expect(owner.searchBarActive()).toBe(false);
    expect(searchMatchKeys.value).toBeUndefined();
    await vi.advanceTimersByTimeAsync(149);
    expect(appWrites).toEqual([]);
    expect(searches()).toHaveLength(0);
    // At the pause one publish, and the search request goes out at once.
    await vi.advanceTimersByTimeAsync(1);
    expect(appWrites).toEqual(['fox']);
    await vi.advanceTimersByTimeAsync(50);
    expect(searches()).toHaveLength(1);
    expect(defined(searches()[0])[0]).toContain('text=fox');
    // Clearing publishes immediately and searches nothing.
    type('');
    expect(appWrites).toEqual(['fox', '']);
    expect(owner.searchBarActive()).toBe(false);
    // A flush (Enter, a project switch, the session save) publishes pending first-key text at once.
    type('b');
    expect(appWrites).toEqual(['fox', '']);
    owner.flushWorkspaceSearch();
    expect(appWrites).toEqual(['fox', '', 'b']);
    await vi.advanceTimersByTimeAsync(50);
    expect(searches()).toHaveLength(2);
    // A first character erased inside its pause never reaches the app.
    type('');
    type('z');
    type('');
    await vi.advanceTimersByTimeAsync(500);
    expect(appWrites).toEqual(['fox', '', 'b', '']);
    expect(searches()).toHaveLength(2);
    stop();
  });
  it('HS2-N7T4HV Workers search reads every Started page in all collections, ignoring the selected shared view', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      sidebarSearchCounts = signal<SidebarSearchCounts | undefined>(undefined),
      selectedView = signal<TicketView>('custom:mine'),
      workers = signal(true),
      calls: URLSearchParams[] = [],
      row = (slug: string): TicketRow => ({
        connection_id: 'git',
        native_id: slug,
        qualified_id: `git:${slug}`,
        id: slug,
        slug,
        title: `${slug} worker`,
        status: 'started',
        up_next: false,
        feedback_needed: false,
        tags: [],
        blocked_by: [],
        claim_count: 0,
      });
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (url) => {
        const value = typeof url === 'string' ? url : url instanceof URL ? url.href : url.url,
          params = new URL(value, 'http://local').searchParams;
        calls.push(params);
        return Response.json({
          items: params.has('cursor') ? [row('HS2-PAGE2')] : [row('HS2-PAGE1')],
          next_cursor: params.has('cursor') ? null : 'second',
          counts: checkoutTicketCountsFixture({ total: 2, queued: 2, open: 2, active: 2, started: 2 }),
        });
      }),
    );
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts,
      selectedView,
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      // A shared view is selected in the sidebar; Workers does not apply its query.
      customViewFor: (view) =>
        view === 'custom:mine' ? { id: 'mine', name: 'Mine', query: 'owner:someone' } : undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'title', sortDirection: 'ascending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
      workersSearch: () => workers.value,
    });
    // Only the search bar filters Workers, and it offers no All Tickets switch.
    expect(owner.workspaceSearchActive()).toBe(false);
    replaceTicketSearch(owner.workspaceSearchModel, 'worker');
    expect(owner.workspaceSearchActive()).toBe(true);
    expect(owner.allTicketsSearchAvailable()).toBe(false);
    await owner.refreshTicketSearch();
    expect(calls.map((params) => [params.get('collection'), params.get('status'), params.get('cursor')])).toEqual([
      ['all', 'started', null],
      ['all', 'started', 'second'],
    ]);
    expect(calls.every((params) => params.get('text') === 'worker')).toBe(true);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-PAGE1', 'git:HS2-PAGE2']));
    // A Started-only page cannot stand in for the sidebar's per-view counts.
    expect(sidebarSearchCounts.value).toBeUndefined();
    // Back in List the same search covers the selected shared view again.
    workers.value = false;
    calls.length = 0;
    expect(owner.allTicketsSearchAvailable()).toBe(true);
    await owner.refreshTicketSearch();
    expect(calls[0]?.get('status')).toBeNull();
    expect(calls[0]?.get('collection')).not.toBe('all');
  });
  it('workspace lifecycle search pushes conjunctions down and walks Boolean result pages', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      tickets = signal<TicketRow[]>([]),
      calls: string[] = [],
      row = (slug: string, needsReview: boolean): TicketRow => ({
        connection_id: 'git',
        native_id: slug,
        qualified_id: `git:${slug}`,
        id: slug,
        slug,
        title: slug,
        status: 'started',
        up_next: false,
        feedback_needed: needsReview,
        needs_review: needsReview,
        created_by: needsReview ? { role: 'ai' } : undefined,
        tags: [],
        blocked_by: [],
        claim_count: 0,
      });
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (url) => {
        const value = typeof url === 'string' ? url : url instanceof URL ? url.href : url.url;
        calls.push(value);
        const params = new URL(value, 'http://local').searchParams;
        const boolean = !params.has('is');
        return Response.json({
          items: boolean
            ? params.has('cursor')
              ? [row('HS2-LATE', true)]
              : [row('HS2-FIRST', false)]
            : params.has('group')
              ? [{ ...row('HS2-LATE', true), tags: ['x'], group: 'orchestration' }]
              : [row('HS2-LATE', true)],
          next_cursor: boolean && !params.has('cursor') ? 'second' : null,
          counts: checkoutTicketCountsFixture({ total: 2, queued: 2, open: 2, started: 2 }),
        });
      }),
    );
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView: signal<TicketView>('all'),
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets,
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    replaceTicketSearch(owner.workspaceSearchModel, 'is:needs-review');
    await owner.refreshTicketSearch();
    expect(calls.some((url) => url.includes('is=needs-review'))).toBe(true);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-LATE']));
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'is:needs-review OR HS2-FIRST');
    await owner.refreshTicketSearch();
    expect(calls.some((url) => url.includes('cursor=second'))).toBe(true);
    expect(calls.every((url) => !url.includes('is=needs-review'))).toBe(true);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-FIRST', 'git:HS2-LATE']));
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'is:ai-created');
    await owner.refreshTicketSearch();
    expect(calls.some((url) => url.includes('is=ai-created'))).toBe(true);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-LATE']));
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'NOT is:ai-created');
    await owner.refreshTicketSearch();
    expect(calls.some((url) => url.includes('cursor=second'))).toBe(true);
    expect(calls.every((url) => !url.includes('is=ai-created'))).toBe(true);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-FIRST']));
    // HS2-VGPV7R: a composed conjunction is one indexed request, not a walk of every page.
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'is:needs-review is:started group:orchestration tag:x');
    await owner.refreshTicketSearch();
    expect(calls).toHaveLength(1);
    const pushed = new URL(defined(calls[0]), 'http://local').searchParams;
    expect(pushed.get('is')).toBe('needs-review,started');
    expect(pushed.get('group')).toBe('orchestration');
    expect(pushed.get('tags')).toBe('x');
    expect(pushed.has('text')).toBe(false);
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-LATE']));
  });
  it('workspace Boolean search runs in the server index and falls back on a refused term (HS2-27QCGC)', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      calls: URL[] = [],
      row = (slug: string, title: string): TicketRow => ({
        connection_id: 'git',
        native_id: slug,
        qualified_id: `git:${slug}`,
        id: slug,
        slug,
        title,
        status: 'started',
        up_next: false,
        feedback_needed: false,
        tags: [],
        blocked_by: [],
        claim_count: 0,
      }),
      counts = checkoutTicketCountsFixture({ total: 2, queued: 2, open: 2, started: 2 });
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (url) => {
        const value = new URL(typeof url === 'string' ? url : url instanceof URL ? url.href : url.url, 'http://local');
        calls.push(value);
        const expr = value.searchParams.get('expr');
        if (expr?.includes('has:commit'))
          return Response.json(
            { error: "search term 'has:commit' is evaluated by the client", code: 'search_expression_unsupported' },
            { status: 400 },
          );
        // The server matched a ticket by text in its details, which a compact row cannot show.
        if (expr)
          return Response.json({ items: [row('HS2-DETAIL', 'Unrelated title')], counts, expression_applied: true });
        return Response.json({
          items: value.searchParams.has('cursor') ? [row('HS2-LATE', 'Late')] : [row('HS2-FIRST', 'First')],
          next_cursor: value.searchParams.has('cursor') ? null : 'second',
          counts,
        });
      }),
    );
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView: signal<TicketView>('all'),
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    replaceTicketSearch(owner.workspaceSearchModel, 'login OR is:blocked');
    await owner.refreshTicketSearch();
    expect(calls).toHaveLength(1);
    expect(calls[0]?.searchParams.get('expr')).toBe('login OR is:blocked');
    expect(searchMatchKeys.value).toEqual(new Set(['git:HS2-DETAIL']));
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'has:commit OR First');
    await owner.refreshTicketSearch();
    expect(calls[0]?.searchParams.get('expr')).toBe('has:commit OR First');
    expect(calls.slice(1).every((url) => !url.searchParams.has('expr'))).toBe(true);
    expect(calls.some((url) => url.searchParams.get('cursor') === 'second')).toBe(true);
  });
  it('workspace Boolean search uses complete qualified membership and refuses unavailable NOT (HS2-DE9CMP)', async () => {
    const first: TicketRow = {
        connection_id: 'git',
        native_id: 'one',
        qualified_id: 'git:one',
        id: 'one',
        slug: 'HS2-ONE',
        title: 'First',
        status: 'started',
        up_next: false,
        feedback_needed: false,
        tags: ['docs'],
        blocked_by: [],
        claim_count: 0,
      },
      second: TicketRow = {
        ...first,
        connection_id: 'other',
        native_id: 'one',
        qualified_id: 'other:one',
        id: 'two',
        slug: 'HS2-TWO',
        title: 'Second',
        tags: [],
      },
      searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      error = signal(''),
      calls: URL[] = [];
    let unavailable = false;
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (url) => {
        const parsed = new URL(typeof url === 'string' ? url : url instanceof URL ? url.href : url.url, 'http://local'),
          params = parsed.searchParams,
          membership = params.get('has_attachment') === 'true';
        calls.push(parsed);
        return Response.json({
          items: membership ? (params.has('cursor') ? [second] : []) : [first, second],
          next_cursor: membership && !params.has('cursor') ? 'membership-next' : null,
          counts:
            params.get('counts') === 'false'
              ? null
              : checkoutTicketCountsFixture({ total: 2, queued: 2, open: 2, started: 2 }),
          source_errors: membership && unavailable ? ['provider does not support attachment search'] : [],
        });
      }),
    );
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView: signal<TicketView>('all'),
      searchAllTickets: signal(false),
      error,
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    replaceTicketSearch(owner.workspaceSearchModel, 'tag:docs OR has:attachment');
    await owner.refreshTicketSearch();
    expect(searchMatchKeys.value).toEqual(new Set(['git:one', 'other:one']));
    calls.length = 0;
    replaceTicketSearch(owner.workspaceSearchModel, 'NOT has:attachment');
    await owner.refreshTicketSearch();
    expect(searchMatchKeys.value).toEqual(new Set(['git:one']));
    expect(
      calls.some(
        (call) => call.searchParams.get('has_attachment') === 'true' && call.searchParams.get('counts') === 'false',
      ),
    ).toBe(true);
    expect(calls.some((call) => call.searchParams.get('cursor') === 'membership-next')).toBe(true);
    expect(
      calls.some((call) => call.searchParams.get('fields') === 'slug,connection_id,native_id,qualified_id,id'),
    ).toBe(true);
    unavailable = true;
    await owner.refreshTicketSearch();
    expect(searchMatchKeys.value).toEqual(new Set());
    expect(error.value).toContain('Structured search unavailable');
  });
  it('HS2-15TCAN matches hosted feedback by qualified source and keeps mixed candidates for OR and NOT', async () => {
    const waiting: TicketRow = {
        connection_id: 'git-source',
        native_id: 'one',
        qualified_id: 'git-source:one',
        id: 'one',
        slug: 'HS2-HOSTED',
        title: 'Hosted feedback',
        status: 'started',
        up_next: false,
        feedback_needed: true,
        needs_review: true,
        tags: [],
        blocked_by: [],
        claim_count: 0,
      },
      reviewOnly: TicketRow = {
        ...waiting,
        native_id: 'two',
        qualified_id: 'git-source:two',
        id: 'two',
        slug: 'HS2-REVIEW',
        feedback_needed: false,
      },
      external: TicketRow = {
        ...waiting,
        connection_id: 'external-source',
        qualified_id: 'external-source:one',
        slug: 'EXT-FEEDBACK',
      },
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      selectedView = signal<TicketView>('all'),
      calls: URLSearchParams[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (url) => {
        const { searchParams } = new URL(
          typeof url === 'string' ? url : url instanceof URL ? url.href : url.url,
          'http://local',
        );
        calls.push(searchParams);
        const candidates =
            searchParams.get('source') === 'git' ? [waiting, reviewOnly] : [waiting, reviewOnly, external],
          items = searchParams.get('status') === 'backlog' ? [] : candidates;
        return Response.json({
          items,
          counts: checkoutTicketCountsFixture({ total: 3, queued: 3, open: 3, started: 3 }),
        });
      }),
    );
    const owner = createWorkspaceSearchController({
      searchQuery: signal(''),
      searchTokens: signal<InlineSearchToken[]>([]),
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
      selectedView,
      searchAllTickets: signal(false),
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: () => undefined,
      customViewsFor: () => [],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => ticket.qualified_id,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    replaceTicketSearch(owner.workspaceSearchModel, 'is:waiting-on-you');
    await owner.refreshTicketSearch();
    expect(calls[0]?.get('source')).toBe('git');
    expect(searchMatchKeys.value).toEqual(new Set([waiting.qualified_id]));

    for (const [expression, expected] of [
      ['is:waiting-on-you OR EXT-FEEDBACK', [waiting.qualified_id, external.qualified_id]],
      ['NOT is:waiting-on-you', [reviewOnly.qualified_id, external.qualified_id]],
      ['is:waiting-on-you HS2-HOSTED', [waiting.qualified_id]],
    ] as const) {
      calls.length = 0;
      replaceTicketSearch(owner.workspaceSearchModel, expression);
      await owner.refreshTicketSearch();
      expect(calls[0]?.has('source')).toBe(false);
      expect(calls.some((query) => query.get('source') === 'git' && query.get('counts') === 'false')).toBe(true);
      expect(searchMatchKeys.value).toEqual(new Set(expected));
    }
    selectedView.value = 'backlog';
    for (const expression of ['is:waiting-on-you', 'is:waiting-on-you OR EXT-FEEDBACK']) {
      calls.length = 0;
      replaceTicketSearch(owner.workspaceSearchModel, expression);
      await owner.refreshTicketSearch();
      expect(calls[0]?.get('status')).toBe('backlog');
      expect(calls.some((query) => query.get('source') === 'git' && query.get('status') === 'backlog')).toBe(true);
      expect(searchMatchKeys.value).toEqual(new Set());
    }
  });
  it('workspace search: All Tickets scope toggles, re-scopes the request, and ends with the search (HS2-4J6764)', async () => {
    const searchQuery = signal(''),
      searchTokens = signal<InlineSearchToken[]>([]),
      searchMatchKeys = signal<Set<string> | undefined>(undefined),
      sidebarSearchCounts = signal<SidebarSearchCounts | undefined>(undefined),
      selectedView = signal<TicketView>('all'),
      searchAllTickets = signal(false),
      fetchMock = vi.fn<typeof fetch>(async () =>
        Response.json({
          items: [],
          counts: checkoutTicketCountsFixture(),
        }),
      );
    vi.stubGlobal('fetch', fetchMock);
    const owner = createWorkspaceSearchController({
      searchQuery,
      searchTokens,
      searchHelpOpen: signal(false),
      searchMatchKeys,
      sidebarSearchCounts,
      selectedView,
      searchAllTickets,
      error: signal(''),
      ticketPageQuery: signal<CheckoutTicketQuery>({}),
      ticketNextCursor: signal<string | undefined>(undefined),
      tickets: signal<TicketRow[]>([]),
      ticketRowsByProject: signal({}),
      project: () => project('a'),
      customViewFor: (view) =>
        view === 'custom:mine' ? { id: 'mine', name: 'Mine', query: 'status:started' } : undefined,
      customViewsFor: () => [{ id: 'mine', name: 'Mine', query: 'status:started' }],
      activeWorkspaceSort: () => ({ sort: 'priority', sortDirection: 'descending' }),
      ticketSearchKey: (ticket) => `${ticket.connection_id}:${ticket.native_id}`,
      mergeTicketLinkRows: (_existing, incoming) => [...incoming],
      refreshProject: vi.fn(async () => undefined),
      resetBoardColumnPages: vi.fn(),
      resetProgressiveTicketRendering: vi.fn(),
      scheduleProjectSessionPersistence: vi.fn(),
    });
    const scopes = () =>
      fetchMock.mock.calls
        .map(([url]) => new URL(url instanceof Request ? url.url : url, 'http://x'))
        .filter((url) => url.pathname.endsWith('/tickets') && url.searchParams.get('text') === 'badge')
        .map((url) => url.searchParams.get('status') ?? url.searchParams.get('collection'));
    // Without a search there is nothing to widen: the toggle is unavailable and inert.
    expect(owner.allTicketsSearchAvailable()).toBe(false);
    owner.setAllTicketsSearch(true);
    expect(searchAllTickets.value).toBe(false);
    replaceTicketSearch(owner.workspaceSearchModel, 'badge');
    await vi.advanceTimersByTimeAsync(200);
    expect(owner.searchScope()).toBe('all');
    expect(scopes()[0]).toBe('queue');
    await vi.waitFor(() => {
      expect(sidebarSearchCounts.value?.pending).toEqual([]);
    });
    expect(sidebarSearchCounts.value?.values).toEqual({ all: 0, backlog: 0, archive: 0, 'custom:mine': 0 });
    // Entering All Tickets searches every collection except Trash and counts each sidebar view itself.
    fetchMock.mockClear();
    owner.setAllTicketsSearch(true);
    expect(owner.searchScope()).toBe('all-tickets');
    await vi.advanceTimersByTimeAsync(0);
    expect(scopes()[0]).toBe('all');
    expect(scopes()).not.toContain('trash');
    expect(sidebarSearchCounts.value?.pending).toEqual([]);
    // Toggling again returns to the view the search started from, reusing its settled counts.
    fetchMock.mockClear();
    owner.setAllTicketsSearch(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.searchScope()).toBe('all');
    expect(scopes()).toEqual(['queue']);
    // A shared view's own query drops out while All Tickets covers everything.
    selectedView.value = 'custom:mine';
    expect(owner.selectedViewSearch().text).toContain('status:started');
    owner.setAllTicketsSearch(true);
    expect(owner.searchScope()).toBe('all-tickets');
    expect(owner.selectedViewSearch().text).not.toContain('status:started');
    // Clearing the search ends the mode, so the next search starts in its own view again.
    replaceTicketSearch(owner.workspaceSearchModel, '');
    await vi.advanceTimersByTimeAsync(200);
    expect(searchAllTickets.value).toBe(false);
    replaceTicketSearch(owner.workspaceSearchModel, 'badge');
    expect(owner.searchScope()).toBe('custom:mine');
    // Trash never offers All Tickets, even with the mode left on.
    selectedView.value = 'trash';
    searchAllTickets.value = true;
    expect(owner.allTicketsSearchAvailable()).toBe(false);
    expect(owner.searchScope()).toBe('trash');
    owner.setAllTicketsSearch(false);
    expect(searchAllTickets.value).toBe(true);
    // Choosing the scope already in effect does nothing.
    selectedView.value = 'all';
    fetchMock.mockClear();
    owner.setAllTicketsSearch(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(scopes()).toEqual([]);
  });
});

/**
 * HS2-SX3DDS: once the real-time channels split (docs/40-realtime-channels.md §40.8), events on
 * different channels arrive in no fixed order. Each pair that crosses channels is delivered here in
 * both orders, through the shipped change-stream owner, and must reach the same result.
 */
describe('cross-channel event order (HS2-SX3DDS)', () => {
  const event = (kind: string, cursor: number, extra: Record<string, unknown> = {}) => ({
    kind,
    store: 'a',
    id: 'x',
    slug: '',
    cursor,
    ...extra,
  });

  function owner(extra: Record<string, unknown> = {}) {
    const projects = signal([project('a')]),
      noop = vi.fn(async () => undefined),
      spies = {
        refreshPermissions: vi.fn(async () => undefined),
        serverResolvedPermission: vi.fn(),
        refreshTerminalDashboard: vi.fn(async () => undefined),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: vi.fn(async () => undefined),
      },
      controller = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        ...spies,
        ...extra,
      });
    controller.syncProjectChangeStreams();
    const deliver = (...events: unknown[]) => streams.onEvents.get('/api/a')!({ cursor: 0, overflow: false, events });
    return { controller, projects, spies, deliver };
  }

  it('a permission ask and a terminal question refresh both surfaces in either order', async () => {
    for (const order of [
      ['permission_asked', 'terminal_question'],
      ['terminal_question', 'permission_asked'],
    ]) {
      const { controller, spies, deliver } = owner();
      // One event per delivery: separate channels never share a batch.
      for (const [index, kind] of order.entries()) await deliver(event(kind, index + 1));
      expect(spies.refreshPermissions, order.join(' then ')).toHaveBeenCalledTimes(1);
      // HS2-XYSXVT: the ask, on the host channel, still refreshes the terminal dashboard itself.
      expect(spies.refreshTerminalDashboard, order.join(' then ')).toHaveBeenCalledTimes(2);
      controller.dispose();
    }
  });

  it('a permission ask and its resolution reconcile the inbox in either order', async () => {
    for (const order of [
      ['permission_asked', 'permission_resolved'],
      ['permission_resolved', 'permission_asked'],
    ]) {
      const { controller, spies, deliver } = owner();
      for (const [index, kind] of order.entries())
        await deliver(event(kind, index + 1, kind === 'permission_resolved' ? { message: 'allow:once' } : {}));
      expect(spies.serverResolvedPermission).toHaveBeenCalledWith('a:x', { decision: 'allow', scope: 'once' });
      // Every batch re-reads the server's inbox, so the last read sees the resolution either way.
      expect(spies.refreshPermissions).toHaveBeenCalledTimes(2);
      controller.dispose();
    }
  });

  it('an activity reaches its conversation router whichever side of a drive update it lands on', async () => {
    const activity = {
        id: 'act',
        ts: '',
        tool: 'claude',
        session: 's1',
        kind: 'tool',
        summary: 'Read',
        importance: 'normal',
      },
      highlight = { ...activity, id: 'hl', detail: { highlight: 'completed', spoken: 'Done' } };
    for (const order of [
      ['activity', 'drive_updated'],
      ['drive_updated', 'activity'],
    ]) {
      const { controller, spies, deliver } = owner();
      for (const [index, kind] of order.entries())
        await deliver(event(kind, index + 1, kind === 'activity' ? { activity } : {}));
      await deliver(event('activity', 3, { activity: highlight }));
      // The router holds an activity whose connection is not read yet (pending-activities.test.ts).
      expect(spies.deliverConversationActivity.mock.calls.map(([, item]) => item.id)).toEqual(['act']);
      expect(spies.refreshDriveConnections).toHaveBeenCalledTimes(1);
      controller.dispose();
    }
  });

  it('a remote tab never moves the page-wide host watermarks', async () => {
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'far-ab12cd'),
      resource = () => ({ applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) }),
      hosts = {
        standbySettings: resource(),
        featureSettings: resource(),
        browserGrants: resource(),
        pairingRequests: resource(),
      };
    const { controller, projects } = owner(hosts);
    projects.value = [project('a'), project(remoteId)];
    controller.syncProjectChangeStreams();
    const remote = [event('standby_settings', 900), event('browser_grants', 901)],
      local = [event('standby_settings', 3)];
    // Remote first, then local, and the reverse: only the local stream feeds the host resources.
    await streams.onResync.get(`/api/${remoteId}`)!('initial');
    await streams.onEvents.get(`/api/${remoteId}`)!({ cursor: 901, overflow: false, events: remote });
    await streams.onEvents.get('/api/a')!({ cursor: 3, overflow: false, events: local });
    await streams.onEvents.get(`/api/${remoteId}`)!({ cursor: 902, overflow: false, events: remote });
    for (const item of Object.values(hosts)) {
      expect(item.applyEvents.mock.calls).toEqual([[local]]);
      expect(item.resync).not.toHaveBeenCalled();
    }
    await streams.onResync.get('/api/a')!('reconnect');
    for (const item of Object.values(hosts)) expect(item.resync).toHaveBeenCalledTimes(1);
    controller.dispose();
  });
});

describe('checkout-scoped tickets channel (HS2-44YMZ1)', () => {
  class TicketsSocket implements RealtimeSocket {
    readyState = 0;
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    readonly sent: { topics?: string[] }[] = [];
    send(data: string) {
      this.sent.push(JSON.parse(data) as { topics?: string[] });
    }
    close() {
      this.readyState = 3;
    }
    open(welcome: Record<string, unknown>) {
      this.readyState = 1;
      this.onopen?.({} as Event);
      this.receive({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, epoch: 'C1', seq: 0, ...welcome });
    }
    receive(message: unknown) {
      this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
    }
  }
  const updated = (cursor: number, kind = 'updated') => ({
    kind,
    store: 'S1',
    id: `ticket-${cursor}`,
    slug: `SYN-${cursor}`,
    cursor,
    epoch: 'R1',
  });

  function owner() {
    const sockets = new Map<string, TicketsSocket[]>(),
      channels = new Map<string, RealtimeChannel>(),
      projects = signal([project('a')]),
      noop = vi.fn(async () => undefined),
      request = vi.fn(async () => undefined),
      refreshCommands = vi.fn(async () => undefined),
      refreshPermissions = vi.fn(async () => undefined),
      controller = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        realtimeChannels: {
          get: (apiPath: string, name: 'tickets' | 'host' | 'terminal') => {
            const key = `${apiPath}|${name}`;
            let channel = channels.get(key);
            if (!channel) {
              channel = new RealtimeChannel({
                channel: name,
                openSocket: () => {
                  const socket = new TicketsSocket();
                  sockets.set(key, [...(sockets.get(key) ?? []), socket]);
                  return socket;
                },
                poll: () => new Promise(() => undefined),
                delay: () => new Promise(() => undefined),
                setTimer: () => 0,
                clearTimer: () => undefined,
              });
              channels.set(key, channel);
            }
            return channel;
          },
          retryIncompatible: vi.fn(),
          close: vi.fn(),
        },
      } as never);
    controller.syncProjectChangeStreams();
    const tickets = () => defined(sockets.get('/api/a|tickets')?.[0]);
    const legacy = async (...events: unknown[]) => {
      const page = defined(streams.filterEvents.get('/api/a'))({
        cursor: 0,
        epoch: 'R1',
        overflow: false,
        events,
      } as PollResponse);
      if (page.events.length) await defined(streams.onEvents.get('/api/a'))(page);
      return page.events;
    };
    const settle = () => vi.advanceTimersByTimeAsync(500);
    return { controller, tickets, legacy, settle, request, refreshCommands, refreshPermissions };
  }

  it('applies a ticket change once, from whichever transport delivers it first', async () => {
    const { controller, tickets, legacy, settle, request, refreshCommands } = owner();
    tickets().open({ checkout_scope: 'a' });
    expect(tickets().sent[0]).toMatchObject({ type: 'hello', topics: ['store:*'] });
    // The channel delivers first: the project's tickets are read, and the legacy copy is dropped.
    tickets().receive({ type: 'event', topic: 'store:S1', seq: 1, data: updated(10) });
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(await legacy(updated(10))).toEqual([]);
    // The legacy stream delivers first: the channel copy is dropped.
    expect(await legacy(updated(11, 'command_updated'))).toHaveLength(1);
    expect(refreshCommands).toHaveBeenCalledTimes(1);
    tickets().receive({ type: 'event', topic: 'store:S1', seq: 2, data: updated(11, 'command_updated') });
    await settle();
    expect(refreshCommands).toHaveBeenCalledTimes(1);
    // Kinds of other channels always pass the legacy stream.
    expect(await legacy({ ...updated(12), kind: 'live_state' })).toHaveLength(1);
    controller.dispose();
  });

  it('reconciles a channel reset like a legacy overflow', async () => {
    const { controller, tickets, settle, request, refreshPermissions } = owner();
    tickets().open({ checkout_scope: 'a' });
    await settle();
    refreshPermissions.mockClear();
    tickets().receive({ type: 'reset', epoch: 'C2', seq: 3 });
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(refreshPermissions).toHaveBeenCalled();
    controller.dispose();
  });

  it('ignores an unscoped tickets connection and keeps the legacy stream whole', async () => {
    const { controller, tickets, legacy, settle, request } = owner();
    tickets().open({});
    // Its only topic is released, so the channel closes the socket and sends nothing more on it.
    expect(tickets().readyState).toBe(3);
    expect(tickets().sent).toEqual([expect.objectContaining({ type: 'hello' })]);
    tickets().receive({ type: 'event', topic: 'store:S1', seq: 1, data: updated(10) });
    await settle();
    expect(request).not.toHaveBeenCalled();
    expect(await legacy(updated(10))).toHaveLength(1);
    controller.dispose();
  });
});

describe('host latest kinds and terminal renames on their channels (HS2-C47C43)', () => {
  class ChannelSocket implements RealtimeSocket {
    static opened: ChannelSocket[] = [];
    readyState = 0;
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    readonly sent: { type?: string; topics?: string[] }[] = [];
    constructor(readonly url = '') {
      ChannelSocket.opened.push(this);
    }
    send(data: string) {
      this.sent.push(JSON.parse(data) as { topics?: string[] });
    }
    close() {
      this.readyState = 3;
    }
    open() {
      this.readyState = 1;
      this.onopen?.({} as Event);
      this.receive({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, epoch: 'C1', seq: 0 });
    }
    receive(message: unknown) {
      this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
    }
  }
  const change = (kind: string, cursor: number, extra: Record<string, unknown> = {}) => ({
    kind,
    store: '',
    id: '',
    slug: '',
    cursor,
    epoch: 'R1',
    ...extra,
  });

  function owner() {
    ChannelSocket.opened = [];
    vi.stubGlobal('WebSocket', ChannelSocket);
    const channels = new Map<string, RealtimeChannel>(),
      hostSockets: ChannelSocket[] = [],
      projects = signal([{ ...project('a'), terminalControlServerId: 'generation' }]),
      noop = vi.fn(async () => undefined),
      refreshTerminalDashboard = vi.fn(async () => undefined),
      applyTerminalRenamed = vi.fn(),
      standbySettings = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      hostHealth = { applyEvents: vi.fn(() => undefined), resync: vi.fn(async () => undefined) },
      controller = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections: noop,
        refreshPermissions: noop,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed,
        refreshTerminalDashboard,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        standbySettings,
        hostHealth,
        realtimeChannels: {
          get: (apiPath: string, name: 'tickets' | 'host' | 'terminal') => {
            const key = `${apiPath}|${name}`;
            let channel = channels.get(key);
            if (!channel) {
              channel = new RealtimeChannel({
                channel: name,
                openSocket: () => {
                  const socket = new ChannelSocket(key);
                  if (name === 'host') hostSockets.push(socket);
                  return socket;
                },
                poll: () => new Promise(() => undefined),
                delay: () => new Promise(() => undefined),
                setTimer: () => 0,
                clearTimer: () => undefined,
              });
              channels.set(key, channel);
            }
            return channel;
          },
          retryIncompatible: vi.fn(),
          close: vi.fn(),
        },
      } as never);
    controller.syncProjectChangeStreams();
    const host = () => defined(hostSockets[0]);
    const terminal = () => defined(ChannelSocket.opened.find((socket) => socket.url.includes('/rt/terminal/ws')));
    const legacy = async (...events: unknown[]) => {
      const page = defined(streams.filterEvents.get('/api/a'))({
        cursor: 0,
        epoch: 'R1',
        overflow: false,
        events,
      } as PollResponse);
      if (page.events.length) await defined(streams.onEvents.get('/api/a'))(page);
      return page.events;
    };
    const settle = () => vi.advanceTimersByTimeAsync(500);
    const kinds = (spy: { mock: { calls: unknown[][] } }) =>
      spy.mock.calls.map(([events]) => (events as ChangeEvent[]).map((event) => [event.kind, event.cursor]));
    return {
      controller,
      host,
      terminal,
      legacy,
      settle,
      kinds,
      standbySettings,
      hostHealth,
      refreshTerminalDashboard,
      applyTerminalRenamed,
      projects,
    };
  }

  it('applies a host latest value once, from whichever transport delivers it first', async () => {
    const { controller, host, legacy, settle, kinds, standbySettings, hostHealth, refreshTerminalDashboard } = owner();
    host().open();
    expect(host().sent[0]?.topics).toEqual(expect.arrayContaining([...HOST_LATEST_TOPICS]));
    // The host channel delivers first: the settings are read, and the legacy copy is dropped.
    host().receive({ type: 'latest', topic: 'standby_settings:', version: 1, data: change('standby_settings', 10) });
    await settle();
    expect(kinds(standbySettings.applyEvents)).toEqual([[['standby_settings', 10]]]);
    expect(await legacy(change('standby_settings', 10))).toEqual([]);
    // The legacy stream delivers first: the channel copy is dropped.
    expect(await legacy(change('host_health', 11))).toHaveLength(1);
    host().receive({ type: 'latest', topic: 'host_health:', version: 2, data: change('host_health', 11) });
    await settle();
    expect(kinds(hostHealth.applyEvents).filter((batch) => batch.length)).toEqual([
      [['standby_settings', 10]],
      [['host_health', 11]],
    ]);
    expect(kinds(standbySettings.applyEvents)).toHaveLength(2);
    // MCP presence on the host channel still refreshes the terminal dashboard.
    refreshTerminalDashboard.mockClear();
    host().receive({ type: 'latest', topic: 'mcp_presence:S1', version: 3, data: change('mcp_presence', 12) });
    await settle();
    expect(refreshTerminalDashboard).toHaveBeenCalled();
    // A value from an older server without the ring epoch stays with the legacy stream.
    host().receive({
      type: 'latest',
      topic: 'standby_settings:',
      version: 4,
      data: { ...change('standby_settings', 13), epoch: undefined },
    });
    await settle();
    expect(kinds(standbySettings.applyEvents)).toHaveLength(3);
    controller.dispose();
  });

  it('re-reads the host resources on a host channel reset', async () => {
    const { controller, host, settle, standbySettings, hostHealth, refreshTerminalDashboard } = owner();
    host().open();
    await settle();
    standbySettings.resync.mockClear();
    hostHealth.resync.mockClear();
    refreshTerminalDashboard.mockClear();
    host().receive({ type: 'reset', epoch: 'C2', seq: 0 });
    await settle();
    expect(standbySettings.resync).toHaveBeenCalledOnce();
    expect(hostHealth.resync).toHaveBeenCalledOnce();
    expect(refreshTerminalDashboard).toHaveBeenCalled();
    controller.dispose();
  });

  it('renames a terminal once, from the terminal channel or the legacy stream', async () => {
    const { controller, terminal, legacy, applyTerminalRenamed, projects } = owner();
    terminal().open();
    expect(terminal().sent[0]).toMatchObject({ type: 'hello', topics: ['store:'] });
    terminal().receive({
      type: 'event',
      topic: 'store:',
      seq: 1,
      data: change('terminal_renamed', 20, { id: 'term-1', message: 'Synthetic build' }),
    });
    expect(applyTerminalRenamed).toHaveBeenCalledExactlyOnceWith(projects.value[0], 'term-1', 'Synthetic build');
    expect(await legacy(change('terminal_renamed', 20, { id: 'term-1', message: 'Synthetic build' }))).toEqual([]);
    // The legacy stream delivers first.
    expect(await legacy(change('terminal_renamed', 21, { id: 'term-1' }))).toHaveLength(1);
    expect(applyTerminalRenamed).toHaveBeenLastCalledWith(projects.value[0], 'term-1', undefined);
    terminal().receive({
      type: 'event',
      topic: 'store:',
      seq: 2,
      data: change('terminal_renamed', 21, { id: 'term-1' }),
    });
    expect(applyTerminalRenamed).toHaveBeenCalledTimes(2);
    // A disposed runtime applies no late rename.
    controller.dispose();
    terminal().receive({
      type: 'event',
      topic: 'store:',
      seq: 3,
      data: change('terminal_renamed', 22, { id: 'term-1' }),
    });
    expect(applyTerminalRenamed).toHaveBeenCalledTimes(2);
  });
});

describe('host channel conversation and machine permissions (HS2-5Z8HY5)', () => {
  /** A scripted host socket with the browser's shape. */
  class HostSocket implements RealtimeSocket {
    readyState = 0;
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    readonly sent: { topics?: string[]; resume?: unknown }[] = [];
    send(data: string) {
      this.sent.push(JSON.parse(data) as { topics?: string[] });
    }
    close() {
      this.readyState = 3;
    }
    open(welcome: Record<string, unknown>) {
      this.readyState = 1;
      this.onopen?.({} as Event);
      this.receive({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, ...welcome });
    }
    receive(message: unknown) {
      this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
    }
    event(topic: string, seq: number, data: unknown) {
      this.receive({ type: 'event', topic, seq, data });
    }
    drop() {
      this.readyState = 3;
      this.onclose?.({} as CloseEvent);
    }
  }
  const turn = (cursor: number, event: Record<string, unknown>) => ({
    kind: 'turn_event',
    store: 'S1',
    id: 'chat-1',
    slug: 'fake',
    cursor,
    turn: { connection_id: 'chat-1', turn_id: 't1', at_ms: 1_800_000_000_000, event },
  });
  const output = (cursor: number, content: string) => turn(cursor, { type: 'output', content, truncated: false });
  const activity = {
    id: 'act-1',
    ts: '',
    tool: 'claude',
    session: 'chat-1',
    kind: 'tool',
    summary: 'Read',
    importance: 'normal',
  };

  function owner(ids: string[]) {
    const sockets = new Map<string, HostSocket[]>(),
      releases: (() => void)[] = [],
      channels = new Map<string, RealtimeChannel>(),
      log: string[] = [],
      updaters: ((state: ConversationState) => ConversationState)[] = [],
      guard = new TurnStreamReplayGuard(),
      projects = signal(ids.map(project)),
      noop = vi.fn(async () => undefined),
      spies = {
        refreshPermissions: vi.fn(async () => undefined),
        serverResolvedPermission: vi.fn(),
        refreshTerminalDashboard: vi.fn(async () => undefined),
        refreshDriveConnections: vi.fn(async () => undefined),
        permissionRulesChanged: vi.fn(),
      },
      realtimeChannels = {
        get: (apiPath: string) => {
          let channel = channels.get(apiPath);
          if (!channel) {
            channel = new RealtimeChannel({
              channel: 'host',
              openSocket: () => {
                const socket = new HostSocket();
                sockets.set(apiPath, [...(sockets.get(apiPath) ?? []), socket]);
                return socket;
              },
              poll: () => new Promise(() => undefined),
              delay: (_ms, signal) =>
                new Promise<void>((resolve) => {
                  releases.push(resolve);
                  signal.addEventListener(
                    'abort',
                    () => {
                      resolve();
                    },
                    { once: true },
                  );
                }),
              setTimer: () => 0,
              clearTimer: () => undefined,
            });
            channels.set(apiPath, channel);
          }
          return channel;
        },
        retryIncompatible: vi.fn(),
        close: vi.fn(),
      },
      controller = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: noop },
        turnStreamEvents: (response: PollResponse) => guard.events(response),
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: (_id: string, updater: (state: ConversationState) => ConversationState) => {
          log.push('turn');
          updaters.push(updater);
        },
        deliverConversationActivity: () => log.push('activity'),
        applyTerminalRenamed: vi.fn(),
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        realtimeChannels,
        ...spies,
      } as never);
    controller.syncProjectChangeStreams();
    const socket = (id: string, index = 0) => {
      const found = sockets.get(`/api/${id}`)?.[index];
      if (!found) throw new Error(`no host socket ${index} for ${id}`);
      return found;
    };
    const legacy = (id: string, ...events: unknown[]) =>
      streams.onEvents.get(`/api/${id}`)!({ cursor: 0, overflow: false, events });
    const transcript = () =>
      updaters.reduce((state, update) => update(state), beginConversationTurn(EMPTY_CONVERSATION, 't1', 'hi'));
    const reconnect = async () => {
      await vi.advanceTimersByTimeAsync(0);
      releases.shift()?.();
      await vi.advanceTimersByTimeAsync(0);
    };
    return { controller, spies, socket, legacy, log, transcript, reconnect };
  }

  it('applies turns and activity only from the host channel, in its order, dropping output after done', async () => {
    const { controller, socket, legacy, log, transcript } = owner(['a', 'b']);
    const host = socket('a');
    host.open({ epoch: 'E1', seq: 0 });
    expect(host.sent[0]?.topics).toEqual(['permissions', 'machine_permissions', 'store:*', ...HOST_LATEST_TOPICS]);
    // The legacy stream still carries the kinds, and the host channel owns them: nothing applies.
    await legacy('a', output(9, 'legacy'), { kind: 'activity', store: 'S1', id: 'x', slug: '', cursor: 9, activity });
    expect(log).toEqual([]);
    host.event('store:S1', 1, output(10, 'one'));
    host.event('store:S1', 2, { kind: 'activity', store: 'S1', id: activity.id, slug: '', cursor: 11, activity });
    host.event('store:S1', 3, turn(12, { type: 'done', reason: 'completed' }));
    host.event('store:S1', 4, output(13, 'after done'));
    expect(log).toEqual(['turn', 'activity', 'turn', 'turn']);
    // Another open project on the same server receives the same events: each turn applies once.
    const other = socket('b');
    other.open({ epoch: 'E1', seq: 0 });
    other.event('store:S1', 1, output(10, 'one'));
    expect(log).toEqual(['turn', 'activity', 'turn', 'turn']);
    const state = transcript();
    expect(state.messages.map((message) => message.content)).toEqual(['hi', 'one']);
    expect(state.messages[1]?.status).toBe('completed');
    controller.dispose();
  });

  it('resends missed events once after a reconnect, and re-reads connections after a reset', async () => {
    const { controller, spies, socket, log, reconnect } = owner(['a']);
    const first = socket('a');
    first.open({ epoch: 'E1', seq: 0 });
    first.event('store:S1', 1, output(10, 'one'));
    first.drop();
    await reconnect();
    const resumed = socket('a', 1);
    expect(resumed).toBeDefined();
    resumed.open({ epoch: 'E1', seq: 3 });
    expect(resumed.sent[0]?.resume).toEqual({ epoch: 'E1', after: 1 });
    resumed.event('store:S1', 1, output(10, 'one'));
    resumed.event('store:S1', 2, output(11, 'two'));
    resumed.event('store:S1', 3, turn(12, { type: 'done', reason: 'completed' }));
    expect(log).toEqual(['turn', 'turn', 'turn']);
    expect(spies.refreshDriveConnections).not.toHaveBeenCalled();
    resumed.receive({ type: 'reset', epoch: 'E2', seq: 0 });
    expect(spies.refreshDriveConnections).toHaveBeenCalledWith(expect.objectContaining({ id: 'a' }), false, true);
    controller.dispose();
  });

  it('switches from the legacy stream once the host channel is reached, applying each turn once', async () => {
    const { controller, socket, legacy, log, transcript } = owner(['a']);
    const ringed = (event: ReturnType<typeof turn>) => ({ ...event, epoch: 'RING1' });
    // Before the host channel answers, the legacy stream carries the conversation.
    await streams.onEvents.get('/api/a')!({
      cursor: 10,
      epoch: 'RING1',
      overflow: false,
      events: [output(10, 'one')],
    });
    expect(log).toEqual(['turn']);
    socket('a').open({ epoch: 'E1', seq: 0 });
    // The same change cursor arriving on the channel just after its welcome is a repeat.
    socket('a').event('store:S1', 1, ringed(output(10, 'one')));
    socket('a').event('store:S1', 2, ringed(output(11, ' two')));
    await streams.onEvents.get('/api/a')!({
      cursor: 11,
      epoch: 'RING1',
      overflow: false,
      events: [output(11, ' two')],
    });
    await legacy('a', output(12, 'legacy after the switch'));
    expect(log).toEqual(['turn', 'turn']);
    expect(transcript().messages[1]?.content).toBe('one two');
    controller.dispose();
  });

  it('keeps the legacy conversation stream for a host that speaks another protocol', async () => {
    const { controller, socket, legacy, log } = owner(['a']);
    const host = socket('a');
    host.readyState = 1;
    host.onopen?.({} as Event);
    host.receive({ type: 'incompatible', protocol: 2 });
    await Promise.resolve();
    await legacy('a', output(9, 'legacy'));
    expect(log).toEqual(['turn']);
    controller.dispose();
  });

  it('routes machine, ambiguous and unowned permissions from the host once it advertises them', async () => {
    const { controller, spies, socket, legacy } = owner(['a']);
    const host = socket('a');
    host.open({ epoch: 'E1', seq: 0, available_topics: ['permissions', 'machine_permissions'] });
    expect(host.sent[0]?.topics).toEqual(['permissions', 'machine_permissions', 'store:*', ...HOST_LATEST_TOPICS]);
    const baseline = {
      permissions: spies.refreshPermissions.mock.calls.length,
      terminals: spies.refreshTerminalDashboard.mock.calls.length,
    };
    const asked = (id: string, cursor: number, store: string) => ({ kind: 'permission_asked', id, cursor, store });
    // The legacy stream's permission events no longer apply.
    await legacy('a', { ...asked('1', 30, 'synthetic-alias'), slug: 'Bash' });
    expect(spies.refreshPermissions).toHaveBeenCalledTimes(baseline.permissions);
    // A machine-scope alias, and a checkout that is not open here, reach this tab's machine scope.
    host.event('machine_permissions', 1, asked('1', 30, 'synthetic-alias'));
    host.event('machine_permissions', 2, asked('2', 31, 'checkout:not-open'));
    // The open owner's own copy arrives on its exact topic first, and is applied once.
    host.event('permissions', 3, { kind: 'permission_asked', id: '3', cursor: 32 });
    host.event('machine_permissions', 4, asked('3', 32, 'checkout:a'));
    host.event('machine_permissions', 5, {
      kind: 'permission_resolved',
      id: '1',
      cursor: 33,
      store: 'synthetic-alias',
      message: 'allow:once',
    });
    expect(spies.refreshPermissions).toHaveBeenCalledTimes(baseline.permissions + 4);
    // HS2-XYSXVT: every ask still refreshes the terminal dashboard.
    expect(spies.refreshTerminalDashboard).toHaveBeenCalledTimes(baseline.terminals + 3);
    expect(spies.serverResolvedPermission).toHaveBeenCalledWith('a:1', { decision: 'allow', scope: 'once' });
    controller.dispose();
  });

  it('keeps legacy permission routing for a host without the machine topic', async () => {
    const { controller, spies, socket, legacy } = owner(['a']);
    socket('a').open({ epoch: 'E1', seq: 0, available_topics: ['permissions'] });
    const before = spies.refreshPermissions.mock.calls.length;
    await legacy('a', { kind: 'permission_asked', id: '1', cursor: 30, store: 'synthetic-alias', slug: 'Bash' });
    expect(spies.refreshPermissions).toHaveBeenCalledTimes(before + 1);
    controller.dispose();
  });
});

describe('stream lifecycle from the tickets channel (HS2-00JF6R)', () => {
  class LifecycleSocket implements RealtimeSocket {
    readyState = 0;
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    send() {
      // The hello and subscriptions are covered by the channel's own tests.
    }
    close() {
      this.readyState = 3;
    }
    open(welcome: Record<string, unknown> = { checkout_scope: 'a' }) {
      this.readyState = 1;
      this.onopen?.({} as Event);
      this.onmessage?.({
        data: JSON.stringify({ type: 'welcome', protocol: 1, heartbeat_ms: 20_000, epoch: 'C1', seq: 0, ...welcome }),
      } as MessageEvent);
    }
    drop() {
      this.readyState = 3;
      this.onclose?.({} as CloseEvent);
    }
  }

  function owner(options: { legacy: boolean; id?: string; extra?: Record<string, unknown> }) {
    const id = options.id ?? 'a';
    const sockets: LifecycleSocket[] = [],
      polls: { reject: (reason: unknown) => void }[] = [],
      backoffs: (() => void)[] = [],
      channels = new Map<string, RealtimeChannel>(),
      projects = signal([{ ...project('a'), id }]),
      noop = vi.fn(async () => undefined),
      refreshPermissions = vi.fn(async () => undefined),
      refreshDriveConnections = vi.fn(async () => undefined),
      browserGrantsResync = vi.fn(async () => undefined),
      remoteSessionChanged = vi.fn(),
      projectSessionLost = vi.fn(),
      health: (boolean | undefined)[] = [],
      retryIncompatible = vi.fn(),
      wakeChannels = vi.fn(),
      refreshTickets = vi.fn(async () => undefined),
      controller = createProjectChangeStreamsController({
        projects,
        project: () => projects.value[0],
        shellMode: signal('project'),
        statsProjectId: signal(undefined),
        localTicketMutationBarrier: createRefreshBarrier(),
        localTicketChangeAcknowledgements: new LocalTicketChangeAcknowledgements(),
        projectTabRefresh: { request: refreshTickets },
        turnStreamEvents: () => [],
        conversationPersistence: { flush: vi.fn() } as never,
        updateConversation: vi.fn(),
        deliverConversationActivity: vi.fn(),
        refreshDriveConnections,
        refreshPermissions,
        serverResolvedPermission: vi.fn(),
        permissionRulesChanged: vi.fn(),
        applyTerminalRenamed: vi.fn(),
        refreshTerminalDashboard: noop,
        refreshProviderOutbox: noop,
        refreshCommands: noop,
        refreshCustomViews: noop,
        refreshRepositoryStatus: noop,
        loadConfidenceReport: noop,
        loadRepositorySize: noop,
        browserGrants: { applyEvents: noop, resync: browserGrantsResync },
        remoteSessionChanged,
        projectSessionLost,
        onStreamHealth: (_projectId: string, live: boolean | undefined) => health.push(live),
        useLegacyChangeStream: options.legacy,
        realtimeChannels: {
          get: (apiPath: string, name: 'tickets' | 'host' | 'terminal') => {
            const key = `${apiPath}|${name}`;
            let channel = channels.get(key);
            if (!channel) {
              channel = new RealtimeChannel({
                channel: name,
                openSocket: () => {
                  const socket = new LifecycleSocket();
                  if (name === 'tickets') sockets.push(socket);
                  return socket;
                },
                poll: () =>
                  new Promise((_resolve, reject) => {
                    if (name === 'tickets') polls.push({ reject });
                  }),
                delay: () =>
                  new Promise((resolve) => {
                    if (name === 'tickets') backoffs.push(resolve);
                  }),
                setTimer: () => 0,
                clearTimer: () => undefined,
              });
              channels.set(key, channel);
            }
            return channel;
          },
          retryIncompatible,
          wake: wakeChannels,
          close: vi.fn(),
        },
        ...options.extra,
      } as never);
    controller.syncProjectChangeStreams();
    const socket = (index: number) => defined(sockets[index]);
    const retry = async () => {
      backoffs.shift()?.();
      await vi.advanceTimersByTimeAsync(0);
    };
    const settle = () => vi.advanceTimersByTimeAsync(0);
    return {
      controller,
      socket,
      polls,
      retry,
      settle,
      refreshPermissions,
      refreshDriveConnections,
      browserGrantsResync,
      remoteSessionChanged,
      projectSessionLost,
      health,
      retryIncompatible,
      wakeChannels,
      refreshTickets,
    };
  }

  it('runs the resync re-reads and stream health from the channel when the legacy stream is off', async () => {
    const t = owner({ legacy: false });
    expect(streams.started).toEqual([]);
    t.socket(0).open();
    await t.settle();
    expect(t.health).toEqual([true]);
    expect(t.refreshPermissions).toHaveBeenCalledTimes(1);
    // Opening the project already read its drive connections; only a reconnect reads them again.
    expect(t.refreshDriveConnections).not.toHaveBeenCalled();
    expect(t.retryIncompatible).not.toHaveBeenCalled();
    t.socket(0).drop();
    await t.settle();
    expect(t.health).toEqual([true, false]);
    await t.retry();
    t.socket(1).open();
    await t.settle();
    expect(t.health).toEqual([true, false, true]);
    expect(t.refreshPermissions).toHaveBeenCalledTimes(2);
    expect(t.refreshDriveConnections).toHaveBeenCalledTimes(1);
    // HS2-WY8QZX: the project's own stream reconnected, so mismatched channels get one more attempt.
    expect(t.retryIncompatible).toHaveBeenCalledWith('/api/a');
    t.controller.dispose();
    // A stopped project no longer follows its channel's lifecycle.
    t.socket(1).drop();
    await t.settle();
    expect(t.health).toEqual([true, false, true]);
  });

  it('rechecks the session once per failing streak, and reopens a lost project session', async () => {
    const t = owner({ legacy: false, id: remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'far-ab12cd') });
    t.socket(0).open();
    await t.settle();
    // Opening the tab already read its session.
    expect(t.remoteSessionChanged).not.toHaveBeenCalled();
    t.socket(0).drop();
    await t.settle();
    await t.retry();
    t.socket(1).drop();
    await t.settle();
    await t.retry();
    t.socket(2).drop();
    await t.settle();
    // Three failures in one streak read the session once.
    expect(t.remoteSessionChanged).toHaveBeenCalledTimes(1);
    expect(t.browserGrantsResync).toHaveBeenCalledTimes(1);
    expect(t.projectSessionLost).not.toHaveBeenCalled();
    // Two refused sockets move the channel to its long poll, whose 404 names a lost session.
    await t.retry();
    defined(t.polls[0]).reject(new Error(PROJECT_SESSION_LOST_MESSAGE));
    await t.settle();
    expect(t.projectSessionLost).toHaveBeenCalledTimes(1);
    expect(t.remoteSessionChanged).toHaveBeenCalledTimes(1);
    t.controller.dispose();
  });

  it('wakes the project channels and retries mismatched ones only without the legacy stream', () => {
    const channelOnly = owner({ legacy: false });
    channelOnly.controller.wakeProjectChangeStream('a');
    expect(channelOnly.wakeChannels).toHaveBeenCalledWith('/api/a');
    expect(channelOnly.retryIncompatible).toHaveBeenCalledWith('/api/a');
    channelOnly.controller.dispose();
    const legacy = owner({ legacy: true });
    legacy.controller.wakeProjectChangeStream();
    // The channels keep their own backoff while the legacy stream runs.
    expect(legacy.wakeChannels).not.toHaveBeenCalled();
    expect(legacy.retryIncompatible).not.toHaveBeenCalled();
    legacy.controller.dispose();
  });

  it('leaves the lifecycle to the legacy stream while it runs', async () => {
    const t = owner({ legacy: true });
    expect(streams.started).toEqual(['/api/a']);
    t.socket(0).open();
    await t.settle();
    t.socket(0).drop();
    await t.settle();
    expect(t.health).toEqual([]);
    expect(t.refreshPermissions).not.toHaveBeenCalled();
    expect(t.browserGrantsResync).not.toHaveBeenCalled();
    await defined(streams.onResync.get('/api/a'))('initial', 1);
    expect(t.health).toEqual([true]);
    expect(t.refreshPermissions).toHaveBeenCalledTimes(1);
    defined(streams.onError.get('/api/a'))(new Error(PROJECT_SESSION_LOST_MESSAGE));
    expect(t.projectSessionLost).toHaveBeenCalledTimes(1);
    t.controller.dispose();
  });

  // HS2-X5ARXN: the handshake-gap check of HS2-SQKJYG, from the tickets channel's ring watermark.
  const gapChange = (cursor: number, kind = 'created') => ({
    kind,
    store: 's',
    id: `G${cursor}`,
    slug: `SYN-${cursor}`,
    cursor,
    epoch: 'R1',
  });
  function stubPolls(reply: (url: string) => unknown) {
    const urls: string[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (input: string) => {
        urls.push(input);
        return new Response(JSON.stringify(reply(input)), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }),
    );
    return urls;
  }
  const ringReply = (events: unknown[]) => ({
    protocol: 1,
    epoch: 'C1',
    seq: 3,
    reset: false,
    events: events.map((data, index) => ({ seq: index + 1, topic: 'store:s', data })),
    latest: [],
    checkout_scope: 'a',
    change_ring: { epoch: 'R1', cursor: 6 },
  });

  it('HS2-X5ARXN replays a read gap from the channel without the legacy stream, once, never idle', async () => {
    const urls = stubPolls(() => ringReply([gapChange(4)]));
    ticketReadCursors.note('/api/a', 3);
    const t = owner({ legacy: false });
    t.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 5 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls).toHaveLength(1);
    const replay = new URL(defined(urls[0]), 'http://localhost');
    expect(replay.pathname).toBe('/api/a/rt/tickets/poll');
    expect(Object.fromEntries(replay.searchParams)).toMatchObject({
      protocol: '1',
      topic: 'store:*',
      ring_epoch: 'R1',
      ring_after: '3',
      wait_ms: '0',
    });
    expect(t.refreshTickets).toHaveBeenCalledTimes(1);
    // Reads at or after the watermark, idle time and a reconnect (which resumes the channel cursor)
    // replay nothing more.
    ticketReadCursors.note('/api/a', 5);
    t.socket(0).drop();
    await t.settle();
    await t.retry();
    t.socket(1).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 9 } });
    ticketReadCursors.note('/api/a', 7);
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(urls).toHaveLength(1);
    expect(t.refreshTickets).toHaveBeenCalledTimes(1);
    t.controller.dispose();
  });

  it('HS2-X5ARXN an idle start costs nothing, a gap without a ticket change reads nothing', async () => {
    const urls = stubPolls(() => ringReply([gapChange(6, 'jobs_changed')]));
    ticketReadCursors.note('/api/a', 5);
    const idle = owner({ legacy: false });
    idle.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 5 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls).toEqual([]);
    expect(idle.refreshTickets).not.toHaveBeenCalled();
    idle.controller.dispose();
    ticketReadCursors.note('/api/a', 5);
    const quiet = owner({ legacy: false });
    quiet.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 6 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls).toHaveLength(1);
    expect(quiet.refreshTickets).not.toHaveBeenCalled();
    quiet.controller.dispose();
  });

  it('HS2-TRRA7H applies every other change in a replayed gap through its handler, in both modes, once', async () => {
    const registryChange = { ...gapChange(4, 'group_registry_changed'), store: 'a', id: 'a', slug: '' };
    // Without the legacy stream, the channel's ring replay holds the rename.
    const channelUrls = stubPolls(() => ringReply([registryChange]));
    ticketReadCursors.note('/api/a', 3);
    const reloadTicketGroups = vi.fn<(target: Project) => Promise<undefined>>(async () => undefined);
    const channel = owner({ legacy: false, extra: { reloadTicketGroups } });
    channel.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 5 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(channelUrls).toHaveLength(1);
    expect(reloadTicketGroups.mock.calls.map(([target]) => target.id)).toEqual(['a']);
    // A registry change is no ticket change: the ticket collection is not read again.
    expect(channel.refreshTickets).not.toHaveBeenCalled();
    // The same position delivered live afterwards is already claimed in the shared ledger.
    channel.socket(0).onmessage?.({
      data: JSON.stringify({ type: 'event', seq: 4, topic: 'store:a', data: registryChange }),
    } as MessageEvent);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(reloadTicketGroups).toHaveBeenCalledTimes(1);
    channel.controller.dispose();
    // With the legacy stream, its `/ws/poll` replay holds the rename.
    const legacyUrls = stubPolls(() => ({ cursor: 5, epoch: 'R1', events: [registryChange], overflow: false }));
    ticketReadCursors.note('/api/a', 3);
    const reloadLegacy = vi.fn(async () => undefined);
    const legacy = owner({ legacy: true, extra: { reloadTicketGroups: reloadLegacy } });
    await defined(streams.onResync.get('/api/a'))('initial', 5);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(legacyUrls.map((url) => url.replace(/&client=.*/u, ''))).toEqual(['/api/a/ws/poll?timeout_ms=0&since=3']);
    expect(reloadLegacy).toHaveBeenCalledTimes(1);
    expect(legacy.refreshTickets).not.toHaveBeenCalled();
    legacy.controller.dispose();
  });

  it('HS2-X5ARXN reconciles once when the channel names no ring watermark or cannot replay the span', async () => {
    const urls = stubPolls(() => ({ ...ringReply([]), reset: true }));
    ticketReadCursors.note('/api/a', 3);
    const unnamed = owner({ legacy: false });
    unnamed.socket(0).open({ checkout_scope: 'a' });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls).toEqual([]);
    expect(unnamed.refreshTickets).toHaveBeenCalledTimes(1);
    unnamed.controller.dispose();
    ticketReadCursors.note('/api/a', 3);
    const evicted = owner({ legacy: false });
    evicted.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 5 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls).toHaveLength(1);
    expect(evicted.refreshTickets).toHaveBeenCalledTimes(1);
    evicted.controller.dispose();
  });

  it('HS2-X5ARXN keeps the legacy replay while the legacy stream runs, without reconciling a change twice', async () => {
    const urls = stubPolls(() => ({ cursor: 5, epoch: 'R1', events: [gapChange(4)], overflow: false }));
    ticketReadCursors.note('/api/a', 3);
    const t = owner({ legacy: true });
    t.socket(0).open({ checkout_scope: 'a', change_ring: { epoch: 'R1', cursor: 3 } });
    // The channel delivered the change first; the legacy gap replay then finds nothing new.
    t.socket(0).onmessage?.({
      data: JSON.stringify({ type: 'event', seq: 1, topic: 'store:s', data: gapChange(4) }),
    } as MessageEvent);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(t.refreshTickets).toHaveBeenCalledTimes(1);
    await defined(streams.onResync.get('/api/a'))('initial', 5);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(urls.map((url) => url.replace(/&client=.*/u, ''))).toEqual(['/api/a/ws/poll?timeout_ms=0&since=3']);
    expect(t.refreshTickets).toHaveBeenCalledTimes(1);
    t.controller.dispose();
  });
});
