import { remoteFailureText } from './remote-session-lifetime';

/** What this computer's paired session lets it do on one remote server (HS2-NHB2XF, docs/08 §8.2.3). */
export type RemoteSessionAccess =
  | { kind: 'read_write' }
  | { kind: 'read_only' }
  /** The session stopped: the remote server expired, revoked, or no longer accepts the approval. */
  | { kind: 'none'; reason: string };

/** The failures that mean the approval itself ended, not that the host is unreachable. */
const ENDED_FAILURES = new Set(['session_expired', 'session_revoked', 'unauthorized']);

/**
 * Read the access of a `GET /remotes/{id}/session` answer: the device record's public `role`, or an
 * ended approval. `undefined` when the answer says neither (an unreachable host, a certificate binding,
 * or an older peer without `role`), so the drawer keeps its actions and the server stays the authority.
 */
export function remoteSessionAccess(answer: {
  device?: unknown;
  failure?: string | null;
}): RemoteSessionAccess | undefined {
  if (answer.failure)
    return ENDED_FAILURES.has(answer.failure) ? { kind: 'none', reason: remoteFailureText(answer.failure) } : undefined;
  if (typeof answer.device !== 'object' || answer.device === null) return undefined;
  const role = (answer.device as Record<string, unknown>).role;
  if (role === 'read_only') return { kind: 'read_only' };
  if (role === 'read_write') return { kind: 'read_write' };
  return undefined;
}

/** Why a remote project's drawer can neither start terminals nor open existing ones. */
export interface DrawerAccessNotice {
  title: string;
  detail: string;
}

/** The drawer notice for a remote project's access, or `undefined` when terminals can run there. */
export function drawerAccessNotice(
  access: RemoteSessionAccess | undefined,
  host: string,
): DrawerAccessNotice | undefined {
  if (!access || access.kind === 'read_write') return undefined;
  if (access.kind === 'read_only')
    return {
      title: 'Read-Only Access',
      detail: `${host} gave this computer read-only access, so terminals there can’t be started or opened.`,
    };
  return {
    title: 'No Access',
    detail: `${access.reason} Terminals there can’t be started or opened.`,
  };
}

/** The change event kind a server pushes when any session's role or validity changes (HS2-A3TDNH). */
const SESSION_CHANGED_EVENT = 'browser_grants';

/**
 * Whether a remote tab's change events say this computer's session on that server may have changed
 * (HS2-X8E1M2). The server's anonymous grants event names no device, so the desktop re-reads its own
 * session, which stays the one source of truth.
 */
export function remoteSessionMayHaveChanged(events: readonly { kind: string }[]): boolean {
  return events.some((event) => event.kind === SESSION_CHANGED_EVENT);
}

/**
 * Re-reads remote servers' sessions on demand, one read per server at a time (HS2-X8E1M2): a request
 * while that server's read runs schedules exactly one more, so every tab on one server and a burst of
 * events share reads. A failed read is dropped; the next event or resync asks again. Nothing runs on a
 * timer.
 */
export function createRemoteSessionFollower(read: (bindingId: string) => Promise<void>) {
  const running = new Map<string, Promise<void>>(),
    again = new Set<string>();
  return function recheck(bindingId: string): Promise<void> {
    const current = running.get(bindingId);
    if (current) {
      again.add(bindingId);
      return current;
    }
    const run = (async () => {
      do {
        again.delete(bindingId);
        await read(bindingId).catch(() => undefined);
      } while (again.has(bindingId));
      running.delete(bindingId);
    })();
    running.set(bindingId, run);
    return run;
  };
}
