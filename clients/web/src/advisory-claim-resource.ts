import { signal } from 'kerfjs';

import { type AdvisoryClaimEventInput, type AdvisoryClaimStatus, ApiHttpError } from './api';
import { errorText } from './json-value';

export interface AdvisoryClaimTarget {
  checkout: string;
  connection: string;
  nativeId: string;
  apiPath?: string;
}

export interface AdvisoryClaimResourceState {
  target?: AdvisoryClaimTarget;
  status?: AdvisoryClaimStatus;
  loading: boolean;
  busy: boolean;
  error?: string;
  /** The failed request's stable server `code`, when the local server answered with one. */
  errorCode?: string;
}

/** The local server's typed answer for a provider it could not reach (HS2-2YAM7F). */
export const ADVISORY_PROVIDER_UNREACHABLE = 'provider_unavailable';

/**
 * HS2-315TEM: only a typed unreachable provider, reported by a local server that answered and
 * holds the ledger, may take an offline provisional claim. Malformed markers, conflicts, auth,
 * rate limits, and a local server that cannot be reached at all stay fail-closed.
 */
export function advisoryProviderUnreachable(state: AdvisoryClaimResourceState): boolean {
  return !state.status && state.errorCode === ADVISORY_PROVIDER_UNREACHABLE;
}

const failure = (reason: unknown) => ({
  error: errorText(reason),
  errorCode: reason instanceof ApiHttpError ? reason.code : undefined,
});

type Transport = {
  advisoryClaimStatus: (checkout: string, connection: string, nativeId: string) => Promise<AdvisoryClaimStatus>;
  appendAdvisoryClaimEvent: (
    checkout: string,
    connection: string,
    nativeId: string,
    event: AdvisoryClaimEventInput,
  ) => Promise<AdvisoryClaimStatus>;
};

const targetKey = (target: AdvisoryClaimTarget) =>
  JSON.stringify([target.checkout, target.connection, target.nativeId, target.apiPath]);

/** A live marker wins over a stale session retry id after reload. */
export function activeAdvisoryOperationId(status: AdvisoryClaimStatus | undefined, worker: string, saved?: string) {
  return status?.projection.claims.find((claim) => claim.worker === worker)?.operation_id ?? saved;
}

/** Renew only within the v2 operation's 24-hour horizon; old live v1 markers remain renewable. */
export function advisoryRenewExpiry(operationId: string, now = Date.now()): number | undefined {
  const issued = /^v2:(\d{13}):/.exec(operationId)?.[1];
  const expiry = issued ? Math.min(now + 30 * 60_000, Number(issued) + 24 * 60 * 60_000) : now + 30 * 60_000;
  return expiry > now ? expiry : undefined;
}

/** Selected-ticket-only resource; every request is scoped and stale responses are discarded. */
export function createAdvisoryClaimResource(transport: () => Transport) {
  const state = signal<AdvisoryClaimResourceState>({ loading: false, busy: false });
  let generation = 0;
  let refreshAfterWrite = false;

  function select(target?: AdvisoryClaimTarget) {
    const previous = state.peek().target;
    if (target && previous && targetKey(target) === targetKey(previous)) return;
    generation += 1;
    refreshAfterWrite = false;
    state.value = { target, loading: Boolean(target), busy: false };
    if (target) void refresh();
  }

  /** A checkout event or stream resync invalidates only the matching selected ticket. */
  async function refreshMatching(checkout: string, connection?: string, nativeId?: string) {
    const target = state.peek().target;
    if (
      target?.checkout !== checkout ||
      (connection !== undefined && target.connection !== connection) ||
      (nativeId !== undefined && target.nativeId !== nativeId)
    )
      return;
    if (state.peek().busy) {
      refreshAfterWrite = true;
      return;
    }
    await refresh();
  }

  async function refresh() {
    const target = state.peek().target;
    if (!target) return;
    // A collection event during a write must not re-enable a second write or hide its outcome.
    if (state.peek().busy) return;
    const read = ++generation;
    state.value = { target, loading: true, busy: false };
    try {
      const status = await transport().advisoryClaimStatus(target.checkout, target.connection, target.nativeId);
      if (read === generation) state.value = { target, status, loading: false, busy: false };
    } catch (reason) {
      // A failed remote read cannot be represented by a stale or empty projection.
      if (read === generation) state.value = { target, loading: false, busy: false, ...failure(reason) };
    }
  }

  async function submit(event: AdvisoryClaimEventInput): Promise<AdvisoryClaimStatus | undefined> {
    const target = state.peek().target;
    if (!target || state.peek().busy) return;
    const write = ++generation;
    state.value = { ...state.peek(), busy: true, error: undefined, errorCode: undefined };
    try {
      const status = await transport().appendAdvisoryClaimEvent(
        target.checkout,
        target.connection,
        target.nativeId,
        event,
      );
      if (write === generation) {
        state.value = { target, status, loading: false, busy: false };
        return status;
      }
    } catch (reason) {
      if (write === generation) state.value = { target, loading: false, busy: false, ...failure(reason) };
    } finally {
      if (write === generation && refreshAfterWrite) {
        refreshAfterWrite = false;
        void refresh();
      }
    }
  }

  return { state, select, refresh, refreshMatching, submit };
}
