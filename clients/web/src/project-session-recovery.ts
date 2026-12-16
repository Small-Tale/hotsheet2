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
 * HS2-QKYMNJ: a reopen the host reports as successful does not prove the session is back. When the
 * stream has not been live since the last such reopen and finds the session lost again, the reopen
 * was futile: waking the stream again would reset its backoff and spin (poll 404, reopen, wake, poll
 * 404) hundreds of times a second. Only the first successful reopen of an episode wakes the stream; a
 * futile one is reported once, and later reopens wait out {@link boundedBackoffMs} while the stream's
 * own backoff paces its retries. The stream going live confirms the episode and ends it.
 *
 * Remote-binding tabs (`remote:<binding>:<checkout>`) live in the same registry (HS2-NEABX6). The host
 * still holds the reviewed binding and its credential, so the page reopens the checkout through the
 * host's reviewed remote open, which rebuilds the same composite id; the page never sends credentials.
 */

import { boundedBackoffMs } from './bounded-backoff';
import { errorText } from './json-value';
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

/** One project's lost episode: reopens the host reported as successful while the stream stayed down. */
export interface ProjectSessionEpisode {
  /** Successful reopens since the stream was last live. */
  unconfirmed: number;
  /** When the last reopen started, in `now()` milliseconds. */
  lastReopenAt: number;
}

/**
 * Whether a session-lost failure may reopen the project now (HS2-QKYMNJ). The first reopens of an
 * episode run at once; after a reopen that did not bring the session back, the next waits
 * {@link boundedBackoffMs} for the number of futile reopens (1 s doubling to 30 s).
 */
export function projectSessionReopenDue(episode: ProjectSessionEpisode | undefined, now: number): boolean {
  if (!episode || episode.unconfirmed === 0) return true;
  return now - episode.lastReopenAt >= boundedBackoffMs(episode.unconfirmed);
}

/** The futile-reopen notice: the host reopened the root but still holds no session for it. */
export const futileReopenMessage = (root: string) =>
  `The host reopened ${root}, but the project session is still not open.`;

export interface ProjectSessionRecoveryOptions<P extends { id: string; root: string }> {
  /** Open the project's root again through the host, as a reload would. */
  reopen: (project: P) => Promise<ProjectSessionReopenResult>;
  /** The host holds the session again under the same id: retry the project's stream now. */
  recovered: (project: P) => void;
  /** The reopen failed or produced another id. Called once per lost episode, not per retry. */
  failed: (project: P, error: string) => void;
  /** The clock for the futile-reopen backoff (HS2-QKYMNJ); `Date.now` by default. */
  now?: () => number;
}

export function createProjectSessionRecovery<P extends { id: string; root: string }>(
  options: ProjectSessionRecoveryOptions<P>,
) {
  const reopening = new Set<string>();
  /** Projects whose current lost episode already reported a failure. */
  const reported = new Set<string>();
  /** Each project's current lost episode, until its stream is live again (HS2-QKYMNJ). */
  const episodes = new Map<string, ProjectSessionEpisode>();
  const now = options.now ?? Date.now;
  let disposed = false;
  function report(project: P, error: string) {
    if (reported.has(project.id)) return;
    reported.add(project.id);
    options.failed(project, error);
  }
  async function reopen(project: P, startedAt: number) {
    let outcome: ProjectSessionReopenResult;
    try {
      outcome = await options.reopen(project);
    } catch (reason) {
      outcome = { ok: false, error: errorText(reason) };
    } finally {
      reopening.delete(project.id);
    }
    if (disposed) return;
    if (outcome.ok && outcome.id === project.id) {
      const episode = episodes.get(project.id);
      if (episode) {
        // The stream found the session lost again after the last successful reopen and was never
        // live in between: this reopen is futile, so it neither wakes the stream nor repeats.
        episode.unconfirmed += 1;
        report(project, futileReopenMessage(project.root));
        return;
      }
      // Only the first successful reopen since the stream was live wakes it.
      reported.delete(project.id);
      episodes.set(project.id, { unconfirmed: 1, lastReopenAt: startedAt });
      options.recovered(project);
      return;
    }
    report(
      project,
      outcome.ok ? `The host reopened ${project.root} as a different project (${outcome.id}).` : outcome.error,
    );
  }
  return {
    /** A request for `project` found no session on the host; reopen it unless a reopen is running. */
    lost(project: P) {
      if (disposed || reopening.has(project.id)) return;
      const episode = episodes.get(project.id),
        at = now();
      // A futile reopen backs off; the stream's next failure after the wait reopens (HS2-QKYMNJ).
      if (!projectSessionReopenDue(episode, at)) return;
      if (episode) episode.lastReopenAt = at;
      reopening.add(project.id);
      void reopen(project, at);
    },
    /** The project's stream is live again: its session is back, so the episode ends (HS2-QKYMNJ). */
    confirmed(projectId: string) {
      episodes.delete(projectId);
      reported.delete(projectId);
    },
    /** The project was closed: forget its episode so a later reopen starts fresh. */
    forget(projectId: string) {
      reported.delete(projectId);
      episodes.delete(projectId);
    },
    dispose() {
      disposed = true;
      reopening.clear();
      reported.clear();
      episodes.clear();
    },
  };
}
