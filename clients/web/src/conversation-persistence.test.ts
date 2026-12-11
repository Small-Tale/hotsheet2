import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  createConversationPersistence,
  openConversationStorage,
  recoverConversationRecords,
} from './conversation-persistence';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const recoverStates = (states: Record<string, unknown>) =>
  recoverConversationRecords(Object.entries(states).map(([id, state]) => ({ id, state }))).states;

describe('durable AI conversation state (HS2-YHQCS2)', () => {
  it('separately recovers transcripts, drafts and turn state (HS2-QZYZEB)', () => {
    const state = {
      messages: [
        { id: 'u1', role: 'user', content: 'Keep this' },
        { id: 'a1', role: 'assistant', content: 'Still here', status: 'streaming' },
      ],
      activity: [{ id: 'work', tool: 'Codex', kind: 'edit', summary: 'Changed a file', importance: 'normal' }],
      activeAssistantId: 'a1',
      nextSequence: 4,
    };

    expect(
      recoverConversationRecords([
        { id: 'chat', state, draft: 'Unsent text' },
        { id: 'only-draft', draft: 'Keep this draft' },
        { id: 'invalid', state: null, draft: 5 },
        { state },
      ]),
    ).toEqual({
      states: { chat: state },
      drafts: { chat: 'Unsent text', 'only-draft': 'Keep this draft' },
    });
  });

  it('drops only the retired key and falls back to live state when IndexedDB is denied (HS2-QZYZEB)', async () => {
    const removeItem = vi.fn();
    const setItem = vi.fn();
    vi.stubGlobal('localStorage', { removeItem, setItem });
    vi.stubGlobal('indexedDB', {
      open: () => {
        throw new DOMException('Storage denied', 'SecurityError');
      },
    });
    expect(await openConversationStorage()).toBeUndefined();
    expect(removeItem.mock.calls).toEqual([['hotsheet.ai-conversations.v1']]);
    expect(setItem).not.toHaveBeenCalled();
  });

  it('keeps valid skipped-message counts and drops only a corrupt map (HS2-BZB93V)', () => {
    const messages = [
      { id: 'u1', role: 'user', content: 'First' },
      { id: 'a2', role: 'assistant', content: 'Later' },
    ];
    const loaded = recoverStates({
      kept: { messages, skippedBefore: { a2: 2 } },
      zero: { messages, skippedBefore: { a2: 0 } },
      text: { messages, skippedBefore: { a2: 'two' } },
      list: { messages, skippedBefore: [2] },
      nothing: { messages, skippedBefore: null },
    });
    expect(loaded.kept).toEqual({ messages, skippedBefore: { a2: 2 } });
    for (const id of ['zero', 'text', 'list', 'nothing']) expect(loaded[id]).toEqual({ messages });
  });

  it('keeps valid running-turn timing and drops only a corrupt record (HS2-XV1VCR)', () => {
    const messages = [{ id: 'u', role: 'user', content: 'hello' }],
      timing = {
        turnId: 't',
        startedAt: 1,
        lastEventAt: 2,
        inFlightTool: { name: 'Bash', startedAt: 1, count: 1 },
        serverStamped: true,
      };
    const loaded = recoverStates({
      kept: { messages, turnTiming: timing },
      bare: { messages, turnTiming: {} },
      array: { messages, turnTiming: [] },
      id: { messages, turnTiming: { turnId: 3 } },
      time: { messages, turnTiming: { lastEventAt: 'soon' } },
      tool: { messages, turnTiming: { inFlightTool: { name: 'Bash' } } },
      nullTool: { messages, turnTiming: { inFlightTool: null } },
      // HS2-GA5ASE: the server-stamp marker is a boolean.
      stamped: { messages, turnTiming: { serverStamped: 'yes' } },
      nothing: { messages, turnTiming: null },
    });
    expect(loaded.kept).toEqual({ messages, turnTiming: timing });
    expect(loaded.bare).toEqual({ messages, turnTiming: {} });
    for (const id of ['array', 'id', 'time', 'tool', 'nullTool', 'stamped', 'nothing'])
      expect(loaded[id]).toEqual({ messages });
  });

  it('drops corrupt entries without sacrificing valid conversations', () => {
    const loaded = recoverStates({
      good: { messages: [{ id: 'u', role: 'user', content: 'hello' }] },
      bad: { messages: [{ id: 1, role: 'robot' }] },
    });
    expect(loaded).toEqual({
      good: { messages: [{ id: 'u', role: 'user', content: 'hello' }] },
    });
  });
});

describe('streamed conversation persistence (HS2-TC93GZ)', () => {
  it('coalesces bursts, writes the latest state, and bounds sustained streams', () => {
    vi.useFakeTimers();
    let latest = 'first';
    const writes: string[] = [];
    const persistence = createConversationPersistence(() => {
      writes.push(latest);
      return Promise.resolve();
    });
    persistence.schedule('chat');
    vi.advanceTimersByTime(200);
    latest = 'second';
    persistence.schedule('chat');
    expect(writes).toEqual([]);
    vi.advanceTimersByTime(249);
    expect(writes).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(writes).toEqual(['second']);
    for (let elapsed = 0; elapsed < 1_000; elapsed += 100) {
      latest = `stream-${elapsed}`;
      persistence.schedule('chat');
      vi.advanceTimersByTime(100);
    }
    expect(writes).toEqual(['second', 'stream-900']);
    vi.advanceTimersByTime(1_000);
    expect(writes).toHaveLength(2);
  });

  it('flushes the latest state once on completion or page hide and cancels pending timers', () => {
    vi.useFakeTimers();
    let latest = 'partial';
    const writes: string[] = [];
    const persistence = createConversationPersistence(() => {
      writes.push(latest);
      return Promise.resolve();
    });
    persistence.schedule('chat');
    latest = 'complete';
    void persistence.flush();
    void persistence.flush();
    vi.advanceTimersByTime(2_000);
    expect(writes).toEqual(['complete']);
    latest = 'next turn';
    persistence.schedule('chat');
    void persistence.flush();
    expect(writes).toEqual(['complete', 'next turn']);
  });

  it('writes only dirty conversations and keeps failed batches retryable (HS2-QZYZEB)', async () => {
    vi.useFakeTimers();
    const writes = vi
      .fn<(ids: readonly string[]) => Promise<void>>()
      .mockRejectedValueOnce(new DOMException('Storage denied', 'QuotaExceededError'))
      .mockResolvedValue(undefined);
    const persistence = createConversationPersistence(writes);
    persistence.schedule('chat-a');
    persistence.schedule('chat-a');
    persistence.schedule('chat-b');
    await persistence.flush();
    expect(writes.mock.calls).toEqual([[['chat-a', 'chat-b']]]);
    persistence.schedule('chat-c');
    await persistence.flush();
    expect(writes).toHaveBeenLastCalledWith(expect.arrayContaining(['chat-a', 'chat-b', 'chat-c']));
    persistence.schedule('chat-b');
    await persistence.flush();
    expect(writes).toHaveBeenLastCalledWith(['chat-b']);
  });
});
