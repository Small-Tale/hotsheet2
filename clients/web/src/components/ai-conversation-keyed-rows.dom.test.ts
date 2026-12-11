import { mount, signal } from 'kerfjs';
import { afterEach, describe, expect, it } from 'vitest';

import { expandedActivityGroups, toggleActivityGroup } from '../conversation-activity-disclosure';
import { createConversationRowFocusContinuity } from '../conversation-row-focus';
import { resetConversationTimelineRows } from '../conversation-timeline-rows';
import { AIConversation, type AIConversationProps } from './ai-conversation';

const disposers: Array<() => void> = [];

afterEach(() => {
  for (const dispose of disposers.splice(0).reverse()) dispose();
  document.body.replaceChildren();
  expandedActivityGroups.value = new Set();
  resetConversationTimelineRows();
});

function mountConversation(selectionId: string) {
  const root = document.createElement('div');
  document.body.append(root);
  const props = signal<AIConversationProps>({
    open: true,
    presentation: 'embedded',
    selectionId,
    tool: 'Codex',
    draft: '',
    busy: true,
    interruptible: false,
    messages: [
      { id: 'first', role: 'user', content: 'First request', sequence: 0 },
      { id: 'previous-answer', role: 'assistant', content: 'Previous answer', status: 'completed', sequence: 2 },
      { id: 'next', role: 'user', content: 'Next request', sequence: 3 },
      { id: 'response', role: 'assistant', content: 'Working', status: 'streaming', sequence: 4 },
    ],
    activity: [
      { id: 'build', tool: 'codex', kind: 'run', summary: 'Build complete', importance: 'normal', sequence: 1 },
    ],
    skippedBefore: { 'previous-answer': 2 },
  });
  disposers.push(mount(root, () => AIConversation(props.value)));
  const focus = createConversationRowFocusContinuity(document);
  disposers.push(focus.wire(root));
  const update = (patch: Partial<AIConversationProps>) => {
    props.value = { ...props.value, ...patch };
    focus.sync();
  };
  return { root, props, focus, update };
}

function query(root: HTMLElement, selector: string): HTMLElement {
  const element = root.querySelector<HTMLElement>(selector);
  if (!element) throw new Error(`Missing rendered element: ${selector}`);
  return element;
}

const historyMessage = '[data-message-id="previous-answer"]';
const latestMessage = '[data-message-id="response"]';
const disclosure = 'button[data-action="toggle-conversation-activity"]';

describe('HS2-P5FKWX keyed conversation history', () => {
  it('keeps past rows stable on composer changes and keeps the latest response in place when a turn ends', () => {
    const { root, props, update } = mountConversation('dialog-thread');
    const history = query(root, historyMessage);
    const skipped = query(root, '[data-key="skipped:previous-answer"]');
    const response = query(root, latestMessage);
    expect(skipped.nextElementSibling).toBe(history);

    update({ draft: 'A new draft', messages: structuredClone(props.value.messages) });
    expect(query(root, historyMessage)).toBe(history);
    expect(query(root, '[data-key="skipped:previous-answer"]')).toBe(skipped);

    update({
      busy: false,
      messages: props.value.messages.map((entry) =>
        entry.id === 'response' ? { ...entry, content: 'Finished', status: 'completed' } : entry,
      ),
    });
    expect(query(root, historyMessage)).toBe(history);
    expect(query(root, latestMessage)).toBe(response);
    expect(response.textContent).toContain('Finished');
  });

  it('maintains message and disclosure focus within the active transcript', () => {
    const { root, focus, update } = mountConversation('focus-thread');
    const history = query(root, historyMessage);
    history.focus();
    expect(document.activeElement).toBe(history);
    update({ selectedMessageIds: ['previous-answer'] });
    expect(document.activeElement).toBe(query(root, historyMessage));
    expect(query(root, historyMessage).getAttribute('aria-selected')).toBe('true');

    const trigger = query(root, disclosure);
    trigger.focus();
    toggleActivityGroup('focus-thread', 'build');
    focus.sync();
    expect(query(root, '[data-key="activity:build"]').dataset.expanded).toBe('true');
    expect(document.activeElement).toBe(query(root, disclosure));
  });

  it('does not restore a changed row after the person moves focus or leaves the transcript', () => {
    const { root, props, update } = mountConversation('first-thread');
    const outside = document.createElement('button');
    document.body.append(outside);
    query(root, historyMessage).focus();
    outside.focus();
    update({ selectedMessageIds: ['previous-answer'] });
    expect(document.activeElement).toBe(outside);

    query(root, historyMessage).focus();
    update({ selectionId: 'another-thread', messages: structuredClone(props.value.messages) });
    expect(document.activeElement).not.toBe(query(root, historyMessage));
  });
});
