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
      return AIConversation(props({ turnProgressText: { label, short: label, detail: label } }));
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

  it('advances the stuck banner and the dialog header in place without re-running the app render (HS2-STQPAD)', () => {
    const text = createTurnClockText(),
      root = document.createElement('div');
    let minutes = 5,
      renders = 0;
    roots.push(root);
    document.body.append(root);
    const turnProgressText = {
      label: text.live(() => `No activity for ${minutes}m — may be stuck`),
      short: text.live(() => `May be stuck · no activity for ${minutes}m`),
      detail: text.live(() => `Running Bash · ${minutes}m`),
    };
    const dispose = mount(root, () => {
      renders += 1;
      return AIConversation(
        props({
          presentation: 'dialog',
          turnProgress: {
            state: 'stuck',
            label: 'No activity for 5m — may be stuck',
            short: 'May be stuck · no activity for 5m',
            detail: 'Running Bash · 5m',
            idleMs: 300_000,
            timed: true,
          },
          turnProgressText,
        }),
      );
    });
    const banner = () => root.querySelector('.ai-conversation__turn-progress [data-component="state-banner"]'),
      header = () => root.querySelector('.kui-toolbar-text__description')?.textContent.trim(),
      node = banner();
    expect(banner()?.textContent).toContain('No activity for 5m — may be stuck');
    expect(banner()?.textContent).toContain('Running Bash · 5m');
    expect(header()).toBe('May be stuck · no activity for 5m');
    minutes = 6;
    expect(text.advance()).toBe(false);
    expect(banner()?.textContent).toContain('No activity for 6m — may be stuck');
    expect(banner()?.textContent).toContain('Running Bash · 6m');
    expect(banner()?.textContent).not.toContain('5m');
    expect(header()).toBe('May be stuck · no activity for 6m');
    expect(renders).toBe(1);
    expect(banner()).toBe(node);
    dispose();
  });
});
