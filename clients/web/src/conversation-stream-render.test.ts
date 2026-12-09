import { describe, expect, it } from 'vitest';

import {
  applyConversationEvent,
  beginConversationTurn,
  type ConversationState,
  EMPTY_CONVERSATION,
} from './ai-conversation';
import { streamedContentOnly } from './conversation-stream-render';

const output = (content: string, files?: unknown[]) => ({
  type: 'output' as const,
  content,
  truncated: false,
  ...(files ? { files } : {}),
});

function running(): ConversationState {
  return beginConversationTurn(EMPTY_CONVERSATION, 'turn-1', 'Stream a long answer', 1_000);
}

function activeId(state: ConversationState) {
  return state.activeAssistantId!;
}

describe('streamedContentOnly (HS2-G2AN7J)', () => {
  it('names the streaming message for each chunk after the first, across server-stamped timing', () => {
    let state = applyConversationEvent(running(), output('Streaming'), 'turn-1', { at_ms: 2_000 }, 2_000);
    const id = activeId(state);
    for (let index = 0; index < 5; index += 1) {
      const next = applyConversationEvent(state, output(` chunk ${index}`), 'turn-1', { at_ms: 3_000 + index }, 3_000);
      expect(streamedContentOnly(state, next)).toBe(id);
      state = next;
    }
    expect(state.messages.at(-1)?.content).toBe('Streaming chunk 0 chunk 1 chunk 2 chunk 3 chunk 4');
  });

  it('needs the app render for the first chunk, which replaces the awaiting spinner', () => {
    const before = running(),
      after = applyConversationEvent(before, output('First'), 'turn-1');
    expect(streamedContentOnly(before, after)).toBeUndefined();
    // Whitespace alone renders the empty preview, not the Markdown host.
    const blank = applyConversationEvent(before, output('  '), 'turn-1');
    expect(streamedContentOnly(blank, applyConversationEvent(blank, output('text'), 'turn-1'))).toBeUndefined();
  });

  it('needs the app render when anything but the streaming text changes', () => {
    const streaming = applyConversationEvent(running(), output('Streaming'), 'turn-1');
    const cases: [string, ConversationState][] = [
      ['done', applyConversationEvent(streaming, { type: 'done', reason: 'completed' }, 'turn-1')],
      ['usage', applyConversationEvent(streaming, { type: 'usage', tokens_in: 10, tokens_out: 5 }, 'turn-1')],
      ['progress', applyConversationEvent(streaming, { type: 'permission_asked' }, 'turn-1')],
      [
        'files',
        applyConversationEvent(streaming, output(' more', [{ id: 'f1', name: 'a.ts', path: 'a.ts' }]), 'turn-1'),
      ],
      ['error', { ...streaming, error: 'failed' }],
      [
        'activity',
        { ...streaming, activity: [{ id: 'a', tool: 'codex', kind: 'x', summary: 'y', importance: 'low' }] },
      ],
      [
        'in-flight tool',
        applyConversationEvent(
          streaming,
          output(' more'),
          'turn-1',
          { at_ms: 5_000, in_flight_tool: { name: 'Bash', started_at_ms: 4_000, count: 1 } },
          5_000,
        ),
      ],
      ['new message', beginConversationTurn(streaming, 'turn-2', 'next', 6_000)],
    ];
    for (const [label, next] of cases)
      expect([label, streamedContentOnly(streaming, next)]).toEqual([label, undefined]);
  });

  it('needs the app render for a second changed message, a reordered transcript or no previous state', () => {
    const streaming = applyConversationEvent(running(), output('Streaming'), 'turn-1'),
      next = applyConversationEvent(streaming, output(' more'), 'turn-1');
    const userEdited = {
      ...next,
      messages: next.messages.map((message) =>
        message.role === 'user' ? { ...message, content: `${message.content}!` } : message,
      ),
    };
    expect(streamedContentOnly(streaming, userEdited)).toBeUndefined();
    expect(streamedContentOnly(streaming, { ...next, messages: [...next.messages].reverse() })).toBeUndefined();
    expect(streamedContentOnly(streaming, { ...next, messages: next.messages.slice(1) })).toBeUndefined();
    expect(streamedContentOnly(undefined, next)).toBeUndefined();
    expect(streamedContentOnly(next, next)).toBeUndefined();
    // A message that is not the active one (a finished turn's) is never streamed in place.
    expect(streamedContentOnly(streaming, { ...next, activeAssistantId: undefined })).toBeUndefined();
  });
});
