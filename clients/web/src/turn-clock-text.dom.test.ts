import { mount, signal } from 'kerfjs';
import { afterEach, describe, expect, it } from 'vitest';

import { AIConversation, type AIConversationProps } from './components/ai-conversation';
import { createTurnClockText } from './turn-clock-text';

const roots: HTMLElement[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) root.remove();
});

const props = (overrides: Partial<AIConversationProps>): AIConversationProps => ({
  open: true,
  tool: 'Codex',
  presentation: 'embedded',
  draft: '',
  busy: true,
  interruptible: true,
  messages: [{ id: 'q', role: 'user', content: 'Run the suite.', status: 'completed' }],
  turnProgress: { state: 'working', label: 'Working · 1s · last activity just now', short: 'Working · 1s', idleMs: 0 },
  ...overrides,
});

describe('running-turn progress line as a value hole (HS2-AP0W1V)', () => {
  it('advances the line at each tick without re-running the app render', () => {
    const text = createTurnClockText(),
      lastActivity = signal('just now'),
      root = document.createElement('div');
    let seconds = 1,
      renders = 0;
    roots.push(root);
    document.body.append(root);
    const label = text.live(() => `Working · ${seconds}s · last activity ${lastActivity.value}`);
    const dispose = mount(root, () => {
      renders += 1;
      return AIConversation(props({ turnProgressLabel: label }));
    });
    const line = () => root.querySelector('.ai-conversation__turn-progress')?.textContent.trim();
    const node = root.querySelector('.ai-conversation__turn-progress');
    expect(line()).toBe('Working · 1s · last activity just now');
    for (let tick = 2; tick <= 5; tick += 1) {
      seconds = tick;
      expect(text.advance()).toBe(false);
    }
    expect(line()).toBe('Working · 5s · last activity just now');
    // Stream activity between ticks updates the same text.
    lastActivity.value = '8s ago';
    expect(line()).toBe('Working · 5s · last activity 8s ago');
    // The truncated badge keeps a full-text tooltip that follows the value.
    expect(root.querySelector('.ai-conversation__turn-progress [title]')?.getAttribute('title')).toBe(
      'Working · 5s · last activity 8s ago',
    );
    expect(renders).toBe(1);
    expect(root.querySelector('.ai-conversation__turn-progress')).toBe(node);
    dispose();
  });

  it('shows the render-time label when no bound label is given, as the demo renders it', () => {
    const root = document.createElement('div');
    roots.push(root);
    document.body.append(root);
    const dispose = mount(root, () => AIConversation(props({})));
    expect(root.querySelector('.ai-conversation__turn-progress')?.textContent.trim()).toBe(
      'Working · 1s · last activity just now',
    );
    dispose();
  });
});
