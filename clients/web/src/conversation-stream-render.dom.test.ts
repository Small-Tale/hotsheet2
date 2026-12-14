import { mount, signal } from 'kerfjs';
import { html } from 'kerfjs/html';
import { afterEach, describe, expect, it } from 'vitest';

import {
  applyConversationEvent,
  beginConversationTurn,
  type ConversationState,
  EMPTY_CONVERSATION,
} from './ai-conversation';
import { MarkdownPreview } from './components/markdown-preview';
import { syncConversationStreams } from './conversation-stream-render';
import { trackReactiveRead } from './track-reactive-read';

const output = (content: string) => ({ type: 'output' as const, content, truncated: false });

/**
 * A Kerf mount that renders one conversation's messages the way AIConversation does: a streaming
 * assistant message gets the stream host. `revision` stands for the app render.
 */
function app(states: { value: Partial<Record<string, ConversationState>> }) {
  const root = document.createElement('div'),
    revision = signal(0);
  document.body.append(root);
  const dispose = mount(root, () => {
    trackReactiveRead(revision.value);
    const state = states.value.chat ?? EMPTY_CONVERSATION;
    return html`<section class="transcript">
      ${state.messages.map(
        (message) =>
          html`<article data-key="${message.id}">
            ${
              message.content
                ? MarkdownPreview({
                    source: message.content,
                    streamingMessageId:
                      message.role === 'assistant' && message.status === 'streaming' ? message.id : undefined,
                  })
                : html`<span class="awaiting">Awaiting response</span>`
            }
          </article>`,
      )}
    </section>`;
  });
  return {
    root,
    render: () => {
      revision.value += 1;
    },
    dispose: () => {
      dispose();
      root.remove();
    },
  };
}

const text = (root: HTMLElement) =>
  [...root.querySelectorAll('article')].map((article) => article.textContent.replace(/\s+/g, ' ').trim());

let cleanup: (() => void) | undefined;
afterEach(() => {
  cleanup?.();
  cleanup = undefined;
});

describe('syncConversationStreams (HS2-G2AN7J)', () => {
  it('writes every chunk into the bubble between app renders and hands it back when the turn ends', () => {
    const states = { value: { chat: beginConversationTurn(EMPTY_CONVERSATION, 'turn-1', 'Ask', 1) } };
    const view = app(states);
    cleanup = view.dispose;
    states.value = { chat: applyConversationEvent(states.value.chat, output('Streaming'), 'turn-1') };
    view.render();
    const host = view.root.querySelector<HTMLElement>('[data-conversation-stream]')!;
    expect(host.hasAttribute('data-morph-skip-children')).toBe(true);
    expect(text(view.root)).toEqual(['Ask', 'Streaming']);
    // The first sync adopts the host the app render created; nothing else changes it.
    syncConversationStreams(view.root, states.value);
    expect(syncConversationStreams(view.root, states.value)).toBe(false);

    const chunks = [' one', ' two', '\n\n- a list', '\n- in order', ' three'];
    for (const chunk of chunks) {
      states.value = { chat: applyConversationEvent(states.value.chat, output(chunk), 'turn-1') };
      expect(syncConversationStreams(view.root, states.value)).toBe(true);
    }
    // No app render ran, yet the bubble is complete and in order, and it is the same node.
    expect(view.root.querySelector('[data-conversation-stream]')).toBe(host);
    expect(host.querySelectorAll('li')).toHaveLength(2);
    expect(text(view.root)).toEqual(['Ask', 'Streaming one two a list in order three']);

    // An app render mid-stream keeps the bubble the sync wrote.
    view.render();
    expect(text(view.root)).toEqual(['Ask', 'Streaming one two a list in order three']);

    // A chunk the app render path applied (not synced) is caught up by the post-render sync.
    states.value = { chat: applyConversationEvent(states.value.chat, output(' four'), 'turn-1') };
    view.render();
    expect(text(view.root)).toEqual(['Ask', 'Streaming one two a list in order three']);
    expect(syncConversationStreams(view.root, states.value)).toBe(true);
    expect(text(view.root)).toEqual(['Ask', 'Streaming one two a list in order three four']);

    // The turn ends: the template drops the hatch and owns the final text again.
    states.value = {
      chat: applyConversationEvent(states.value.chat, output(' five'), 'turn-1'),
    };
    states.value = {
      chat: applyConversationEvent(states.value.chat, { type: 'done', reason: 'completed' }, 'turn-1'),
    };
    view.render();
    expect(view.root.querySelector('[data-conversation-stream]')).toBeNull();
    expect(view.root.querySelector('[data-morph-skip-children]')).toBeNull();
    expect(text(view.root)).toEqual(['Ask', 'Streaming one two a list in order three four five']);
    expect(syncConversationStreams(view.root, states.value)).toBe(false);
  });

  it('leaves hosts alone whose message is not streaming in any conversation', () => {
    const root = document.createElement('div');
    root.innerHTML = '<div data-conversation-stream="gone"><p>kept</p></div>';
    expect(syncConversationStreams(root, {})).toBe(false);
    expect(root.textContent).toBe('kept');
  });

  it('renders the same sanitized Markdown as MarkdownPreview', () => {
    let state = applyConversationEvent(
      beginConversationTurn(EMPTY_CONVERSATION, 'turn-1', 'Ask', 1),
      output('Start'),
      'turn-1',
    );
    const root = document.createElement('div'),
      id = state.activeAssistantId!;
    root.innerHTML = `<div data-conversation-stream="${id}"></div>`;
    state = applyConversationEvent(
      state,
      output(' <img src=x onerror=alert(1)> [link](javascript:alert(1))'),
      'turn-1',
    );
    syncConversationStreams(root, { chat: state });
    expect(root.querySelector('img')).toBeNull();
    expect(root.querySelector('a')?.getAttribute('href')).toBe('#');
  });
});
