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
