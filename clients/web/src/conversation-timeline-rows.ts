import type { ConversationActivity, ConversationMessage, ConversationTimelineGroup } from './ai-conversation';
import { eachKeyPart, RowItemInterner } from './ticket-row-items';

export type ConversationTimelineRow =
  | { kind: 'message'; key: string; message: ConversationMessage; selected: boolean }
  | { kind: 'skipped'; key: string; count: number }
  | {
      kind: 'activity';
      key: string;
      activity: readonly ConversationActivity[];
      selected: boolean;
      expanded: boolean;
    };

interface ConversationTimelineRowOptions {
  selectedIds: ReadonlySet<string>;
  selectedActivity: ReadonlySet<number>;
  skippedBefore: Readonly<Record<string, number>>;
  activityExpanded: (groupId: string) => boolean;
}

/** HS2-P5FKWX: keep the latest exchange in the ordinary morph path across turn completion. */
export function conversationTimelineRows(
  timeline: readonly ConversationTimelineGroup[],
  options: ConversationTimelineRowOptions,
): { history: ConversationTimelineRow[]; latest: ConversationTimelineRow[] } {
  let latestStart = timeline.length;
  while (latestStart > 0) {
    const preceding = timeline[latestStart - 1];
    if (preceding?.kind === 'message' && preceding.message.role === 'user') break;
    latestStart -= 1;
  }

  const history: ConversationTimelineRow[] = [];
  const latest: ConversationTimelineRow[] = [];
  timeline.forEach((group, index) => {
    const rows = index < latestStart ? history : latest;
    if (group.kind === 'message') {
      const { message } = group;
      const skipped = options.skippedBefore[message.id];
      // Kerf's each() requires one element per row. The indicator remains a sibling of its message.
      if (skipped) rows.push({ kind: 'skipped', key: `skipped:${message.id}`, count: skipped });
      rows.push({
        kind: 'message',
        key: `message:${message.id}`,
        message,
        selected: options.selectedIds.has(message.id),
      });
      return;
    }
    const first = group.activity.at(0);
    if (first) {
      rows.push({
        kind: 'activity',
        key: `activity:${first.id}`,
        activity: group.activity,
        selected: options.selectedActivity.has(index),
        expanded: options.activityExpanded(first.id),
      });
    }
  });
  return { history, latest };
}

export function conversationTimelineKey(selectionId: string, presentation: 'dialog' | 'embedded'): string {
  return `conversation/${presentation}/${eachKeyPart(selectionId)}`;
}

// Keep a short render cache across drawer/dialog switches without retaining every opened transcript.
const historyCacheLimit = 8;
const historyCaches = new Map<string, RowItemInterner<ConversationTimelineRow>>();

export function internConversationHistory(
  timelineKey: string,
  history: readonly ConversationTimelineRow[],
): ConversationTimelineRow[] {
  const interner = historyCaches.get(timelineKey) ?? new RowItemInterner<ConversationTimelineRow>();
  historyCaches.delete(timelineKey);
  historyCaches.set(timelineKey, interner);
  if (historyCaches.size > historyCacheLimit) {
    const oldest = historyCaches.keys().next().value;
    if (oldest !== undefined) historyCaches.delete(oldest);
  }
  return interner.intern(history, ({ key }) => key);
}

export function resetConversationTimelineRows(): void {
  historyCaches.clear();
}
