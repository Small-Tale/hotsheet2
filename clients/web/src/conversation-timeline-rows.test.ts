import { afterEach, describe, expect, it } from 'vitest';

import type { ConversationTimelineGroup } from './ai-conversation';
import {
  conversationTimelineKey,
  conversationTimelineRows,
  internConversationHistory,
  resetConversationTimelineRows,
} from './conversation-timeline-rows';

const message = (id: string, role: 'user' | 'assistant', content = id): ConversationTimelineGroup => ({
  kind: 'message',
  message: { id, role, content },
});
const activity: ConversationTimelineGroup = {
  kind: 'activity',
  activity: [{ id: 'build', tool: 'codex', kind: 'run', summary: 'Build complete', importance: 'normal' }],
};
const state = {
  selectedIds: new Set<string>(),
  selectedActivity: new Set<number>(),
  skippedBefore: {},
  activityExpanded: () => false,
};

describe('HS2-P5FKWX transcript render rows', () => {
  afterEach(resetConversationTimelineRows);

  it('keeps the current response ordinary at completion and keys it when the next turn starts', () => {
    const user = message('request', 'user');
    const during = conversationTimelineRows([user, message('response', 'assistant', 'Starting')], state);
    const complete = conversationTimelineRows([user, message('response', 'assistant', 'Done')], state);
    expect(during.history.map(({ key }) => key)).toEqual(['message:request']);
    expect(complete.history).toEqual(during.history);
    expect(complete.latest.map(({ key }) => key)).toEqual(['message:response']);

    const next = message('next-request', 'user');
    expect(conversationTimelineRows([user, message('response', 'assistant', 'Done'), next], state)).toMatchObject({
      history: [{ key: 'message:request' }, { key: 'message:response' }, { key: 'message:next-request' }],
      latest: [],
    });
    expect(conversationTimelineRows([message('imported', 'assistant')], state)).toMatchObject({
      history: [],
      latest: [{ key: 'message:imported' }],
    });
  });

  it('interns an equal rebuild and preserves reordered rows unless their actual display changes', () => {
    const request = message('request', 'user');
    const response = message('response', 'assistant');
    const latest = message('latest', 'user');
    const timeline = [request, activity, response, latest];
    const key = conversationTimelineKey('session', 'dialog');
    const first = internConversationHistory(key, conversationTimelineRows(timeline, state).history);
    const equal = internConversationHistory(key, conversationTimelineRows(structuredClone(timeline), state).history);
    expect(equal.every((row, index) => row === first[index])).toBe(true);

    const reordered = internConversationHistory(
      key,
      conversationTimelineRows([response, activity, request, latest], {
        ...state,
        selectedIds: new Set(['response']),
        selectedActivity: new Set([1]),
        activityExpanded: (id) => id === 'build',
        skippedBefore: { request: 2 },
      }).history,
    );
    expect(reordered).toMatchObject([
      { kind: 'message', key: 'message:response', selected: true },
      { kind: 'activity', selected: true, expanded: true },
      { kind: 'skipped', count: 2 },
      { kind: 'message', key: 'message:request', selected: false },
      { kind: 'message', key: 'message:latest' },
    ]);
    expect(reordered[0]).not.toBe(first[2]);
    expect(reordered[1]).not.toBe(first[1]);
    expect(reordered[3]).toBe(first[0]);
    expect(reordered[4]).toBe(first[3]);
  });

  it('scopes history and list identity to the selected conversation and its presentation', () => {
    const rows = conversationTimelineRows([message('request', 'user')], state).history;
    const dialog = conversationTimelineKey('source--ticket', 'dialog');
    const embedded = conversationTimelineKey('source--ticket', 'embedded');
    expect(dialog).not.toBe(embedded);
    expect(dialog).not.toBe(conversationTimelineKey('source_2d__2d_ticket', 'dialog'));
    expect(dialog).not.toContain('--');
    const dialogRows = internConversationHistory(dialog, rows);
    const embeddedRows = internConversationHistory(embedded, structuredClone(rows));
    expect(embeddedRows[0]).not.toBe(dialogRows[0]);
    expect(internConversationHistory(dialog, structuredClone(rows))[0]).toBe(dialogRows[0]);
  });
});
