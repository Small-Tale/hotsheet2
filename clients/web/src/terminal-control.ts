import type { ChangeEvent } from './api';
import type { Project } from './interactions/types';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { isRemoteProjectId } from './remote-projects/identity';

// The native change ring mirrors these host-wide invalidations on the empty store topic.
const terminalTopic = 'store:';
// Match exact events across overlapping transports. Stamps name the change ring's epoch
// (HS2-C47C43), so a replacement server's lower cursors never match an old instance's stamps and
// no legacy resync has to forget them.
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

/** A `terminal_renamed` change, with the ring position both transports name (HS2-C47C43). */
export interface TerminalRenamed {
  epoch: string;
  cursor: number;
  /** The terminal id. */
  id: string;
  /** The new name; absent when it was cleared. */
  name?: string;
}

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

/** One exact change: its server run (when named), ring cursor, kind and id. */
function stamp(epoch: unknown, cursor: number, kind: string, id: string): string {
  return `${typeof epoch === 'string' ? epoch : ''}\n${cursor}:${kind}:${id}`;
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
  /**
   * HS2-C47C43: a terminal was renamed. Called once per member project; the caller claims the
   * position in that project's change ledger, which the legacy stream shares.
   */
  renamed?: (project: T, change: TerminalRenamed) => void,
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
        if (typeof data.id !== 'string' || typeof cursor !== 'number' || !Number.isSafeInteger(cursor) || cursor <= 0)
          return;
        if (data.kind === 'terminal_renamed') {
          // An older server names no epoch: its rename stays with the legacy stream.
          if (typeof data.epoch !== 'string' || (data.message !== undefined && typeof data.message !== 'string'))
            return;
          const change: TerminalRenamed = {
            epoch: data.epoch,
            cursor,
            id: data.id,
            ...(typeof data.message === 'string' ? { name: data.message } : {}),
          };
          for (const project of server.projects.values()) renamed?.(project, change);
          return;
        }
        if (!dashboardKinds.has(data.kind)) return;
        const key = stamp(data.epoch, cursor, data.kind, data.id);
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
    /**
     * The project's stream reconnected, or was woken: give an incompatible terminal channel one more
     * attempt (HS2-WY8QZX's reconnect signal). The legacy stream reports it while it runs, and the
     * project's tickets channel without it (HS2-00JF6R). The stamps need no reset, because they name
     * the server run (HS2-C47C43).
     */
    streamReconnected(project: T): void {
      const id = serverId(project);
      const server = id ? servers.get(id) : undefined;
      server?.connection?.channel.retryIncompatible();
    },
    /**
     * Ignore duplicate stamps while continuing to serve the authorized legacy fallback. `epoch` is
     * the legacy page's change ring epoch.
     */
    legacyNeedsRefresh(project: T, events: readonly ChangeEvent[], epoch?: string): boolean {
      const id = serverId(project);
      const server = id ? servers.get(id) : undefined;
      let needed = false;
      for (const event of events) {
        if (event.kind === 'mcp_presence') needed = true;
        if (!dashboardKinds.has(event.kind)) continue;
        if (!server?.projects.has(project.id) || event.store !== '' || event.cursor === undefined) {
          needed = true;
        } else if (acceptEvent(server.recentEvents, project.id, stamp(epoch, event.cursor, event.kind, event.id))) {
          needed = true;
        }
      }
      return needed;
    },
  };
}
