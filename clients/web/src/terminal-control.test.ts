import { describe, expect, it, vi } from 'vitest';

import type { RealtimeSubscriber } from './realtime-channel';
import { createTerminalControl } from './terminal-control';
import { defined } from './test-defined';

const first = { id: 'first', apiPath: '/projects/first', terminalControlServerId: 'generation' };
const second = { id: 'second', apiPath: '/projects/second', terminalControlServerId: 'generation' };
const other = { id: 'other', apiPath: '/projects/other', terminalControlServerId: 'other-generation' };
const old = { id: 'older', apiPath: '/older' };
const paired = {
  id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:remote-checkout',
  apiPath: '/projects/paired',
  terminalControlServerId: 'generation',
};
const question = (cursor: number) => ({
  kind: 'terminal_question' as const,
  id: 'synthetic',
  slug: '',
  store: '',
  cursor,
});

function fixture() {
  const connections: Array<{
    apiPath: string;
    subscriber: RealtimeSubscriber;
    unsubscribe: ReturnType<typeof vi.fn>;
    retryIncompatible: ReturnType<typeof vi.fn>;
  }> = [];
  const refresh = vi.fn();
  const control = createTerminalControl((apiPath) => {
    const retryIncompatible = vi.fn();
    return {
      subscribe: (topic, subscriber) => {
        expect(topic).toBe('store:');
        const unsubscribe = vi.fn();
        connections.push({ apiPath, subscriber, unsubscribe, retryIncompatible });
        return unsubscribe;
      },
      retryIncompatible,
    };
  }, refresh);
  function emit(index: number, cursor: number) {
    defined(connections[index]).subscriber.onEvent?.({ seq: 1000 + cursor, topic: 'store:', data: question(cursor) });
  }
  return { control, refresh, connections, emit };
}

describe('HS2-3Z0TNH terminal control', () => {
  it('shares a local connection, moves it to a surviving route and releases its last subscriber', () => {
    const { control, refresh, connections, emit } = fixture();
    control.sync([first, second]);
    control.sync([second, first]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath]);
    emit(0, 12);
    expect(refresh.mock.calls.flat()).toEqual([second, first]);

    refresh.mockClear();
    control.sync([second]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath, second.apiPath]);
    expect(connections[0]?.unsubscribe).toHaveBeenCalledOnce();
    expect(refresh).toHaveBeenCalledExactlyOnceWith(second);
    refresh.mockClear();
    emit(0, 13);
    expect(refresh).not.toHaveBeenCalled();
    emit(1, 12);
    expect(refresh).not.toHaveBeenCalled();
    emit(1, 14);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(second);
    control.legacyReconnected(second);
    expect(connections[1]?.retryIncompatible).toHaveBeenCalledOnce();

    refresh.mockClear();
    control.sync([]);
    control.sync([]);
    expect(connections[1]?.unsubscribe).toHaveBeenCalledOnce();
    emit(1, 15);
    expect(refresh).not.toHaveBeenCalled();
  });

  it('deduplicates mirrored and legacy invalidations in either order without crossing server generations', () => {
    const { control, refresh, connections, emit } = fixture();
    control.sync([first, second, other]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath, other.apiPath]);
    expect(control.legacyNeedsRefresh(first, [question(20)])).toBe(true);
    emit(0, 20);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(second);
    expect(control.legacyNeedsRefresh(second, [question(20)])).toBe(false);
    expect(control.legacyNeedsRefresh(other, [question(20)])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [question(19), question(21), question(22)])).toBe(true);
    refresh.mockClear();
    emit(0, 21);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(second);
    emit(1, 21);
    expect(refresh.mock.calls.flat()).toEqual([second, other]);

    const replacement = { ...first, terminalControlServerId: 'replacement' };
    control.sync([replacement]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath, other.apiPath, first.apiPath]);
    expect(control.legacyNeedsRefresh(replacement, [question(1)])).toBe(true);
    refresh.mockClear();
    emit(2, 2);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(replacement);
  });

  it("accepts the replacement server's lower cursor on channel reset and legacy reconnect", () => {
    const { control, refresh, connections, emit } = fixture();
    control.sync([first, second]);
    emit(0, 200);
    refresh.mockClear();
    control.legacyReconnected(first);
    expect(control.legacyNeedsRefresh(first, [question(1)])).toBe(true);
    expect(connections[0]?.retryIncompatible).toHaveBeenCalledOnce();
    defined(connections[0]).subscriber.onReset?.();
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
    refresh.mockClear();
    // An already queued event from before the reset can reach the legacy callback late.
    expect(control.legacyNeedsRefresh(first, [question(201)])).toBe(true);
    emit(0, 2);
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
  });

  it('groups desktop remote tabs by reviewed binding, hands off, and replaces a stale revision', () => {
    const { control, refresh, connections, emit } = fixture();
    const app = { ...paired, remoteTerminalControlId: 'generation' };
    const api = { ...app, id: paired.id + '-other-checkout', apiPath: '/projects/remote-api' };
    const samePeerOtherApproval = {
      ...api,
      id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAW:remote-checkout',
      apiPath: '/projects/remote-separate',
      remoteTerminalControlId: 'separate',
    };

    control.sync([first, app, api, samePeerOtherApproval]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([
      first.apiPath,
      app.apiPath + '/terminal-control/generation',
      samePeerOtherApproval.apiPath + '/terminal-control/separate',
    ]);
    emit(1, 20);
    expect(refresh.mock.calls.flat()).toEqual([app, api]);
    expect(control.legacyNeedsRefresh(api, [question(20)])).toBe(false);
    expect(control.legacyNeedsRefresh(samePeerOtherApproval, [question(20)])).toBe(true);

    refresh.mockClear();
    control.sync([first, api, samePeerOtherApproval]);
    expect(connections[1]?.unsubscribe).toHaveBeenCalledOnce();
    expect(connections[3]?.apiPath).toBe(api.apiPath + '/terminal-control/generation');
    expect(refresh).toHaveBeenCalledExactlyOnceWith(api);

    refresh.mockClear();
    const newRevision = { ...api, remoteTerminalControlId: 'new-revision' };
    control.sync([first, newRevision, samePeerOtherApproval]);
    expect(connections[3]?.unsubscribe).toHaveBeenCalledOnce();
    expect(connections[4]?.apiPath).toBe(api.apiPath + '/terminal-control/new-revision');
    emit(3, 21);
    expect(refresh).not.toHaveBeenCalled();
    emit(4, 1);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(newRevision);
  });

  it('HS2-C47C43 keys stamps by server run, so no legacy resync has to forget them', () => {
    const { control, refresh, connections } = fixture();
    control.sync([first, second]);
    const emitRun = (cursor: number, epoch: string) =>
      defined(connections[0]).subscriber.onEvent?.({
        seq: cursor,
        topic: 'store:',
        data: { ...question(cursor), epoch },
      });
    emitRun(5, 'R1');
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
    // The legacy copy names the same run: one refresh only.
    expect(control.legacyNeedsRefresh(first, [question(5)], 'R1')).toBe(false);
    // A replacement server reuses cursor 5, on either transport, without any resync in between.
    expect(control.legacyNeedsRefresh(first, [question(5)], 'R2')).toBe(true);
    refresh.mockClear();
    emitRun(5, 'R2');
    expect(refresh.mock.calls.flat()).toEqual([second]);
  });

  it('HS2-C47C43 hands a terminal rename to every member project, and nothing else', () => {
    const renamed = vi.fn();
    const subscribers: RealtimeSubscriber[] = [];
    const control = createTerminalControl(
      () => ({
        subscribe: (_topic, subscriber) => {
          subscribers.push(subscriber);
          return vi.fn();
        },
        retryIncompatible: vi.fn(),
      }),
      vi.fn(),
      renamed,
    );
    control.sync([first, second, other]);
    const emit = (index: number, data: Record<string, unknown>) => {
      defined(subscribers[index]).onEvent?.({ seq: 1, topic: 'store:', data });
    };
    const rename = { kind: 'terminal_renamed', store: '', id: 'term-1', slug: '', cursor: 9, epoch: 'R1' };
    emit(0, { ...rename, message: 'Synthetic build' });
    expect(renamed.mock.calls).toEqual([
      [first, { epoch: 'R1', cursor: 9, id: 'term-1', name: 'Synthetic build' }],
      [second, { epoch: 'R1', cursor: 9, id: 'term-1', name: 'Synthetic build' }],
    ]);
    renamed.mockClear();
    // A cleared name has no message.
    emit(1, { ...rename, cursor: 10 });
    expect(renamed).toHaveBeenCalledExactlyOnceWith(other, { epoch: 'R1', cursor: 10, id: 'term-1' });
    renamed.mockClear();
    // An older server without the ring epoch, or a malformed rename, stays with the legacy stream.
    for (const bad of [
      { ...rename, epoch: undefined },
      { ...rename, message: 7 },
      { ...rename, cursor: 0 },
      { ...rename, id: 3 },
      { ...rename, store: 'store-local' },
    ])
      emit(0, bad);
    expect(renamed).not.toHaveBeenCalled();
  });

  it('retains legacy reads for older and paired sessions and independent MCP presence', () => {
    const { control, refresh, connections } = fixture();
    control.sync([old, paired, first]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath]);
    expect(control.legacyNeedsRefresh(old, [question(8)])).toBe(true);
    expect(control.legacyNeedsRefresh(paired, [question(8)])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [{ ...question(9), store: 'store-local' }])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [{ ...question(8), cursor: undefined }])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [question(8)])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [{ ...question(8), kind: 'mcp_presence' }])).toBe(true);
    expect(control.legacyNeedsRefresh(first, [{ ...question(9), kind: 'terminal_renamed' }])).toBe(false);
    defined(connections[0]).subscriber.onReset?.();
    expect(refresh).toHaveBeenCalledExactlyOnceWith(first);
  });
});
