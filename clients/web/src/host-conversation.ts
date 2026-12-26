/**
 * HS2-5Z8HY5 (docs/40 §40.8 rule 1): a project's `turn_event` and `activity` arrive on its host
 * channel, must-deliver and in publish order. A conversation numbers its output and activity rows
 * from one shared sequence and drops output after a turn's `done`, so both kinds come from this one
 * channel. No other transport delivers them (HS2-H7HB8S).
 *
 * Each event is handed on alone, in channel sequence order, as a one-event change batch. Its
 * `epoch` is the server's change ring epoch, so a replay guard keyed by epoch, store and change
 * cursor drops the copy another open project's channel delivered. A reconnect resumes from the
 * channel cursor and the server resends what was missed; a `reset` (a cursor the server could not
 * resume) asks the caller to re-read its conversations.
 */
import type { ChangeEvent, PollResponse } from './api';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { HOST_STORE_EVENTS_TOPIC } from './realtime-protocol';

/** The conversation kinds the host channel owns for the client. */
export function isHostConversationKind(kind: string): boolean {
  return kind === 'turn_event' || kind === 'activity';
}

/** A mirrored change event of a conversation kind, or undefined. */
export function parseHostConversationEvent(data: unknown): ChangeEvent | undefined {
  if (
    !isRecord(data) ||
    typeof data.kind !== 'string' ||
    !isHostConversationKind(data.kind) ||
    typeof data.store !== 'string' ||
    typeof data.id !== 'string' ||
    typeof data.cursor !== 'number' ||
    !Number.isSafeInteger(data.cursor) ||
    data.cursor <= 0
  )
    return undefined;
  if (data.kind === 'turn_event' && !(isRecord(data.turn) && isRecord(data.turn.event))) return undefined;
  if (data.kind === 'activity' && !(isRecord(data.activity) && typeof data.activity.id === 'string')) return undefined;
  return data as unknown as ChangeEvent;
}

/**
 * The change ring's epoch the server names on each conversation event, shared by every channel of
 * one server run, so another open project's copy of a turn is recognised as a repeat. An older
 * server without it is keyed by the channel's own epoch.
 */
function ringEpoch(data: unknown, channel: RealtimeChannel): string {
  return isRecord(data) && typeof data.epoch === 'string' ? data.epoch : `rt:${channel.cursor.epoch ?? ''}`;
}

export function followHostConversation(
  channel: RealtimeChannel,
  apply: (response: PollResponse) => void,
  reset: () => void,
) {
  const unfollow = channel.subscribe(HOST_STORE_EVENTS_TOPIC, {
    onEvent({ data }) {
      const event = parseHostConversationEvent(data);
      if (!event) return;
      apply({ cursor: event.cursor ?? 0, epoch: ringEpoch(data, channel), events: [event], overflow: false });
    },
    onReset: reset,
  });
  return {
    stop() {
      unfollow();
    },
  };
}
