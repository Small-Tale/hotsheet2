import type { ChangeEvent } from './api';
import type { Project } from './interactions/types';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { isRemoteProjectId } from './remote-projects/identity';

// The native change ring mirrors these host-wide invalidations on the empty store topic.
const terminalTopic = 'store:';
// Match exact events across overlapping transports. A late callback from an old server
// instance must not suppress every lower cursor from the replacement.
const recentEventsLimit = 1_024;
const dashboardKinds = new Set([
  'terminal_exited',
  'terminal_halted',
  'terminal_question',
  'terminal_hook_report',
  'terminal_ai_connection',
  'terminal_orchestrator',
  'terminal_feedback_primary',
]);

type ControlProject = Pick<Project, 'id' | 'apiPath' | 'terminalControlServerId' | 'remoteTerminalControlId'>;
type Channel = Pick<RealtimeChannel, 'subscribe' | 'retryIncompatible'>;

interface Connection {
  apiPath: string;
  channel: Channel;
  unsubscribe?: () => void;
}

interface ServerSubscription<T> {
  projects: ReadonlyMap<string, T>;
  recentEvents: Map<string, Set<string>>;
  connection?: Connection;
}

function serverId(project: ControlProject): string | undefined {
  if (!isRemoteProjectId(project.id)) return project.terminalControlServerId;
  const id = project.remoteTerminalControlId;
  return id ? 'remote:' + id : undefined;
}

function controlPath(project: ControlProject): string {
  if (!isRemoteProjectId(project.id) || !project.remoteTerminalControlId) return project.apiPath;
  return project.apiPath + '/terminal-control/' + encodeURIComponent(project.remoteTerminalControlId);
}

function acceptEvent(recentEvents: Map<string, Set<string>>, projectId: string, key: string): boolean {
  let observed = recentEvents.get(projectId);
  if (!observed) recentEvents.set(projectId, (observed = new Set<string>()));
  if (observed.has(key)) return false;
  observed.add(key);
  if (observed.size > recentEventsLimit) {
    const oldest = observed.values().next().value;
    if (oldest !== undefined) observed.delete(oldest);
  }
  return true;
}

/** One demand-driven terminal control channel per admitted local server or reviewed desktop remote binding (HS2-3Z0TNH). */
export function createTerminalControl<T extends ControlProject>(
  connect: (apiPath: string) => Channel,
  refresh: (project: T) => void,
) {
  const servers = new Map<string, ServerSubscription<T>>();

  function follow(server: ServerSubscription<T>, apiPath: string) {
    const previous = server.connection;
    previous?.unsubscribe?.();
    const connection: Connection = { apiPath, channel: connect(apiPath) };
    server.connection = connection;
    const current = () => server.connection === connection;
    connection.unsubscribe = connection.channel.subscribe(terminalTopic, {
      onEvent({ data }) {
        if (!current() || !isRecord(data) || data.store !== '' || typeof data.kind !== 'string') return;
        const cursor = data.cursor;
        if (
          !dashboardKinds.has(data.kind) ||
          typeof data.id !== 'string' ||
          typeof cursor !== 'number' ||
          !Number.isSafeInteger(cursor) ||
          cursor <= 0
        )
          return;
        const key = `${cursor}:${data.kind}:${data.id}`;
        for (const project of server.projects.values())
          if (acceptEvent(server.recentEvents, project.id, key)) refresh(project);
      },
      onReset() {
        if (!current()) return;
        server.recentEvents.clear();
        for (const project of server.projects.values()) refresh(project);
      },
    });
    // The new route starts with a fresh channel cursor. Reconcile any event in the handoff.
    if (previous) for (const project of server.projects.values()) refresh(project);
  }

  function sync(projects: readonly T[]): void {
    const wanted = new Map<string, Map<string, T>>();
    for (const project of projects) {
      const id = serverId(project);
      if (!id) continue;
      let members = wanted.get(id);
      if (!members) wanted.set(id, (members = new Map<string, T>()));
      members.set(project.id, project);
    }
    for (const [id, server] of servers) {
      if (wanted.has(id)) continue;
      const old = server.connection;
      server.connection = undefined;
      old?.unsubscribe?.();
      servers.delete(id);
    }
    for (const [id, members] of wanted) {
      let server = servers.get(id);
      if (!server) {
        server = { projects: members, recentEvents: new Map<string, Set<string>>() };
        servers.set(id, server);
      }
      server.projects = members;
      for (const projectId of server.recentEvents.keys())
        if (!members.has(projectId)) server.recentEvents.delete(projectId);
      const currentPath = server.connection?.apiPath;
      if ([...members.values()].some((project) => controlPath(project) === currentPath)) continue;
      const first = members.values().next().value;
      if (first) follow(server, controlPath(first));
    }
  }

  return {
    sync,
    legacyResync(project: T, reconnect: boolean): void {
      const id = serverId(project);
      const server = id ? servers.get(id) : undefined;
      server?.recentEvents.delete(project.id);
      if (reconnect) server?.connection?.channel.retryIncompatible();
    },
    /** Ignore duplicate stamps while continuing to serve the authorized legacy fallback. */
    legacyNeedsRefresh(project: T, events: readonly ChangeEvent[]): boolean {
      const id = serverId(project);
      const server = id ? servers.get(id) : undefined;
      let needed = false;
      for (const event of events) {
        if (event.kind === 'mcp_presence') needed = true;
        if (!dashboardKinds.has(event.kind)) continue;
        if (!server?.projects.has(project.id) || event.store !== '' || event.cursor === undefined) {
          needed = true;
        } else if (acceptEvent(server.recentEvents, project.id, `${event.cursor}:${event.kind}:${event.id}`)) {
          needed = true;
        }
      }
      return needed;
    },
  };
}
