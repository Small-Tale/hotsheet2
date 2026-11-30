import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  CONVERSATION_STORAGE_KEY,
  createConversationPersistence,
  loadConversationStates,
  saveConversationStates,
} from './conversation-persistence';

afterEach(() => vi.useRealTimers());

describe('durable AI conversation state (HS2-YHQCS2)', () => {
  it('round-trips completed and in-progress transcript state across client reloads', () => {
    const values = new Map<string, string>(),
      storage = {
        getItem: (key: string) => values.get(key) ?? null,
        setItem: (key: string, value: string) => values.set(key, value),
      };
    const states = {
      chat: {
        messages: [
          { id: 'u1', role: 'user' as const, content: 'Keep this' },
          { id: 'a1', role: 'assistant' as const, content: 'Still here', status: 'completed' as const },
        ],
        activity: [
          { id: 'work', tool: 'Codex', kind: 'edit', summary: 'Changed a file', importance: 'normal' as const },
        ],
        nextSequence: 4,
      },
    };
    saveConversationStates(storage, states);
    expect(loadConversationStates(storage)).toEqual(states);
    expect(values.has(CONVERSATION_STORAGE_KEY)).toBe(true);
  });

  it('HS2-XXP9MM treats denied conversation writes as best effort', () => {
    const storage = {
      setItem() {
        throw new DOMException('Synthetic storage error', 'SecurityError');
      },
    };
    expect(() => {
      saveConversationStates(storage, {});
    }).not.toThrow();
  });

  it('keeps valid skipped-message counts and drops only a corrupt map (HS2-BZB93V)', () => {
    const messages = [
      { id: 'u1', role: 'user', content: 'First' },
      { id: 'a2', role: 'assistant', content: 'Later' },
    ];
    const storage = {
      getItem: () =>
        JSON.stringify({
          kept: { messages, skippedBefore: { a2: 2 } },
          zero: { messages, skippedBefore: { a2: 0 } },
          text: { messages, skippedBefore: { a2: 'two' } },
          list: { messages, skippedBefore: [2] },
          nothing: { messages, skippedBefore: null },
        }),
    };
    const loaded = loadConversationStates(storage);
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
    const storage = {
      getItem: () =>
        JSON.stringify({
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
        }),
    };
    const loaded = loadConversationStates(storage);
    expect(loaded.kept).toEqual({ messages, turnTiming: timing });
    expect(loaded.bare).toEqual({ messages, turnTiming: {} });
    for (const id of ['array', 'id', 'time', 'tool', 'nullTool', 'stamped', 'nothing'])
      expect(loaded[id]).toEqual({ messages });
  });

  it('drops corrupt entries without sacrificing valid conversations', () => {
    const storage = {
      getItem: () =>
        JSON.stringify({
          good: { messages: [{ id: 'u', role: 'user', content: 'hello' }] },
          bad: { messages: [{ id: 1, role: 'robot' }] },
        }),
    };
    expect(loadConversationStates(storage)).toEqual({
      good: { messages: [{ id: 'u', role: 'user', content: 'hello' }] },
    });
    expect(loadConversationStates({ getItem: () => '{broken' })).toEqual({});
  });
});

describe('streamed conversation persistence (HS2-TC93GZ)', () => {
  it('coalesces bursts, writes the latest state, and bounds sustained streams', () => {
    vi.useFakeTimers();
    let latest = 'first';
    const writes: string[] = [];
    const persistence = createConversationPersistence(() => writes.push(latest));
    persistence.schedule();
    vi.advanceTimersByTime(200);
    latest = 'second';
    persistence.schedule();
    expect(writes).toEqual([]);
    vi.advanceTimersByTime(249);
    expect(writes).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(writes).toEqual(['second']);
    for (let elapsed = 0; elapsed < 1_000; elapsed += 100) {
      latest = `stream-${elapsed}`;
      persistence.schedule();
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
    const persistence = createConversationPersistence(() => writes.push(latest));
    persistence.schedule();
    latest = 'complete';
    persistence.flush();
    persistence.flush();
    vi.advanceTimersByTime(2_000);
    expect(writes).toEqual(['complete']);
    latest = 'next turn';
    persistence.schedule();
    persistence.flush();
    expect(writes).toEqual(['complete', 'next turn']);
  });
});
