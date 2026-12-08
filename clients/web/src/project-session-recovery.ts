/**
 * Recover an open page's local project sessions after the host restarts (HS2-6DPA11).
 *
 * The host keeps each opened project's session only in its process memory (`projectSessionRegistry`
 * in `project-bridge.ts`), so a restarted host answers every `/__hotsheet/project-api/<id>/...`
 * request with 404 and {@link PROJECT_SESSION_LOST_MESSAGE}. The detached server still holds the
 * checkout, and its id is the deterministic path identity, so opening the same root again (what a
 * reload does) restores the same id and API path. The change stream is the first to notice: its
 * failure asks this recovery to reopen the project once, then wakes the stream, whose resync
 * re-reads every collection. Nothing here runs on a timer; the stream's bounded backoff paces retries.
 *
 * Remote-binding tabs (`remote:<binding>:<checkout>`) live in the same registry (HS2-NEABX6). The host
 * still holds the reviewed binding and its credential, so the page reopens the checkout through the
 * host's reviewed remote open, which rebuilds the same composite id; the page never sends credentials.
 */

import { isRemoteProjectId, parseRemoteProjectId } from './remote-projects/identity';

/** The bridge's answer for a project id it holds no session for. Shared by the bridge and the page. */
export const PROJECT_SESSION_LOST_MESSAGE = 'Project session is not open.';

/** Whether a failure is the bridge saying it holds no session for the project. */
export function isProjectSessionLost(reason: unknown): boolean {
  return reason instanceof Error && reason.message === PROJECT_SESSION_LOST_MESSAGE;
}

export type ProjectSessionReopenResult = { ok: true; id: string } | { ok: false; error: string };

/** How the host opens each kind of project again: a local root, or a reviewed remote checkout. */
export interface ProjectSessionReopeners {
  local: (root: string) => Promise<ProjectSessionReopenResult>;
  remote: (bindingId: string, checkoutId: string) => Promise<ProjectSessionReopenResult>;
}

/** Open a lost project again the way it was first opened (HS2-6DPA11, HS2-NEABX6). */
export function reopenProjectSession(
  project: { id: string; root: string },
  reopeners: ProjectSessionReopeners,
): Promise<ProjectSessionReopenResult> {
  if (!isRemoteProjectId(project.id)) return reopeners.local(project.root);
  const remote = parseRemoteProjectId(project.id);
  return remote
    ? reopeners.remote(remote.bindingId, remote.checkoutId)
    : Promise.resolve({ ok: false, error: 'This remote project id is not valid.' });
}

export interface ProjectSessionRecoveryOptions<P extends { id: string; root: string }> {
  /** Open the project's root again through the host, as a reload would. */
  reopen: (project: P) => Promise<ProjectSessionReopenResult>;
  /** The host holds the session again under the same id: retry the project's stream now. */
  recovered: (project: P) => void;
  /** The reopen failed or produced another id. Called once per lost episode, not per retry. */
  failed: (project: P, error: string) => void;
}

export function createProjectSessionRecovery<P extends { id: string; root: string }>(
  options: ProjectSessionRecoveryOptions<P>,
) {
  const reopening = new Set<string>();
  /** Projects whose current lost episode already reported a failure. */
  const reported = new Set<string>();
  let disposed = false;
  async function reopen(project: P) {
    let outcome: ProjectSessionReopenResult;
    try {
      outcome = await options.reopen(project);
    } catch (reason) {
      outcome = { ok: false, error: reason instanceof Error ? reason.message : String(reason) };
    } finally {
      reopening.delete(project.id);
    }
    if (disposed) return;
    if (outcome.ok && outcome.id === project.id) {
      reported.delete(project.id);
      options.recovered(project);
      return;
    }
    if (reported.has(project.id)) return;
    reported.add(project.id);
    options.failed(
      project,
      outcome.ok ? `The host reopened ${project.root} as a different project (${outcome.id}).` : outcome.error,
    );
  }
  return {
    /** A request for `project` found no session on the host; reopen it unless a reopen is running. */
    lost(project: P) {
      if (disposed || reopening.has(project.id)) return;
      reopening.add(project.id);
      void reopen(project);
    },
    /** The project was closed: forget its episode so a later reopen starts fresh. */
    forget(projectId: string) {
      reported.delete(projectId);
    },
    dispose() {
      disposed = true;
      reopening.clear();
      reported.clear();
    },
  };
}
