import { abortableDelay, type BackoffDelay, boundedBackoffMs } from '../bounded-backoff';
import { isRecord } from '../json-value';
import { EARLY_ANSWER_FLOOR_MS } from '../versioned-long-poll';

export const CREDENTIAL_ACCESS_WAIT_MS = 25_000;

export type CredentialAccessPhase = 'idle' | 'waiting' | 'denied' | 'unavailable';
export type CredentialAccessHost = 'local' | 'peer';

export interface CredentialAccessSnapshot {
  revision: number;
  phase: CredentialAccessPhase;
}

export type CredentialAccessCursor = number | 'off' | undefined;

export interface CredentialAccessQuery {
  local: CredentialAccessCursor;
  peer: CredentialAccessCursor;
  waitMs: number;
}

export interface CredentialAccessUpdate {
  host: CredentialAccessHost;
  snapshot: CredentialAccessSnapshot | null;
}

export type CredentialAccessRead = CredentialAccessUpdate | { unsupported: true } | null;

export interface CredentialAccessNotice {
  host: CredentialAccessHost;
  phase: Exclude<CredentialAccessPhase, 'idle'>;
}

export function parseCredentialAccessSnapshot(value: unknown): CredentialAccessSnapshot | null {
  if (!isRecord(value)) return null;
  const { phase, revision } = value;
  if (
    typeof revision !== 'number' ||
    !Number.isSafeInteger(revision) ||
    revision < 0 ||
    (phase !== 'idle' && phase !== 'waiting' && phase !== 'denied' && phase !== 'unavailable')
  )
    return null;
  return { phase, revision };
}

export function parseCredentialAccessQuery(search: URLSearchParams): CredentialAccessQuery | undefined {
  const cursor = (key: string) => {
    const raw = search.get(key);
    if (raw === null) return undefined;
    if (raw === 'off') return raw;
    const value = Number(raw);
    return /^\d+$/.test(raw) && Number.isSafeInteger(value) ? value : null;
  };
  const local = cursor('local_after'),
    peer = cursor('peer_after'),
    rawWait = search.get('wait_ms'),
    wait = rawWait === null ? 0 : Number(rawWait);
  if (local === null || peer === null || !Number.isSafeInteger(wait) || wait < 0) return undefined;
  return { local, peer, waitMs: Math.min(wait, CREDENTIAL_ACCESS_WAIT_MS) };
}

export function credentialAccessQuery(query: CredentialAccessQuery): URLSearchParams {
  const search = new URLSearchParams({ wait_ms: String(query.waitMs) });
  if (query.local !== undefined) search.set('local_after', String(query.local));
  if (query.peer !== undefined) search.set('peer_after', String(query.peer));
  return search;
}

export function parseCredentialAccessUpdate(value: unknown): CredentialAccessUpdate | null {
  if (!isRecord(value) || (value.host !== 'local' && value.host !== 'peer')) return null;
  if (value.snapshot === null) return { host: value.host, snapshot: null };
  const snapshot = parseCredentialAccessSnapshot(value.snapshot);
  return snapshot ? { host: value.host, snapshot } : null;
}

/** Observe only while the caller owns the visible startup placeholder. Each response
 * identifies one changed host, an unchanged revision, or an unsupported source. */
export async function watchCredentialAccess(
  read: (query: CredentialAccessQuery, signal: AbortSignal) => Promise<CredentialAccessRead>,
  report: (notice: CredentialAccessNotice | undefined) => void,
  signal: AbortSignal,
  delay: BackoffDelay = abortableDelay,
): Promise<void> {
  const query: CredentialAccessQuery = { local: undefined, peer: undefined, waitMs: CREDENTIAL_ACCESS_WAIT_MS };
  const phases: Record<CredentialAccessHost, CredentialAccessPhase> = { local: 'idle', peer: 'idle' };
  let prior: CredentialAccessNotice | undefined;
  let misses = 0;
  const publish = (notice: CredentialAccessNotice | undefined) => {
    if (prior?.host === notice?.host && prior?.phase === notice?.phase) return;
    prior = notice;
    report(notice);
  };
  while (query.local !== 'off' || query.peer !== 'off') {
    const started = Date.now();
    let retry: boolean;
    try {
      signal.throwIfAborted();
      const update = await read(query, signal);
      signal.throwIfAborted();
      if (update && 'unsupported' in update) {
        publish(undefined);
        return;
      }
      let changed = false;
      if (update) {
        const cursor = update.snapshot?.revision ?? 'off';
        changed = query[update.host] !== cursor;
        query[update.host] = cursor;
        phases[update.host] = update.snapshot?.phase ?? 'idle';
        // Both Macs can wait. Direct the user to this Mac first when both need attention.
        const { local, peer } = phases;
        if (local === 'waiting' || (local !== 'idle' && peer !== 'waiting')) {
          publish({ host: 'local', phase: local });
        } else {
          publish(peer === 'idle' ? undefined : { host: 'peer', phase: peer });
        }
      }
      retry = !changed && Date.now() - started < EARLY_ANSWER_FLOOR_MS;
    } catch {
      if (signal.aborted) return;
      if (query.local !== 'off') query.local = undefined;
      if (query.peer !== 'off') query.peer = undefined;
      phases.local = phases.peer = 'idle';
      publish(undefined);
      retry = true;
    }
    if (retry) {
      misses += 1;
      await delay(boundedBackoffMs(misses), signal);
    } else {
      misses = 0;
    }
  }
}
