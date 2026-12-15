/** Browser-facing metadata only. Session tokens, CSRF proof and certificate material never cross
 * this client boundary or enter browser storage (HS2-BT4KN6). */
import type { Project } from '../interactions/types';
import { responseJson } from '../json-value';
import {
  type CredentialAccessQuery,
  credentialAccessQuery,
  type CredentialAccessRead,
  parseCredentialAccessUpdate,
} from './credential-access';

const DESKTOP_REMOTES_PATH = '/__hotsheet/remotes';
export interface DesktopRemoteServer {
  id: string;
  label: string;
  origin: string;
  identity: { server_id: string; ca_fingerprint: string | null };
  revision: number;
  revoked: boolean;
  last_failure: string | null;
  /** The checkouts the host last confirmed; names an unreachable host's remembered tabs (HS2-WNK73S). */
  last_confirmed_checkouts?: Array<{ id: string; name: string }>;
  stale: boolean;
}

export interface DesktopRemoteCheckout {
  id: string;
  name: string;
  state: 'available' | 'inaccessible' | 'identity_changed';
}

export interface DesktopRemoteDiscovery {
  remote: DesktopRemoteServer;
  checkouts: DesktopRemoteCheckout[] | null;
  /** This discovery's own failure, telling an expired or revoked approval apart (HS2-4B0KSD). */
  failure?: string | null;
}

/** This computer's paired session on one remote server (HS2-4B0KSD): its lifetime, or why it stopped. */
export interface DesktopRemoteSession {
  binding_id: string;
  device?: {
    renewed_at: number;
    expires_at: number;
    idle_expires_at: number;
    reminder_day: number | null;
    renewal_requested_at: number | null;
    /** This computer's role on the remote server: public metadata from its `/remote-auth/me` (HS2-NHB2XF). */
    role?: 'read_only' | 'read_write';
  };
  failure?: string;
}

export interface DesktopRemotePairing {
  handle: string;
  approvalId: string;
  serverId: string;
  origin: string;
  label: string;
}

export interface DesktopRemoteBundle {
  handle: string;
  serverId: string;
  origin?: string;
}

export interface DesktopRemoteFormDraft {
  address: string;
  label: string;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers);
  headers.set('content-type', 'application/json');
  const response = await fetch(`${DESKTOP_REMOTES_PATH}${path}`, {
    ...init,
    headers,
  });
  // Parse defensively: a plain-text or HTML reply must never surface a parser message such as
  // WebKit's "The string did not match the expected pattern." (HS2-HBM3JN).
  const text = await response.text();
  let value: unknown;
  try {
    value = text ? JSON.parse(text) : undefined;
  } catch {
    value = undefined;
  }
  if (!response.ok) {
    const error = isRecord(value) && typeof value.error === 'string' ? value.error : '';
    throw new Error(error || remoteRequestFailure(response.status));
  }
  if (value === undefined) throw new Error('This Hot Sheet host sent an unexpected reply. Reload and try again.');
  return value as T;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

/** A readable message when the host's error has no JSON body. */
export function remoteRequestFailure(status: number): string {
  if (status === 404) return 'This Hot Sheet host does not let this browser manage remote servers.';
  if (status === 401) return 'Sign in to this Hot Sheet host again, then retry.';
  if (status === 403) return 'This Hot Sheet host refused the request. Reload and try again.';
  return `Remote request failed (${status}).`;
}

export const desktopRemoteServers = () => request<DesktopRemoteServer[]>('');
export const desktopRemoteSelected = () =>
  request<Array<{ binding_id: string; checkout_id: string }>>('/selected-projects');
export const desktopRemoteDiscover = (id: string) =>
  request<DesktopRemoteDiscovery>(`/${encodeURIComponent(id)}/checkouts`);
export const desktopRemoteChooseBundle = (reviewId?: string) =>
  request<DesktopRemoteBundle | null>('/bundle/choose', { method: 'POST', body: JSON.stringify({ reviewId }) });
export const desktopRemoteRegisterBundle = (handle: string, address: string, label: string) =>
  request<DesktopRemoteDiscovery>(`/bundle/${encodeURIComponent(handle)}/register`, {
    method: 'POST',
    body: JSON.stringify({ address, label }),
  });
export const desktopRemoteBeginPair = (
  address: string,
  label: string,
  tls: { caFile?: string; certificateFile?: string; keyFile?: string } = {},
  reviewId?: string,
) =>
  request<DesktopRemotePairing>('/pair', { method: 'POST', body: JSON.stringify({ address, label, tls, reviewId }) });
export const desktopRemoteFinishPair = (handle: string) =>
  request<DesktopRemoteDiscovery>(`/pair/${encodeURIComponent(handle)}/redeem`, { method: 'POST' });
export const desktopRemoteSession = (id: string) => request<DesktopRemoteSession>(`/${encodeURIComponent(id)}/session`);
/** Ask the remote host to renew this computer's approval in place; the binding and its projects stay. */
export const desktopRemoteRenew = (id: string) =>
  request<DesktopRemoteSession>(`/${encodeURIComponent(id)}/renew`, { method: 'POST' });
export const desktopRemoteOpen = (id: string, checkout: string) =>
  request<Project>(`/${encodeURIComponent(id)}/projects/${encodeURIComponent(checkout)}/open`, { method: 'POST' });
export async function desktopRemoteCredentialAccess(
  id: string,
  checkout: string,
  query: CredentialAccessQuery,
  signal: AbortSignal,
): Promise<CredentialAccessRead> {
  const response = await fetch(
    `${DESKTOP_REMOTES_PATH}/${encodeURIComponent(id)}/projects/${encodeURIComponent(checkout)}/credential-access?${credentialAccessQuery(query)}`,
    { signal },
  );
  if (response.status === 404) return { unsupported: true };
  if (!response.ok) throw new Error('Credential access status is unavailable.');
  const value = await responseJson(response);
  if (value === null) return null;
  const update = parseCredentialAccessUpdate(value);
  if (!update) throw new Error('This host sent an unexpected credential access status.');
  return update;
}
export const desktopRemoteForget = (id: string, checkout: string) =>
  request<{ selected: boolean }>(`/${encodeURIComponent(id)}/projects/${encodeURIComponent(checkout)}`, {
    method: 'DELETE',
  });
export const desktopRemoteRemove = (id: string, revision: number) =>
  request<DesktopRemoteServer>(`/${encodeURIComponent(id)}?revision=${revision}`, { method: 'DELETE' });
