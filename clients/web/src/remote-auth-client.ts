import { setBrowserSessionGrants } from './client-origin';
import { BROWSER_SESSION_PATH, remoteSessionEndCode } from './features/browser-grants';
import { isRecord, responseJson } from './json-value';

export interface BrowserPairing {
  id: string;
  server_id: string;
  challenge: string;
  expires_at: number;
}

/** Read the successful RemotePairing response before the browser offers to redeem it. */
export async function readBrowserPairing(response: Response): Promise<BrowserPairing | undefined> {
  const body = await responseJson(response);
  if (!isRecord(body)) return undefined;
  const { id, server_id, challenge, expires_at } = body;
  if (
    typeof id !== 'string' ||
    !id ||
    typeof server_id !== 'string' ||
    !server_id ||
    typeof challenge !== 'string' ||
    !challenge ||
    typeof expires_at !== 'number' ||
    !Number.isSafeInteger(expires_at)
  )
    return undefined;
  return { id, server_id, challenge, expires_at };
}

/**
 * What this browser needs (HS2-4B0KSD): a first pairing (`pair`), a renewal of an approval that
 * expired (`expired`, then `renewal-requested`), a new pairing after the host revoked it (`revoked`), or
 * nothing but a host that answers again (`unreachable`). Each has its own copy, so a restarting host is
 * never mistaken for a lost approval.
 */
export type RemoteAuthMode = 'pair' | 'expired' | 'renewal-requested' | 'revoked' | 'unreachable';

/** The browser remote-auth bridge paths this client calls (HS2-D2J7X7). */
export const REMOTE_AUTH_PATHS = {
  session: BROWSER_SESSION_PATH,
  renewal: '/__hotsheet/remote-auth/renewal',
  pair: '/__hotsheet/remote-auth/pair',
  redeem: '/__hotsheet/remote-auth/redeem',
} as const;

/** How a call reaches the bridge: injectable for tests, abortable when its screen goes away. */
export interface RemoteAuthTransport {
  fetcher?: typeof fetch;
  signal?: AbortSignal;
}

/** A gated owner or device read answered that this session lacks the grant (HS2-A3TDNH). */
export function remoteAuthAccessDenied(status: number): boolean {
  return status === 401 || status === 403;
}

/** The person-facing text for a refused pairing request or redeem, by status. */
export function remoteAuthFailureMessage(action: 'pair' | 'redeem', status: number): string {
  if (action === 'pair')
    return status === 429 ? 'Too many requests. Wait a minute and try again.' : 'Could not request access.';
  if (status === 409) return 'Waiting for host approval.';
  if (status === 410) return 'Request expired. Start again.';
  return 'Access was not granted.';
}

/** The screen for a 401 by the bridge's code: expired, revoked, or a first pairing. */
async function sessionFailureMode(response: Response): Promise<RemoteAuthMode> {
  const code = remoteSessionEndCode(await response.json().catch(() => undefined));
  if (code === 'session_expired') return 'expired';
  if (code === 'session_revoked') return 'revoked';
  return 'pair';
}

/**
 * Read this browser's session once (HS2-4B0KSD): usable, or which screen explains why not. A usable
 * session records its grants (HS2-85W6BE); an unanswered or failed read is `unreachable`.
 */
export async function readRemoteSession({ fetcher = fetch, signal }: RemoteAuthTransport = {}): Promise<
  'ok' | RemoteAuthMode
> {
  let response: Response;
  try {
    response = await fetcher(REMOTE_AUTH_PATHS.session, { credentials: 'same-origin', ...(signal && { signal }) });
  } catch {
    return 'unreachable';
  }
  if (response.ok) {
    setBrowserSessionGrants(await response.json().catch(() => undefined));
    return 'ok';
  }
  if (response.status === 401) return sessionFailureMode(response);
  return 'unreachable';
}

/** A renewal request's answer: accepted with the session body, or refused with the screen a 401 calls for. */
export type BrowserRenewalResult = { ok: true; body: unknown } | { ok: false; status: number; mode?: RemoteAuthMode };

/** Ask the host to renew this browser's approval (HS2-4B0KSD), for the pairing screen and the reminder. */
export async function requestBrowserRenewal({
  fetcher = fetch,
  signal,
}: RemoteAuthTransport = {}): Promise<BrowserRenewalResult> {
  const response = await fetcher(REMOTE_AUTH_PATHS.renewal, {
    method: 'POST',
    credentials: 'same-origin',
    ...(signal && { signal }),
  });
  if (response.ok) return { ok: true, body: await response.json().catch(() => undefined) };
  if (response.status === 401) return { ok: false, status: 401, mode: await sessionFailureMode(response) };
  return { ok: false, status: response.status };
}

/** Request a pairing for this browser under `label`; a refusal throws its person-facing message. */
export async function requestBrowserPairing(
  label: string,
  { fetcher = fetch, signal }: RemoteAuthTransport = {},
): Promise<BrowserPairing> {
  const response = await fetcher(REMOTE_AUTH_PATHS.pair, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ label }),
    ...(signal && { signal }),
  });
  if (!response.ok) throw new Error(remoteAuthFailureMessage('pair', response.status));
  const pairing = await readBrowserPairing(response);
  if (!pairing) throw new Error(remoteAuthFailureMessage('pair', response.status));
  return pairing;
}

/** Redeem an approved pairing and record the new session's grants; a refusal throws its message. */
export async function redeemBrowserPairing(
  pairing: BrowserPairing,
  { fetcher = fetch, signal }: RemoteAuthTransport = {},
): Promise<void> {
  const response = await fetcher(REMOTE_AUTH_PATHS.redeem, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: pairing.id, challenge: pairing.challenge }),
    ...(signal && { signal }),
  });
  if (!response.ok) throw new Error(remoteAuthFailureMessage('redeem', response.status));
  setBrowserSessionGrants(await response.json().catch(() => undefined));
}
