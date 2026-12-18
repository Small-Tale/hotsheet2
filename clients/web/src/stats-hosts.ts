import { parseRemoteProjectId } from './remote-projects/identity';

/** The name a remote server's section uses before any tab reports its host name, as Systems does. */
export const REMOTE_HOST_FALLBACK = 'Remote Server';

/** What a remote server is to this viewer, as Systems names it (HS2-DR0ZSQ); one name per concept. */
export const REMOTE_HOST_CONTEXT = 'Paired Remote';

/**
 * One machine a Stats host-health section describes (HS2-0TRWE1). `local` is the server this app
 * talks to; `remote` is a paired remote server, read through one of its open tabs' bridge paths.
 */
export type StatsHostTarget =
  | { kind: 'local' }
  | {
      kind: 'remote';
      /** The open remote tab whose host-health resource and host channel the section reads. */
      projectId: string;
      apiPath: string;
      /** The remote's binding id: one section per server, however many of its tabs are open. */
      bindingId: string;
      name: string;
    };

interface StatsHostProject {
  id: string;
  apiPath: string;
  remoteHost?: string;
}

type RemoteStatsHost = Extract<StatsHostTarget, { kind: 'remote' }>;

function remoteTarget(project: StatsHostProject, bindingId: string): RemoteStatsHost {
  return {
    kind: 'remote',
    projectId: project.id,
    apiPath: project.apiPath,
    bindingId,
    name: project.remoteHost?.trim() || REMOTE_HOST_FALLBACK,
  };
}

/**
 * The machines Stats shows host health for (HS2-0TRWE1). Stats scoped to a remote project tab
 * describes that tab's own server and never this one, so its numbers cannot be mistaken for the
 * local machine's; scoped to a local tab, this server. All projects (HS2-2396Q3) describes this
 * server first, then one section per remote server with at least one open tab: grouped by binding,
 * so two tabs on one server give one section read through its first open tab, and ordered by host
 * name, then binding id. A server whose last tab closes has no section.
 */
export function statsHostTargets(
  projects: readonly StatsHostProject[],
  statsProjectId: string | undefined,
): StatsHostTarget[] {
  if (statsProjectId !== undefined) {
    const scoped = projects.find((item) => item.id === statsProjectId);
    const remote = scoped && parseRemoteProjectId(scoped.id);
    return scoped && remote ? [remoteTarget(scoped, remote.bindingId)] : [{ kind: 'local' }];
  }
  const servers = new Map<string, RemoteStatsHost>();
  for (const project of projects) {
    const remote = parseRemoteProjectId(project.id);
    if (remote && !servers.has(remote.bindingId))
      servers.set(remote.bindingId, remoteTarget(project, remote.bindingId));
  }
  const remotes = [...servers.values()].sort(
    (a, b) => a.name.localeCompare(b.name) || a.bindingId.localeCompare(b.bindingId),
  );
  return [{ kind: 'local' }, ...remotes];
}

/** The key that names one target's follow, so a re-render with the same machine keeps it. */
export function statsHostKey(target: StatsHostTarget): string {
  return target.kind === 'local' ? 'local' : `remote:${target.projectId}\n${target.apiPath}`;
}
