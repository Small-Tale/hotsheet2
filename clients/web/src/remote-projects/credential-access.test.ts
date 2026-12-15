import { describe, expect, it, vi } from 'vitest';

import {
  CREDENTIAL_ACCESS_WAIT_MS,
  type CredentialAccessQuery,
  credentialAccessQuery,
  type CredentialAccessUpdate,
  parseCredentialAccessQuery,
  parseCredentialAccessUpdate,
  watchCredentialAccess,
} from './credential-access';

describe('HS2-286111 remote startup credential access', () => {
  it('carries independent revisions and attributes consecutive waits and refusal to the right Macs', async () => {
    const updates: CredentialAccessUpdate[] = [
      { host: 'local', snapshot: { phase: 'waiting', revision: 1 } },
      { host: 'peer', snapshot: { phase: 'waiting', revision: 5 } },
      { host: 'local', snapshot: { phase: 'idle', revision: 2 } },
      { host: 'peer', snapshot: { phase: 'denied', revision: 6 } },
      { host: 'peer', snapshot: { phase: 'idle', revision: 8 } },
      { host: 'peer', snapshot: null },
      { host: 'local', snapshot: null },
    ];
    const requests: CredentialAccessQuery[] = [];
    const read = vi.fn(async (query: CredentialAccessQuery) => {
      requests.push({ ...query });
      return updates.shift() ?? null;
    });
    const report = vi.fn();
    await watchCredentialAccess(read, report, new AbortController().signal);
    expect(report.mock.calls).toEqual([
      [{ host: 'local', phase: 'waiting' }],
      [{ host: 'peer', phase: 'waiting' }],
      [{ host: 'peer', phase: 'denied' }],
      [undefined],
    ]);
    expect(requests.map(({ local, peer }) => [local, peer])).toEqual([
      [undefined, undefined],
      [1, undefined],
      [1, 5],
      [2, 5],
      [2, 6],
      [2, 8],
      [2, 'off'],
    ]);
    expect(requests.every(({ waitMs }) => waitMs === CREDENTIAL_ACCESS_WAIT_MS)).toBe(true);
  });

  it('keeps only the active request and ignores its result after the placeholder closes', async () => {
    const controller = new AbortController();
    const report = vi.fn();
    let respond: (update: CredentialAccessUpdate) => void = () => undefined;
    const read = vi.fn(
      (_query: CredentialAccessQuery, signal: AbortSignal) =>
        new Promise<CredentialAccessUpdate>((resolve) => {
          expect(signal).toBe(controller.signal);
          respond = resolve;
        }),
    );
    const watch = watchCredentialAccess(read, report, controller.signal);
    await Promise.resolve();
    expect(read).toHaveBeenCalledTimes(1);
    controller.abort();
    respond({ host: 'peer', snapshot: { phase: 'denied', revision: 1 } });
    await watch;
    expect(read).toHaveBeenCalledTimes(1);
    expect(report).not.toHaveBeenCalled();
  });

  it('keeps the same open under observation through a deadline and a recoverable failure', async () => {
    const calls: CredentialAccessQuery[] = [];
    const steps: Array<CredentialAccessUpdate | null | Error> = [
      { host: 'local', snapshot: { phase: 'waiting', revision: 1 } },
      null,
      { host: 'peer', snapshot: null },
      { host: 'local', snapshot: { phase: 'denied', revision: 2 } },
      new Error('synthetic bridge interruption'),
      { host: 'local', snapshot: { phase: 'waiting', revision: 3 } },
      { host: 'local', snapshot: null },
    ];
    const read = async (query: CredentialAccessQuery) => {
      calls.push({ ...query });
      const step = steps.shift() ?? null;
      if (step instanceof Error) throw step;
      return step;
    };
    const report = vi.fn();
    const delay = vi.fn(async () => {});
    await watchCredentialAccess(read, report, new AbortController().signal, delay);
    expect(calls.map(({ local, peer }) => [local, peer])).toEqual([
      [undefined, undefined],
      [1, undefined],
      [1, undefined],
      [1, 'off'],
      [2, 'off'],
      [undefined, 'off'],
      [3, 'off'],
    ]);
    expect(report.mock.calls).toEqual([
      [{ host: 'local', phase: 'waiting' }],
      [{ host: 'local', phase: 'denied' }],
      [undefined],
      [{ host: 'local', phase: 'waiting' }],
      [undefined],
    ]);
    expect(delay.mock.calls).toHaveLength(2);
  });

  it('bounds waits, distinguishes a disabled source from revision zero, and declines malformed status', () => {
    const query = parseCredentialAccessQuery(new URLSearchParams('local_after=0&peer_after=off&wait_ms=30000'));
    expect(query).toEqual({ local: 0, peer: 'off', waitMs: CREDENTIAL_ACCESS_WAIT_MS });
    expect(credentialAccessQuery({ local: 0, peer: 'off', waitMs: 30 }).toString()).toBe(
      'wait_ms=30&local_after=0&peer_after=off',
    );
    expect(parseCredentialAccessQuery(new URLSearchParams('peer_after=-1'))).toBeUndefined();
    expect(parseCredentialAccessUpdate({ host: 'peer', snapshot: { phase: 'waiting', revision: -1 } })).toBeNull();
    expect(parseCredentialAccessUpdate({ host: 'peer', snapshot: null })).toEqual({ host: 'peer', snapshot: null });
    expect(parseCredentialAccessUpdate('<html>')).toBeNull();
  });
});
