import { signal } from 'kerfjs';

import type { LiveStoreState } from './api';
import { createLiveStateStore, type LiveStateStore } from './live-state';
import { parseRemoteProjectId } from './remote-projects/identity';
import { trackReactiveRead } from './track-reactive-read';

/**
 * Live state for cross-server (remote) project tabs (HS2-4R99XY). The local store keys snapshots by
 * store id and matches a project by the checkout ids a store links, so it cannot hold a remote tab:
 * the browser's `remote:<binding>:<checkout>` id never equals the remote server's checkout id, and a
 * remote server can host a store whose id the local server also uses. Each remote project therefore
 * owns a store of its own, fed by its own change stream and `GET /live-state` resync, and the Live
 * section reads the stores linked to the remote checkout id. Nothing here reads on a timer.
 */
export function createRemoteLiveStates() {
  const byProject = new Map<string, LiveStateStore>();
  /** Bumped when a store appears or goes, so a sidebar that read an empty answer re-renders. */
  const version = signal(0);

  /** The store a remote project's stream feeds, created on first use. */
  function storeFor(projectId: string): LiveStateStore {
    let store = byProject.get(projectId);
    if (!store) {
      store = createLiveStateStore();
      byProject.set(projectId, store);
      version.value += 1;
    }
    return store;
  }

  /** The remote server's stores linked to this remote project's checkout; empty for any other id. */
  function forProject(projectId: string): LiveStoreState[] {
    trackReactiveRead(version.value);
    const parsed = parseRemoteProjectId(projectId);
    if (!parsed) return [];
    return byProject.get(projectId)?.forProject(parsed.checkoutId) ?? [];
  }

  /** Forget a closed remote project's snapshots. */
  function drop(projectId: string) {
    if (!byProject.delete(projectId)) return;
    version.value += 1;
  }

  function reset() {
    if (byProject.size === 0) return;
    byProject.clear();
    version.value += 1;
  }

  /** Read every remote store's snapshots, so a reactive caller re-runs when any of them changes. */
  function track() {
    trackReactiveRead(version.value);
    for (const store of byProject.values()) trackReactiveRead(store.states.value);
  }

  return { storeFor, forProject, track, drop, reset };
}

export type RemoteLiveStates = ReturnType<typeof createRemoteLiveStates>;

/**
 * Per-project reads over the local and remote stores: a remote project id reads its own store, every
 * other id the local one.
 */
export function projectLiveStates(
  local: Pick<LiveStateStore, 'forProject'>,
  remote: Pick<RemoteLiveStates, 'forProject'>,
) {
  return {
    forProject: (projectId: string): LiveStoreState[] =>
      parseRemoteProjectId(projectId) ? remote.forProject(projectId) : local.forProject(projectId),
  };
}

/**
 * All open project tabs' live states, local and remote, for all-projects glance views such as standby
 * (HS2-RVQ2J5). Local stores come from the local store, as `LiveStateStore.forProjects` returns them.
 * A remote store is rewritten so it cannot collide with a local one: its `store` key is qualified by
 * the remote binding, `checkouts` names the open remote project ids that link it (so a store two
 * remote tabs share appears once), and `name` leads with the remote host so equal project names on two
 * machines stay distinct. Remote snapshots never enter the local store (HS2-4R99XY).
 */
export function allProjectLiveStates(
  local: Pick<LiveStateStore, 'states' | 'forProjects'>,
  remote: Pick<RemoteLiveStates, 'forProject' | 'track'>,
  remoteHost: (projectId: string) => string | undefined,
) {
  /** Changes whenever a local or a remote snapshot does; read it to subscribe to both. */
  const states = {
    get value() {
      remote.track();
      return local.states.value;
    },
  };

  function forProjects(projectIds: Iterable<string>): LiveStoreState[] {
    const ids = [...projectIds],
      localStates = local.forProjects(ids.filter((id) => !parseRemoteProjectId(id))),
      remoteStates = new Map<string, LiveStoreState>();
    for (const projectId of ids) {
      const parsed = parseRemoteProjectId(projectId);
      if (!parsed) continue;
      const host = remoteHost(projectId);
      for (const state of remote.forProject(projectId)) {
        const key = qualifiedRemoteStore(parsed.bindingId, state.store),
          seen = remoteStates.get(key);
        if (seen) {
          if (!seen.checkouts.includes(projectId))
            remoteStates.set(key, { ...seen, checkouts: [...seen.checkouts, projectId] });
          continue;
        }
        remoteStates.set(key, {
          ...state,
          store: key,
          checkouts: [projectId],
          name: host ? `${host} · ${state.name}` : state.name,
        });
      }
    }
    return [...localStates, ...remoteStates.values()];
  }

  return { states, forProjects, forProject: (projectId: string) => forProjects([projectId]) };
}

/** A remote store's key among all open projects' stores: qualified by its binding (HS2-RVQ2J5). */
function qualifiedRemoteStore(bindingId: string, store: string): string {
  return `remote:${bindingId}:${store}`;
}

/**
 * The store id to send to the server a project tab talks to (HS2-C5XSRH). A local store's key is its
 * id; a remote tab's store is keyed `remote:<binding>:<store>` among all open projects, and its server
 * knows only the native id. `undefined` when the key belongs to another binding, so a read never
 * reaches the wrong server.
 */
export function projectStoreId(projectId: string, store: string): string | undefined {
  const parsed = parseRemoteProjectId(projectId);
  if (!parsed) return store;
  const prefix = qualifiedRemoteStore(parsed.bindingId, '');
  return store.startsWith(prefix) && store.length > prefix.length ? store.slice(prefix.length) : undefined;
}
