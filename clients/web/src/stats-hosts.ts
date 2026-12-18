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

function remoteTarget(project: StatsHostProject, bindingId: string): StatsHostTarget {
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
 * local machine's. Any other scope describes this server.
 */
export function statsHostTargets(
  projects: readonly StatsHostProject[],
  statsProjectId: string | undefined,
): StatsHostTarget[] {
  const scoped = statsProjectId === undefined ? undefined : projects.find((item) => item.id === statsProjectId);
  const remote = scoped && parseRemoteProjectId(scoped.id);
  if (scoped && remote) return [remoteTarget(scoped, remote.bindingId)];
  return [{ kind: 'local' }];
}

/** The key that names one target's follow, so a re-render with the same machine keeps it. */
export function statsHostKey(target: StatsHostTarget): string {
  return target.kind === 'local' ? 'local' : `remote:${target.projectId}\n${target.apiPath}`;
}
