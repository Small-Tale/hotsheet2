import type { Signal } from 'kerfjs';

import { applyConversationEvent } from '../ai-conversation';
import { ticketHighlight } from '../announcer-highlight';
import {
  type ActivityEvent,
  Api,
  CHANGE_STREAM_CLIENT_ID,
  type ChangeEvent,
  type PollResponse,
  type TurnStreamEnvelope,
} from '../api';
import { changeMuxTarget, createChangePollMultiplexers } from '../change-poll-mux';
import { createHandshakeGapReconciler, ticketReadCursors } from '../change-read-gap';
import {
  CHANGE_STREAM_HEARTBEAT_IDLE_MS,
  CHANGE_STREAM_HEARTBEAT_INTERVAL_MS,
  CHANGE_STREAM_HEARTBEAT_TYPE,
} from '../change-stream-protocol';
import { type ChangeStreamWorkerLike, createChangeStreamWorkerHost } from '../change-stream-worker-host';
import { createChangeWebSocketMultiplexers } from '../change-ws-mux';
import { noteHostClientBuild } from '../client-update-notice';
import type { ProjectTabBarMode } from '../components/project-tab-bar';
import { followHostLatestChanges } from '../host-channel-changes';
import { followHostConversation } from '../host-conversation';
import type { HostHealthResource, ProviderUsageResource } from '../host-health-resource';
import { followHostPermissions, isPermissionChange } from '../host-permissions';
import type { Project } from '../interactions/types';
import { isRecord } from '../json-value';
import type { LiveStateStore } from '../live-state';
import type { LocalTicketChangeAcknowledgements } from '../local-ticket-changes';
import { machinePermissionKey, parsePermissionResolution, permissionMachineScope } from '../permission-notifications';
import {
  containsAutomationChange,
  containsGroupRegistrySyncChange,
  containsMilestoneRegistrySyncChange,
  containsMilestoneRiskChange,
  containsMilestonesChange,
  containsOrchestrationChange,
  containsRepositoryChange,
  containsRepositorySizeChange,
  containsTicketChange,
  containsTicketStoreSyncChange,
  createProjectChangeConsumer,
  createProjectChangeWake,
  type ProjectChangeResync,
  type ProjectChangeSink,
  type ProjectChangeStreamOptions,
  startProjectChangeStream,
} from '../project-change-poll';
import { createProjectChangeRefresh } from '../project-change-refresh';
import { followProjectChannelLifecycle } from '../project-channel-lifecycle';
import { isProjectSessionLost } from '../project-session-recovery';
import { RealtimeChannel, type RealtimeSocket } from '../realtime-channel';
import type { RealtimeChannels } from '../realtime-channels';
import { type RealtimePollSlots, withRealtimePollSlots } from '../realtime-poll-slots';
import { HOST_NOTIFICATIONS_TOPIC, type RealtimeChangeRing } from '../realtime-protocol';
import type { createRefreshBarrier } from '../refresh-barrier';
import type { RemoteHostHealth, RemoteProviderUsage } from '../remote-host-health';
import type { RemoteLiveStates } from '../remote-live-states';
import { isRemoteProjectId, parseRemoteProjectId } from '../remote-projects/identity';
import { remoteSessionMayHaveChanged } from '../remote-session-access';
import { type ServerClocks, serverClocks } from '../server-clock';
import { parsePollResponse } from '../server-response-parsers';
import { createTerminalControl } from '../terminal-control';
import {
  type ChangeCursorLedger,
  createChangeCursorLedger,
  followTicketsChannel,
  legacyChannelFilter,
  ringReplayPage,
  TICKETS_STORE_EVENTS_TOPIC,
} from '../tickets-channel-changes';
import type { createDriveConversationsController } from './drive-conversations';
import type { createPermissionsController } from './permissions';
import type { createTerminalNamesController } from './terminal-names';

type DriveConversations = ReturnType<typeof createDriveConversationsController>;

/** Project-owned inbox signals stay active while the document or tab is hidden. */
function followHostNotifications(channel: RealtimeChannel, refresh: (ids?: readonly string[]) => void) {
  const healthy = () =>
    channel.topicAvailable(HOST_NOTIFICATIONS_TOPIC) === true &&
    (channel.status === 'open' || channel.status === 'polling');
  let subscribed = false;
  const unwatch = channel.onStatus(() => {
    subscribed = healthy();
    if (subscribed) refresh();
  });
  const unfollow = channel.subscribe(HOST_NOTIFICATIONS_TOPIC, {
    onEvent({ data }) {
      if (!healthy() || !isRecord(data) || typeof data.id !== 'string') return;
      if (data.kind !== 'notification' && data.kind !== 'notification_acknowledged') return;
      // On an already open socket, the first scoped event proves that the subscription arrived.
      subscribed = true;
      refresh(data.kind === 'notification' ? [data.id] : []);
    },
    onReset() {
      if (healthy()) refresh();
    },
  });
  return {
    usingHost: () => subscribed && healthy(),
    stop() {
      unwatch();
      unfollow();
    },
  };
}

/** Live application bindings the per-project change streams drive (HS2-3JGWTV). */
export interface ProjectChangeStreamsDependencies {
  projects: Signal<Project[]>;
  project: () => Project | undefined;
  shellMode: Signal<ProjectTabBarMode>;
  statsProjectId: Signal<string | undefined>;
  localTicketMutationBarrier: ReturnType<typeof createRefreshBarrier>;
  localTicketChangeAcknowledgements: LocalTicketChangeAcknowledgements;
  projectTabRefresh: { request: (current: Project) => Promise<unknown> };
  turnStreamEvents: (response: PollResponse) => Iterable<unknown>;
  conversationPersistence: DriveConversations['conversationPersistence'];
  updateConversation: DriveConversations['updateConversation'];
  /** Adds an activity to its conversation, or holds it until its connection is read (HS2-SX3DDS). */
  deliverConversationActivity: DriveConversations['deliverConversationActivity'];
  refreshDriveConnections: DriveConversations['refreshDriveConnections'];
  refreshPermissions: ReturnType<typeof createPermissionsController>['refreshPermissions'];
  /** Refresh only the selected checkout-qualified advisory status after an invalidation or resync. */
  refreshAdvisoryClaim?: (project: Project, connection?: string, nativeId?: string) => Promise<unknown>;
  serverResolvedPermission: ReturnType<typeof createPermissionsController>['serverResolvedPermission'];
  permissionRulesChanged: ReturnType<typeof createPermissionsController>['permissionRulesChanged'];
  applyTerminalRenamed: ReturnType<typeof createTerminalNamesController>['applyTerminalRenamed'];
  refreshTerminalDashboard: (quiet?: boolean, targetProject?: Project) => Promise<unknown>;
  refreshProviderOutbox: (current: Project) => Promise<unknown>;
  refreshCommands: (current?: Project) => Promise<unknown>;
  refreshCustomViews: (current?: Project) => Promise<unknown>;
  refreshRepositoryStatus: () => Promise<unknown>;
  loadConfidenceReport: (target: Project) => Promise<unknown>;
  /** HS2-QYXMM7: reload an open Statistics phase report for its current range. */
  loadPhaseReport?: (target: Project) => Promise<unknown>;
  loadAnalytics?: (target: Project) => Promise<unknown>;
  refreshClientNotifications?: (target: Project, announcedIds?: readonly string[]) => Promise<unknown>;
  removeClientNotifications?: (projectId: string) => void;
  /** HS2-RH6AJ3: the open driven chats' context readings. */
  driveContext?: {
    applyEvents(projectId: string, events: readonly ChangeEvent[]): Promise<void> | undefined;
    resync(projectId: string): Promise<void>;
  };
  /** HS2-NAR3Y0: launch availability of projects showing a blocked chat or a limit halt. */
  launchAvailability?: {
    applyEvents(projectId: string, events: readonly ChangeEvent[]): Promise<void> | undefined;
    resync(projectId: string): Promise<void> | undefined;
  };
  jobs?: {
    resync(project: Project): Promise<void> | undefined;
    events(project: Project, events: readonly ChangeEvent[]): Promise<void> | undefined;
    drop(projectId: string): void;
  };
  onActivity?: (project: Project, storeId: string, activity: ActivityEvent) => void;
  /**
   * Take a turn event that belongs to a private one-shot connection, such as Add to Group ›
   * Automatic (HS2-4C32A0); a claimed event never reaches a conversation.
   */
  claimTurnEvent?: (envelope: TurnStreamEnvelope) => boolean;
  /** Re-measure a project's repositories after the server announces a size-limit crossing (HS2-KKFEY5). */
  loadRepositorySize: (target: Project) => Promise<unknown>;
  /** Reload a project's ticket-store sync health after a `ticket_store_sync` event (HS2-ADHFKZ). */
  loadTicketStoreSync?: (target: Project) => Promise<unknown>;
  refreshMilestoneRegistry?: (target: Project) => void;
  /** Reread a project's group list and registry status after a `group_registry_sync` event (HS2-1CWD0H). */
  reloadTicketGroups?: (target: Project) => Promise<unknown>;
  /** Reread visible milestone or deadline state on checkout invalidation or stream resync (HS2-S39PG2). */
  milestonesChanged?: (target: Project) => void;
  /** Reread Settings › Automation, when it shows, after its settings change or the stream resyncs (HS2-PV2F9H). */
  automationChanged?: (target: Project) => void;
  /** Reread an open milestone workspace when a local orchestration gate changes (HS2-FVRRQ4). */
  milestoneRiskChanged?: (target: Project) => void;
  /**
   * HS2-W27N1D: the project's orchestration changed (`orchestration_changed`), a session an
   * orchestrator started changed (`orchestration_session`), or the stream resynchronized. Settings
   * reads what it shows again; nothing is polled.
   */
  orchestrationChanged?: (target: Project) => void;
  providerQueue?: {
    events(projectId: string, events: readonly ChangeEvent[]): void;
    resync(projectId: string): void;
  };
  /**
   * Per-store live state for glance surfaces (HS2-JTTQMY): `live_state` events apply to it,
   * and each stream resync re-reads `GET /live-state` once. No timer reads it.
   */
  liveStates?: LiveStateStore;
  /**
   * Live state of cross-server project tabs (HS2-4R99XY): a remote project's `live_state` events and
   * `/live-state` resync feed its own store here, never the local `liveStates`.
   */
  remoteLiveStates?: Pick<RemoteLiveStates, 'storeFor' | 'drop'>;
  /**
   * The server host's health (HS2-NS0AYR): `host_health` events trigger one coalesced re-read and
   * each stream resync re-reads it. No timer reads it.
   */
  hostHealth?: Pick<HostHealthResource, 'applyEvents' | 'resync'>;
  /**
   * Host health of cross-server project tabs (HS2-K4DY5G): a remote project's `host_health` events and
   * resync feed its own server's resource here, never the local `hostHealth`.
   */
  remoteHostHealth?: Pick<RemoteHostHealth, 'resourceFor' | 'drop'>;
  /** HS2-DWH09K: the host's AI provider allowances, read on `provider_usage` events and each resync. */
  providerUsage?: Pick<ProviderUsageResource, 'applyEvents' | 'resync'>;
  /** A remote project's own server's allowances, as for `remoteHostHealth`. */
  remoteProviderUsage?: Pick<RemoteProviderUsage, 'resourceFor' | 'drop'>;
  /**
   * Machine-wide standby settings (HS2-A5BTTK): `standby_settings` events trigger one coalesced
   * re-read and each stream resync re-reads them. No timer reads them.
   */
  standbySettings?: {
    applyEvents: (events: readonly ChangeEvent[]) => Promise<void> | undefined;
    resync: () => Promise<void>;
  };
  /**
   * Machine-wide feature-area choices (HS2-3GJZGG): `feature_settings` events trigger one coalesced
   * re-read and each stream resync re-reads them. No timer reads them.
   */
  featureSettings?: {
    applyEvents: (events: readonly ChangeEvent[]) => Promise<void> | undefined;
    resync: () => Promise<void>;
  };
  /**
   * This page's browser-session grants on a remote-mode host (HS2-A3TDNH): `browser_grants` events
   * trigger one coalesced re-read of `/remote-auth/me` and each stream resync re-reads it. No timer reads it.
   */
  browserGrants?: {
    applyEvents: (events: readonly ChangeEvent[]) => Promise<void> | undefined;
    resync: () => Promise<void>;
  };
  /**
   * Pairing requests waiting for this host's approval (HS2-BZHMEV): `pairing_requests` events, which
   * reach only device managers, trigger one coalesced re-read and each stream resync re-reads them. No
   * timer reads them.
   */
  pairingRequests?: {
    applyEvents: (events: readonly ChangeEvent[]) => Promise<void> | undefined;
    resync: () => Promise<void>;
  };
  /**
   * A remote tab's server may have changed this computer's session there (HS2-X8E1M2): its
   * `browser_grants` events, each resync after the first, and the first failure of each failing
   * streak (HS2-F7FARH) ask the runtime to re-read that server's session. No timer asks.
   */
  remoteSessionChanged?: (projectId: string) => void;
  /** Stats' Overnight timeline (HS2-9AN4DN): each stream resync re-reads the recorded history once. */
  liveHistory?: { resync: () => Promise<void> };
  /**
   * A project's change stream (re)established continuity or delivered (`true`), failed or dropped
   * (`false`), or was stopped (`undefined`). Standby's freshness line reads it (HS2-EQVZTZ).
   */
  onStreamHealth?: (projectId: string, live: boolean | undefined) => void;
  /** Opens a channel socket by its direct URL, sharing a browser socket where it can (HS2-BR87BQ). */
  openChannelSocket?: (url: string) => RealtimeSocket;
  /** The origin's shared direct-poll slots, which channel long polls take (HS2-BR87BQ). */
  channelPollSlots?: RealtimePollSlots;
  realtimeChannels?: Pick<RealtimeChannels, 'retryIncompatible' | 'close'> &
    Partial<Pick<RealtimeChannels, 'get' | 'wake'>>;
  /**
   * A project's stream found no session for it on the host, which a host restart empties
   * (HS2-6DPA11). The runtime reopens the project (a local root, or a remote-binding checkout through
   * the host's reviewed remote open, HS2-NEABX6) and wakes the stream.
   */
  projectSessionLost?: (project: Project) => void;
  /**
   * Run every project's transport in the shared change-stream worker (HS2-SH9179). Off by default;
   * defaults to the `hotsheet.change-stream-worker` local setting. The main-thread stream remains
   * the fallback whenever the worker is disabled, unavailable, version-skewed, or crash-looping.
   */
  useChangeStreamWorker?: boolean;
  /** Injected for tests; defaults to the bundled module worker. */
  createChangeStreamWorker?: () => ChangeStreamWorkerLike | undefined;
  /**
   * Run each project's legacy change stream (`/ws/sync`, `/ws/poll`), which owns the stream lifecycle
   * while it runs. Off, the project's checkout-scoped tickets channel owns it instead (HS2-00JF6R).
   * Defaults to the `hotsheet.legacy-change-stream` local setting, on unless it is `false`; HS2-AD0BXV
   * removes the legacy stream and this switch together.
   */
  useLegacyChangeStream?: boolean;
  /** Server-clock estimate fed by stamped turn events (HS2-GA5ASE); defaults to the shared one. */
  serverClocks?: ServerClocks;
}

/**
 * Development builds only: how long the change-stream worker may take to report ready before the
 * host falls back to main-thread streams (HS2-5598QK). Vite compiles the worker's module graph on
 * demand, which under heavy parallel test load can exceed the 2 s a bundled worker needs, so
 * worker-mode browser tests set this explicitly. Production builds ignore it.
 */
export const CHANGE_STREAM_WORKER_READY_TIMEOUT_SETTING = 'hotsheet.change-stream-worker-ready-timeout-ms';

/** Local setting that opts this browser into the shared change-stream worker (HS2-SH9179). */
export const CHANGE_STREAM_WORKER_SETTING = 'hotsheet.change-stream-worker';
export const CHANGE_STREAM_SHARED_WORKER_SETTING = 'hotsheet.change-stream-shared-worker';
/** Local setting that turns the legacy change stream off, so the channels own the lifecycle (HS2-00JF6R). */
export const LEGACY_CHANGE_STREAM_SETTING = 'hotsheet.legacy-change-stream';

/**
 * Keep a stream handler's own failure out of the transport's `onError`, which reports only a
 * dropped or failed connection (standby's freshness, HS2-EQVZTZ). Handler failures were never
 * reported before that hook existed, so containing them keeps their behavior.
 */
function contained<A extends unknown[]>(handler: (...args: A) => Promise<void>): (...args: A) => Promise<void> {
  return async (...args) => {
    try {
      await handler(...args);
    } catch {
      // Each handler's own refresh reports or retries its failure; the stream itself is healthy.
    }
  };
}

export function changeStreamWorkerEnabled(): boolean {
  try {
    return localStorage.getItem(CHANGE_STREAM_WORKER_SETTING) === 'true';
  } catch {
    return false;
  }
}

/** Whether this browser runs the legacy change stream; only an explicit `false` turns it off (HS2-00JF6R). */
export function legacyChangeStreamEnabled(): boolean {
  try {
    return localStorage.getItem(LEGACY_CHANGE_STREAM_SETTING) !== 'false';
  } catch {
    return true;
  }
}

/** Opt a worker-enabled tab out of cross-tab sharing for diagnosis or an incompatible context. */
export function changeStreamSharedWorkerEnabled(): boolean {
  try {
    return localStorage.getItem(CHANGE_STREAM_SHARED_WORKER_SETTING) !== 'false';
  } catch {
    return true;
  }
}

/** The worker ready timeout a development build was told to use, or undefined for the default (HS2-5598QK). */
export function changeStreamWorkerReadyTimeoutMs(development = import.meta.env.DEV): number | undefined {
  if (!development) return undefined;
  try {
    const value = Number(localStorage.getItem(CHANGE_STREAM_WORKER_READY_TIMEOUT_SETTING) ?? '');
    return Number.isSafeInteger(value) && value > 0 ? value : undefined;
  } catch {
    return undefined;
  }
}

/** The page side of the shared change stream (HS2-NP7R42): heartbeat, lease timeout and pagehide disposal. */
export const createBundledChangeStreamWorker = (): ChangeStreamWorkerLike | undefined => {
  if (changeStreamSharedWorkerEnabled() && typeof SharedWorker !== 'undefined') {
    try {
      const shared = new SharedWorker(new URL('../change-stream.shared-worker.ts', import.meta.url), {
        type: 'module',
        name: 'hotsheet-change-stream',
      });
      shared.port.start();
      let lastHeartbeat = Date.now();
      let stopped = false;
      const errors = new Set<(event: Event) => void>();
      shared.port.addEventListener('message', (event) => {
        if ((event.data as { type?: unknown } | null)?.type === CHANGE_STREAM_HEARTBEAT_TYPE)
          lastHeartbeat = Date.now();
      });
      const heartbeat = globalThis.setInterval(() => {
        if (Date.now() - lastHeartbeat > CHANGE_STREAM_HEARTBEAT_IDLE_MS) {
          for (const listener of errors) listener(new Event('error', { cancelable: true }));
          return;
        }
        shared.port.postMessage({ type: CHANGE_STREAM_HEARTBEAT_TYPE });
      }, CHANGE_STREAM_HEARTBEAT_INTERVAL_MS);
      const terminate = () => {
        if (stopped) return;
        stopped = true;
        globalThis.clearInterval(heartbeat);
        window.removeEventListener('pagehide', onPageHide);
        shared.port.postMessage({ type: 'dispose' });
        shared.port.close();
      };
      const onPageHide = (event: PageTransitionEvent) => {
        if (!event.persisted) terminate();
      };
      window.addEventListener('pagehide', onPageHide);
      return {
        postMessage: (message) => {
          shared.port.postMessage(message);
        },
        addEventListener: (type, listener) => {
          if (type === 'error') {
            errors.add(listener);
            shared.addEventListener('error', listener);
          } else shared.port.addEventListener(type, listener);
        },
        terminate,
      };
    } catch {
      // Older WebKit/Tauri contexts may expose SharedWorker but refuse a module worker.
    }
  }
  return typeof Worker === 'undefined'
    ? undefined
    : new Worker(new URL('../change-stream.worker.ts', import.meta.url), {
        type: 'module',
        name: 'hotsheet-change-stream',
      });
};

/**
 * Owns one live change stream per open project (WebSocket or long poll, never a polling timer)
 * plus the debounced repository refresh each stream schedules. `syncProjectChangeStreams`
 * starts streams for newly open projects and stops those of closed projects. Extracted from
 * the application runtime without behavior changes (HS2-3JGWTV).
 */
export function createProjectChangeStreamsController(dependencies: ProjectChangeStreamsDependencies) {
  const {
    projects,
    project,
    shellMode,
    statsProjectId,
    localTicketMutationBarrier,
    localTicketChangeAcknowledgements,
    projectTabRefresh,
    turnStreamEvents,
    conversationPersistence,
    updateConversation,
    deliverConversationActivity,
    refreshDriveConnections,
    refreshPermissions,
    refreshAdvisoryClaim,
    serverResolvedPermission,
    permissionRulesChanged,
    applyTerminalRenamed,
    refreshTerminalDashboard,
    refreshProviderOutbox,
    refreshCommands,
    refreshCustomViews,
    refreshRepositoryStatus,
    loadConfidenceReport,
    loadAnalytics,
    refreshClientNotifications,
    removeClientNotifications,
    onActivity,
    claimTurnEvent,
    loadRepositorySize,
    loadTicketStoreSync,
    orchestrationChanged,
    providerQueue,
    reloadTicketGroups,
    milestonesChanged,
    automationChanged,
    milestoneRiskChanged,
    liveStates,
    remoteLiveStates,
    hostHealth,
    remoteHostHealth,
    providerUsage,
    remoteProviderUsage,
    jobs,
    driveContext,
    launchAvailability,
    standbySettings,
    featureSettings,
    browserGrants,
    pairingRequests,
    remoteSessionChanged,
    liveHistory,
    onStreamHealth,
    realtimeChannels,
    projectSessionLost,
  } = dependencies;
  const projectChangeStreams = new Map<string, () => void>();
  const refreshTerminalControl = contained(async (target: Project) => {
    await refreshTerminalDashboard(true, target);
  });
  /** Each open project's change-ring ledger, shared by its channels and its legacy stream (HS2-44YMZ1). */
  const changeLedgers = new Map<string, ChangeCursorLedger>();
  const terminalControl = createTerminalControl(
    (apiPath) => {
      const api = new Api(apiPath, '', { trackBusy: false });
      return new RealtimeChannel({
        channel: 'terminal',
        openSocket: () => {
          const url = api.realtimeWebSocketUrl('terminal');
          return dependencies.openChannelSocket ? dependencies.openChannelSocket(url) : new WebSocket(url);
        },
        poll: dependencies.channelPollSlots
          ? withRealtimePollSlots(
              (channel, query, signal) => api.realtimePoll(channel, query, signal),
              dependencies.channelPollSlots,
            )
          : (channel, query, signal) => api.realtimePoll(channel, query, signal),
      });
    },
    (target: Project) => {
      void refreshTerminalControl(target);
    },
    // HS2-C47C43: a rename on the terminal channel applies once per project, sharing the
    // project's change ledger with the legacy stream's copy.
    (target: Project, change) => {
      if (changeLedgers.get(target.id)?.claim(change.epoch, change.cursor) !== true) return;
      applyTerminalRenamed(target, change.id, change.name);
    },
  );
  const hostPermissionsByProject = new Map<string, ReturnType<typeof followHostPermissions>>();
  /** Each open project's wake: a tab click or the network coming back retries a stream that is down (HS2-ZTAJ1R). */
  const streamWakes = new Map<string, () => void>();
  const ticketRefresh = createProjectChangeRefresh<Project>(
    (target) => {
      return projectTabRefresh.request(target);
    },
    (reason) => {
      console.error('Ticket change refresh failed', reason);
    },
  );
  const useWorker = dependencies.useChangeStreamWorker ?? changeStreamWorkerEnabled();
  const useLegacy = dependencies.useLegacyChangeStream ?? legacyChangeStreamEnabled();
  const clocks = dependencies.serverClocks ?? serverClocks;
  let workerHost: ReturnType<typeof createChangeStreamWorkerHost> | undefined;
  // Projects whose bridge advertises it share one change long-poll per origin (HS2-6W1NNF),
  // on the main thread and in the worker alike.
  const multiplexerFor = createChangePollMultiplexers({ parse: parsePollResponse });
  const directPollerFor = createChangePollMultiplexers({ parse: parsePollResponse, directOnly: true });
  // The bridge announces the client build it serves on every (re)subscription (HS2-KPJWBK).
  const webSocketMultiplexerFor = createChangeWebSocketMultiplexers(undefined, noteHostClientBuild);
  const changeMuxUrl = (current: Project): string | undefined =>
    current.changeMuxPath ? new URL(current.changeMuxPath, location.href).href : undefined;
  const readyTimeout = () => {
    const readyTimeoutMs = changeStreamWorkerReadyTimeoutMs();
    return readyTimeoutMs === undefined ? {} : { readyTimeoutMs };
  };
  const startStream = (current: Project, directOptions: ProjectChangeStreamOptions): (() => void) => {
    const muxUrl = changeMuxUrl(current);
    const project = changeMuxTarget(current.apiPath, '')?.project ?? current.id;
    const streamOptions: ProjectChangeStreamOptions = muxUrl
      ? {
          ...directOptions,
          client: multiplexerFor(muxUrl, CHANGE_STREAM_CLIENT_ID).client(project, directOptions.client),
          openWebSocket: (url: string) =>
            webSocketMultiplexerFor(muxUrl, CHANGE_STREAM_CLIENT_ID).open(current.id, url, CHANGE_STREAM_CLIENT_ID),
        }
      : {
          ...directOptions,
          client: directPollerFor(
            new URL(current.apiPath, typeof location === 'undefined' ? 'http://localhost' : location.href).origin,
            CHANGE_STREAM_CLIENT_ID,
          ).client(project, directOptions.client),
        };
    if (!useWorker) return startProjectChangeStream(streamOptions);
    workerHost ??= createChangeStreamWorkerHost({
      createWorker: dependencies.createChangeStreamWorker ?? createBundledChangeStreamWorker,
      clientId: CHANGE_STREAM_CLIENT_ID,
      ...readyTimeout(),
      // The worker owns the bridge socket, so it relays the announced build (HS2-WHW3M1).
      onClientBuild: noteHostClientBuild,
    });
    const api = new Api(current.apiPath);
    return workerHost.start(current.id, streamOptions, {
      apiUrl: new URL(current.apiPath, location.href).href.replace(/\/$/u, ''),
      webSocketUrl: api.changeWebSocketUrl(),
      ...(muxUrl ? { changeMuxUrl: muxUrl } : {}),
    });
  };
  const repositoryRefreshTimers = new Map<string, number>();
  let disposed = false;
  function scheduleRepositoryRefresh(current: Project) {
    if (disposed) return;
    const existing = repositoryRefreshTimers.get(current.id);
    if (existing !== undefined) window.clearTimeout(existing);
    repositoryRefreshTimers.set(
      current.id,
      window.setTimeout(() => {
        repositoryRefreshTimers.delete(current.id);
        if (project()?.id === current.id) void refreshRepositoryStatus();
      }, 180),
    );
  }
  function applyPermissionResolution(current: Project, event: { id: string; message?: string }) {
    const resolution = parsePermissionResolution(event.message);
    // An answer can clear the same request before or after it moves out of machine scope.
    serverResolvedPermission(`${current.id}:${event.id}`, resolution);
    serverResolvedPermission(machinePermissionKey(permissionMachineScope(current).id, event.id), resolution);
  }

  /**
   * Apply a batch's turn events and activity in order (HS2-SX3DDS rule 1). The host channel hands
   * them over one event at a time (HS2-5Z8HY5); the legacy change stream only until the host
   * channel is first reached, or while it speaks another protocol.
   */
  function applyConversation(current: Project, response: PollResponse) {
    const acceptedTurns = new Set(turnStreamEvents(response));
    for (const event of response.events) {
      if (
        event.kind === 'turn_event' &&
        event.turn &&
        acceptedTurns.has(event.turn) &&
        claimTurnEvent?.(event.turn) !== true
      ) {
        // Each stamped event also samples the server's clock for remote clients (HS2-GA5ASE).
        clocks.observe(current.id, event.turn.at_ms);
        updateConversation(
          event.turn.connection_id,
          (state) =>
            applyConversationEvent(state, event.turn!.event, event.turn!.turn_id, event.turn, clocks.now(current.id)),
          event.turn.event.type !== 'done',
        );
        if (event.turn.event.type === 'done') void conversationPersistence.flush();
      }
      if (event.kind === 'activity' && event.activity) {
        const activity = event.activity;
        onActivity?.(current, event.store, activity);
        // A ticket highlight is the server's account of ticket writes, not a step of one
        // conversation's turn (HS2-G3HJZH).
        if (!ticketHighlight(activity)) deliverConversationActivity(current, activity);
      }
    }
  }

  /**
   * The permission events `current`'s stream applies: machine-scope, ambiguous and unowned
   * identities everywhere, and an exact open owner's only once, in that owner's stream.
   */
  function routedPermissionEvents(current: Project, events: readonly ChangeEvent[]): ChangeEvent[] {
    const machine = permissionMachineScope(current).id;
    return events.filter((event) => {
      if (!isPermissionChange(event.kind)) return false;
      const nativeCheckout =
        typeof event.store === 'string' && event.store.startsWith('checkout:')
          ? event.store.slice('checkout:'.length)
          : undefined;
      if (!nativeCheckout) return true;
      const owner = projects
        .peek()
        .find(
          (target) =>
            (parseRemoteProjectId(target.id)?.checkoutId ?? target.id) === nativeCheckout &&
            permissionMachineScope(target).id === machine,
        );
      const host = owner && hostPermissionsByProject.get(owner.id);
      if (!owner || !host?.isSupported()) return true;
      // The owner's legacy feed remains available during a host disconnect. Only that feed or
      // the scoped host channel should apply a stamped, exact-owner event.
      return owner.id === current.id && host.acceptLegacy(event);
    });
  }

  function syncProjectChangeStreams() {
    // A disposed runtime never reopens streams, even when a late startup restore calls in.
    if (disposed) return;
    const open = projects.value;
    const live = new Set(open.map((item) => item.id));
    terminalControl.sync(open);
    for (const [id, stop] of projectChangeStreams)
      if (!live.has(id)) {
        stop();
        projectChangeStreams.delete(id);
        ticketRefresh.cancel(id);
        removeClientNotifications?.(id);
        remoteLiveStates?.drop(id);
        remoteProviderUsage?.drop(id);
        jobs?.drop(id);
        onStreamHealth?.(id, undefined);
      }
    for (const [id, timer] of repositoryRefreshTimers)
      if (!live.has(id)) {
        window.clearTimeout(timer);
        repositoryRefreshTimers.delete(id);
      }
    for (const current of projects.value)
      if (!projectChangeStreams.has(current.id)) {
        const shouldRefresh = (response: PollResponse) =>
          containsTicketChange({
            ...response,
            events: localTicketChangeAcknowledgements.unacknowledged(current.id, response.events),
          });
        const refresh = contained(async () => {
          // The transport delivers individual WebSocket events. Scheduling without waiting
          // lets a dense sequence share one collection read per project (HS2-B5SJMJ).
          ticketRefresh.schedule(current);
          dependencies.refreshMilestoneRegistry?.(current);
          await refreshProviderOutbox(current);
          // Ticket changes can complete, reopen, or verify: keep an open calibration current.
          if (shellMode.peek() === 'stats' && statsProjectId.peek() === current.id) {
            await loadConfidenceReport(current);
            await dependencies.loadPhaseReport?.(current);
          }
          if (shellMode.peek() === 'stats' && (!statsProjectId.peek() || statsProjectId.peek() === current.id))
            await loadAnalytics?.(current);
        });
        // HS2-44YMZ1, HS2-C47C43: the checkout-scoped tickets channel, the host channel, Terminal
        // control's terminal channel and the legacy stream share one ledger of change-ring positions,
        // so each change applies once, from whichever transport delivers it first.
        const changeLedger = createChangeCursorLedger();
        changeLedgers.set(current.id, changeLedger);
        // A ticket read stamped before the first handshake may miss changes the stream never
        // delivers: replay only that gap, and reconcile only for a ticket change (HS2-SQKJYG). The
        // stream that owns the lifecycle owns the check: the legacy stream replays over `/ws/poll`;
        // without it, the scoped tickets channel names its ring watermark and replays the span itself
        // (HS2-X5ARXN). A replayed change another transport already applied is not reconciled again.
        // HS2-TRRA7H: every other change in the gap (a group rename, a registry publication state)
        // reaches its handler as if the stream had delivered it, since no stream delivers it later.
        let channelRing: RealtimeChangeRing | undefined;
        // Created with the change options below; a gap is only replayed after the first handshake.
        const gapConsumer: { current?: ProjectChangeSink } = {};
        const handshakeGap = createHandshakeGapReconciler({
          replay: async (since) => {
            const api = new Api(current.apiPath);
            if (useLegacy) return api.pollEvents(since, undefined, 0);
            // Only a named watermark starts a replay; a failed one reconciles as an overflow.
            const ring = channelRing;
            if (!ring) throw new Error('The tickets channel named no change-ring position.');
            return ringReplayPage(await api.ticketsRingReplay(ring.epoch, since), ring);
          },
          reconcile: async (page) => {
            if (!page.overflow) {
              await gapConsumer.current?.deliver(page, false);
              return;
            }
            await localTicketMutationBarrier.wait();
            await refresh();
          },
        });
        const unfollowTicketReads = ticketReadCursors.follow(current.apiPath, handshakeGap.read);
        // A remote tab's snapshots are the remote server's own: they never enter the local store.
        const projectLiveStore = isRemoteProjectId(current.id) ? remoteLiveStates?.storeFor(current.id) : liveStates;
        const projectHostHealth = isRemoteProjectId(current.id)
          ? remoteHostHealth?.resourceFor(current.id, () => new Api(current.apiPath))
          : hostHealth;
        const projectProviderUsage = isRemoteProjectId(current.id)
          ? remoteProviderUsage?.resourceFor(current.id, () => new Api(current.apiPath))
          : providerUsage;
        // HS2-SX3DDS: standby, feature settings, browser grants and pairing requests belong to this
        // host, and each keeps one cursor watermark for the page. A remote tab's events come from
        // another server whose cursors say nothing about this one's, so a higher remote cursor would
        // hide local events; only local streams feed them.
        const hostResources = isRemoteProjectId(current.id)
          ? []
          : [standbySettings, featureSettings, browserGrants, pairingRequests];
        const wake = createProjectChangeWake();
        // HS2-X8E1M2: a remote tab follows its server's view of this computer's session.
        const remoteSession = isRemoteProjectId(current.id) ? remoteSessionChanged : undefined;
        // A failure re-reads the session once per failing streak: the first failure after the stream
        // was live, and the first failure of a stream that never reached its handshake, which a session
        // revoked or expired between opening the tab and the stream's first request otherwise leaves on
        // a page whose retries all answer 401 (HS2-F7FARH). Retries in one streak read nothing more.
        let sessionRecheckDue = true;
        const refreshHostInbox =
          refreshClientNotifications &&
          contained(async (ids?: readonly string[]) => {
            await refreshClientNotifications(current, ids);
          });
        const notificationChannel = refreshHostInbox && realtimeChannels?.get?.(current.apiPath, 'host');
        const hostNotifications = notificationChannel
          ? followHostNotifications(notificationChannel, (ids) => {
              void refreshHostInbox(ids);
            })
          : undefined;
        const permissionChannel = realtimeChannels?.get?.(current.apiPath, 'host');
        const refreshHostPermissions = contained(() => refreshPermissions(current.id));
        const refreshHostPermissionTerminals = contained(async () => {
          await refreshTerminalDashboard(true, current);
        });
        const applyHostPermission = (event: { kind: string; id: string; message?: string }) => {
          if (event.kind === 'permission_resolved') applyPermissionResolution(current, event);
          if (event.kind === 'permission_rules_changed') {
            permissionRulesChanged(current.id);
          } else {
            void refreshHostPermissions();
            // HS2-XYSXVT: a visible ask proves the session's hook is live.
            if (event.kind === 'permission_asked') void refreshHostPermissionTerminals();
          }
        };
        const hostPermissions =
          permissionChannel &&
          followHostPermissions(
            permissionChannel,
            applyHostPermission,
            () => {
              permissionRulesChanged(current.id);
              void refreshHostPermissions();
              void refreshHostPermissionTerminals();
            },
            // HS2-5Z8HY5: machine-scope, ambiguous and unowned identities, routed as the legacy
            // stream's were; an exact open owner's copy is dropped by the shared cursor check.
            (nudge) => {
              for (const event of routedPermissionEvents(current, [
                { ...nudge, kind: nudge.kind as ChangeEvent['kind'], slug: '' },
              ]))
                applyHostPermission(event);
            },
          );
        if (hostPermissions) hostPermissionsByProject.set(current.id, hostPermissions);
        // HS2-5Z8HY5: turn events and activity, in publish order on the host channel only.
        const refreshConversations = contained(async () => {
          await refreshDriveConnections(current, false, true);
        });
        const hostConversation =
          permissionChannel &&
          followHostConversation(
            permissionChannel,
            (response) => {
              applyConversation(current, response);
            },
            // The server could not resume the cursor: re-read the connections the turns belong to.
            () => {
              void refreshConversations();
            },
          );
        // Event-driven state reconciles when the stream (re)establishes continuity rather than on a
        // polling timer (HS2-NKCXW4): permissions on every resync, drive connections only after an
        // outage or overflow (opening the project already loaded them). The legacy stream reports
        // continuity while it runs; without it, the tickets channel does (HS2-00JF6R).
        const resyncProject = async (reason: ProjectChangeResync) => {
          sessionRecheckDue = true;
          onStreamHealth?.(current.id, true);
          // HS2-WY8QZX: a reconnect of the project's own authenticated stream gives its mismatched
          // channels, and Terminal control's, one more attempt.
          if (reason === 'reconnect') realtimeChannels?.retryIncompatible(current.apiPath);
          if (reason === 'reconnect') terminalControl.streamReconnected(current);
          // Opening the tab already read the session; a later resync may have missed a grants event.
          if (reason !== 'initial') remoteSession?.(current.id);
          if (reason !== 'initial') orchestrationChanged?.(current);
          milestonesChanged?.(current);
          automationChanged?.(current);
          providerQueue?.resync(current.id);
          await Promise.all([
            jobs?.resync(current),
            refreshPermissions(current.id),
            ...(refreshAdvisoryClaim ? [refreshAdvisoryClaim(current)] : []),
            ...(refreshClientNotifications && !hostNotifications?.usingHost()
              ? [refreshClientNotifications(current)]
              : []),
            ...(projectLiveStore ? [projectLiveStore.resync(new Api(current.apiPath))] : []),
            ...(projectHostHealth ? [projectHostHealth.resync()] : []),
            ...(projectProviderUsage ? [projectProviderUsage.resync()] : []),
            ...hostResources.map((resource) => resource?.resync()),
            ...(liveHistory ? [liveHistory.resync()] : []),
            refreshTerminalDashboard(true, current),
            refreshProviderOutbox(current),
            ...(reason === 'initial' ? [] : [refreshDriveConnections(current, false, true)]),
            ...(reason === 'initial' || !driveContext ? [] : [driveContext.resync(current.id)]),
            ...(reason === 'initial' || !launchAvailability ? [] : [launchAvailability.resync(current.id)]),
          ]);
        };
        /** The project's stream failed or dropped; only its transport reports here, never a handler. */
        const streamFailed = (reason: unknown) => {
          onStreamHealth?.(current.id, false);
          if (isProjectSessionLost(reason)) projectSessionLost?.(current);
          // A stream that stops may have lost its session; retries in the same streak do not re-read.
          // That covers this page's own remote-mode session too: one that expired or was revoked
          // while open, even before the stream's first handshake, sends this page no event, so the
          // failure re-reads it once and an ended session shows its screen (HS2-HFEZ96, HS2-F7FARH).
          if (sessionRecheckDue) {
            remoteSession?.(current.id);
            void browserGrants?.resync();
          }
          sessionRecheckDue = false;
        };
        const changeOptions: ProjectChangeStreamOptions = {
          wake,
          client: new Api(current.apiPath),
          beforeRefresh: () => localTicketMutationBarrier.wait(),
          shouldRefresh,
          filterEvents: legacyChannelFilter(changeLedger),
          onResync: contained(async (reason, cursor) => {
            if (reason === 'initial') handshakeGap.handshake(cursor);
            await resyncProject(reason);
          }),
          refresh,
          // Only the transport reports here: the handlers contain their own failures.
          onError: streamFailed,
          onEvents: contained(async (response) => {
            sessionRecheckDue = true;
            onStreamHealth?.(current.id, true);
            if (remoteSession && remoteSessionMayHaveChanged(response.events)) remoteSession(current.id);
            if (!response.overflow) providerQueue?.events(current.id, response.events);
            if (!response.overflow) void jobs?.events(current, response.events);
            if (!response.overflow) void driveContext?.applyEvents(current.id, response.events);
            if (!response.overflow) void launchAvailability?.applyEvents(current.id, response.events);
            projectLiveStore?.applyEvents(response.events);
            void projectHostHealth?.applyEvents(response.events);
            void projectProviderUsage?.applyEvents(response.events);
            for (const resource of hostResources) void resource?.applyEvents(response.events);
            // HS2-5Z8HY5: the host channel owns permissions once it advertises every identity, and
            // owns the conversation kinds; applying both transports would repeat or reorder them.
            const permissions = hostPermissions?.machineSupported()
              ? []
              : routedPermissionEvents(current, response.events);
            for (const event of permissions)
              if (event.kind === 'permission_resolved') applyPermissionResolution(current, event);
            if (!hostConversation?.owns()) applyConversation(current, response);
            if (permissions.some((event) => event.kind === 'permission_asked' || event.kind === 'permission_resolved'))
              await refreshPermissions(current.id);
            const advisoryInvalidations = new Set<string>();
            for (const event of response.events)
              if (event.kind === 'advisory_claim_changed' && event.store === current.id) {
                const key = JSON.stringify([event.id, event.slug]);
                if (advisoryInvalidations.has(key)) continue;
                advisoryInvalidations.add(key);
                await refreshAdvisoryClaim?.(current, event.id, event.slug);
              }
            // A remembered answer was added or revoked, possibly by another client (HS2-KYK1S7).
            if (permissions.some((event) => event.kind === 'permission_rules_changed'))
              permissionRulesChanged(current.id);
            if (response.events.some((event) => event.kind === 'drive_updated')) await refreshDriveConnections(current);
            if (
              response.events.some(
                (event) => event.kind === 'command_updated' || event.kind === 'command_schedules_updated',
              ) &&
              project()?.id === current.id
            )
              await refreshCommands(current);
            if (response.events.some((event) => event.kind === 'views_updated')) await refreshCustomViews(current);
            if (
              !hostNotifications?.usingHost() &&
              response.events.some(
                (event) => event.kind === 'notification' || event.kind === 'notification_acknowledged',
              )
            )
              await refreshClientNotifications?.(
                current,
                response.events.filter((event) => event.kind === 'notification').map((event) => event.id),
              );
            for (const event of response.events)
              if (event.kind === 'terminal_renamed') applyTerminalRenamed(current, event.id, event.message);
            // MCP presence and a visible permission ask independently prove a live hook, even
            // when its terminal event arrived separately (HS2-SX3DDS, HS2-XYSXVT).
            if (
              terminalControl.legacyNeedsRefresh(current, response.events, response.epoch) ||
              permissions.some((event) => event.kind === 'permission_asked')
            )
              void refreshTerminalDashboard(true, current);
            if (containsRepositoryChange(response, current.id)) scheduleRepositoryRefresh(current);
            // The server's background sync pushed a ticket store past a size limit: reload the
            // report so the shell banner updates without polling (HS2-KKFEY5).
            if (containsRepositorySizeChange(response, current.id)) void loadRepositorySize(current);
            // A sync changed a ticket store's publication state: reload its health (HS2-ADHFKZ).
            if (loadTicketStoreSync && containsTicketStoreSyncChange(response, current.id))
              void loadTicketStoreSync(current);
            if (orchestrationChanged && containsOrchestrationChange(response, current.id))
              orchestrationChanged(current);
            if (automationChanged && !response.overflow && containsAutomationChange(response, current.id))
              automationChanged(current);
            if (!response.overflow) {
              if (milestonesChanged && containsMilestonesChange(response, current.id)) milestonesChanged(current);
              else if (containsMilestoneRegistrySyncChange(response, current.id))
                dependencies.refreshMilestoneRegistry?.(current);
              else if (containsMilestoneRiskChange(response, current.id)) milestoneRiskChanged?.(current);
            }
            // The group registry's publication state changed, for example the server's
            // background commit or a sync pass failed or recovered: reread the group list and
            // its registry status so the banner follows without polling (HS2-1CWD0H). A rename,
            // a CLI write, or a pulled group changes its entries the same way (HS2-70JS8B).
            if (reloadTicketGroups && containsGroupRegistrySyncChange(response, current.id))
              void reloadTicketGroups(current);
          }),
        };
        const stopStream = useLegacy ? startStream(current, changeOptions) : () => undefined;
        const ticketsChannel = realtimeChannels?.get?.(current.apiPath, 'tickets');
        const channelsStop = new AbortController();
        // The gap's changes claim their ring positions in the shared ledger like the legacy stream's.
        gapConsumer.current = createProjectChangeConsumer(changeOptions, channelsStop.signal);
        let channelQueue = Promise.resolve();
        // The channels' own events were claimed when they arrived; only the legacy stream is narrowed.
        const channelConsumer =
          (ticketsChannel || permissionChannel) &&
          createProjectChangeConsumer({ ...changeOptions, filterEvents: undefined }, channelsStop.signal);
        // Each channel event runs through the legacy stream's own consumer, one at a time in arrival
        // order. Order across channels does not matter: every consumer here re-reads (§40.8).
        const deliverChannel = (response: PollResponse, force: boolean) => {
          if (!channelConsumer) return;
          channelQueue = channelQueue.then(() => channelConsumer.deliver(response, force)).catch(() => undefined);
        };
        const ticketChanges =
          ticketsChannel &&
          followTicketsChannel(ticketsChannel, changeLedger, {
            deliver: (response) => {
              deliverChannel(response, false);
            },
            // Missed channel events reconcile like a legacy overflow.
            reset: () => {
              deliverChannel({ cursor: 0, events: [], overflow: true }, true);
            },
          });
        // HS2-C47C43: the host latest-value kinds also arrive on the host channel. A reset (another
        // server run, or a cursor past the resend ring) re-reads the host resources, which also
        // clears their ring-cursor watermarks, as a legacy resync does.
        const rereadHostKinds = contained(async () => {
          await Promise.all([
            ...(projectLiveStore ? [projectLiveStore.resync(new Api(current.apiPath))] : []),
            ...(projectHostHealth ? [projectHostHealth.resync()] : []),
            ...(projectProviderUsage ? [projectProviderUsage.resync()] : []),
            ...hostResources.map((resource) => resource?.resync()),
            ...(driveContext ? [driveContext.resync(current.id)] : []),
            ...(launchAvailability ? [launchAvailability.resync(current.id)] : []),
            refreshTerminalDashboard(true, current),
          ]);
        });
        const hostChanges =
          permissionChannel &&
          followHostLatestChanges(permissionChannel, changeLedger, {
            deliver: (response) => {
              deliverChannel(response, false);
            },
            reset: () => {
              remoteSession?.(current.id);
              void rereadHostKinds();
            },
          });
        // HS2-00JF6R: without the legacy stream, the checkout-scoped tickets channel reports the
        // project's continuity and failures to the same resync and failure handling.
        const channelLifecycle =
          !useLegacy &&
          ticketsChannel &&
          followProjectChannelLifecycle(ticketsChannel, {
            resync: (reason) => {
              // HS2-X5ARXN: the first scoped handshake's ring watermark bounds the reads before it.
              if (reason === 'initial') {
                channelRing = ticketsChannel.changeRing(TICKETS_STORE_EVENTS_TOPIC);
                if (channelRing) handshakeGap.handshake(channelRing.cursor);
                else handshakeGap.handshakeUnknown();
              }
              void contained(resyncProject)(reason);
            },
            failed: streamFailed,
          });
        streamWakes.set(current.id, () => {
          wake.wake();
          // A wake is the user or the network asking for the project again. Without the legacy
          // stream, the project's channels are its stream: they retry now, and mismatched ones get
          // one more attempt (HS2-WY8QZX). With it, the channels keep their own backoff as before.
          if (!useLegacy) {
            realtimeChannels?.wake?.(current.apiPath);
            realtimeChannels?.retryIncompatible(current.apiPath);
            terminalControl.streamReconnected(current);
          }
        });
        projectChangeStreams.set(current.id, () => {
          streamWakes.delete(current.id);
          stopStream();
          if (channelLifecycle) channelLifecycle.stop();
          channelsStop.abort();
          ticketChanges?.stop();
          hostChanges?.stop();
          if (changeLedgers.get(current.id) === changeLedger) changeLedgers.delete(current.id);
          hostNotifications?.stop();
          hostPermissions?.stop();
          hostConversation?.stop();
          hostPermissionsByProject.delete(current.id);
          remoteHostHealth?.drop(current.id);
          realtimeChannels?.close(current.apiPath);
          handshakeGap.stop();
          unfollowTicketReads();
        });
      }
  }
  /**
   * Stop every live stream and pending repository refresh when the runtime is disposed
   * (HS2-A9E7QB). Idempotent; later syncs are ignored, and a new runtime builds a fresh owner.
   */
  function dispose() {
    disposed = true;
    terminalControl.sync([]);
    for (const stop of projectChangeStreams.values()) stop();
    projectChangeStreams.clear();
    ticketRefresh.dispose();
    workerHost?.dispose();
    workerHost = undefined;
    for (const timer of repositoryRefreshTimers.values()) window.clearTimeout(timer);
    repositoryRefreshTimers.clear();
  }
  /**
   * Retry one project's change stream now, or every open project's when no id is given, if it is
   * backing off after an outage (HS2-ZTAJ1R). The project's real-time channels wake too (HS2-00JF6R).
   * A live stream or channel ignores it; it never adds a request.
   */
  function wakeProjectChangeStream(projectId?: string) {
    if (disposed) return;
    if (projectId === undefined) for (const wake of streamWakes.values()) wake();
    else streamWakes.get(projectId)?.();
  }
  return { syncProjectChangeStreams, wakeProjectChangeStream, dispose };
}
