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
    control.streamReconnected(second);
    expect(connections[1]?.retryIncompatible).toHaveBeenCalledOnce();

    refresh.mockClear();
    control.sync([]);
    control.sync([]);
    expect(connections[1]?.unsubscribe).toHaveBeenCalledOnce();
    emit(1, 15);
    expect(refresh).not.toHaveBeenCalled();
  });

  it('deduplicates resent invalidations without crossing server generations', () => {
    const { control, refresh, connections, emit } = fixture();
    control.sync([first, second, other]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath, other.apiPath]);
    emit(0, 20);
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
    refresh.mockClear();
    // A resent copy refreshes nothing; another server generation's same cursor is its own event.
    emit(0, 20);
    expect(refresh).not.toHaveBeenCalled();
    emit(1, 20);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(other);

    const replacement = { ...first, terminalControlServerId: 'replacement' };
    control.sync([replacement]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath, other.apiPath, first.apiPath]);
    refresh.mockClear();
    emit(2, 2);
    expect(refresh).toHaveBeenCalledExactlyOnceWith(replacement);
  });

  it('forgets applied stamps on a channel reset and retries an incompatible channel on reconnect', () => {
    const { control, refresh, connections, emit } = fixture();
    control.sync([first, second]);
    emit(0, 200);
    refresh.mockClear();
    control.streamReconnected(first);
    expect(connections[0]?.retryIncompatible).toHaveBeenCalledOnce();
    defined(connections[0]).subscriber.onReset?.();
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
    refresh.mockClear();
    // After the reset the same cursor is a new event again.
    emit(0, 200);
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

  it("HS2-C47C43 keys stamps by server run, so a replacement server's reused cursor refreshes", () => {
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
    refresh.mockClear();
    // A resent copy names the same run: no second refresh.
    emitRun(5, 'R1');
    expect(refresh).not.toHaveBeenCalled();
    // A replacement server reuses cursor 5 without any reset in between.
    emitRun(5, 'R2');
    expect(refresh.mock.calls.flat()).toEqual([first, second]);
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
    // An older server without the ring epoch, or a malformed rename, is not applied.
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

  it('opens no channel for an older or unbound paired session', () => {
    const { control, refresh, connections } = fixture();
    control.sync([old, paired, first]);
    expect(connections.map(({ apiPath }) => apiPath)).toEqual([first.apiPath]);
    defined(connections[0]).subscriber.onReset?.();
    expect(refresh).toHaveBeenCalledExactlyOnceWith(first);
  });
});
