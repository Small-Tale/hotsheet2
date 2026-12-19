/*
 * Streamed AI output updates only its own bubble (HS2-G2AN7J). The streaming assistant message's
 * Markdown host is a client-updated slot (`data-morph-skip-children`, Kerf's documented hatch for
 * one): the app render creates it with the full text and drops the hatch when the turn ends, and
 * between those renders `syncConversationStreams` writes each chunk into it. A chunk therefore no
 * longer re-renders the whole app, including the ticket list.
 */

import { morph, raw } from 'kerfjs';

import type { ConversationMessage, ConversationState, ConversationTurnTiming } from './ai-conversation';
import { CONVERSATION_STREAM_ATTRIBUTE, renderMarkdown } from './components/markdown-preview';

function sameFiles(left: ConversationMessage['files'], right: ConversationMessage['files']) {
  if (left === right) return true;
  if (!left || !right || left.length !== right.length) return false;
  return left.every((file, index) => JSON.stringify(file) === JSON.stringify(right[index]));
}

/** Timings that differ only in the last-activity stamp, which the turn clock re-renders each second. */
function sameRenderedTiming(left: ConversationTurnTiming | undefined, right: ConversationTurnTiming | undefined) {
  if (left === right) return true;
  if (!left || !right) return false;
  return JSON.stringify({ ...left, lastEventAt: 0 }) === JSON.stringify({ ...right, lastEventAt: 0 });
}

/**
 * The id of the streaming assistant message when the only rendered change from `previous` to
 * `next` is more text in that message (an `output` chunk), else undefined. Anything else (a new or
 * finished message, files, usage, progress, activity, an error) needs the app render.
 */
export function streamedContentOnly(
  previous: ConversationState | undefined,
  next: ConversationState,
): string | undefined {
  if (!previous || previous === next) return undefined;
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)]) as Set<keyof ConversationState>;
  for (const key of keys) {
    if (key === 'messages') continue;
    if (key === 'turnTiming') {
      if (!sameRenderedTiming(previous.turnTiming, next.turnTiming)) return undefined;
      continue;
    }
    if (!Object.is(previous[key], next[key])) return undefined;
  }
  if (previous.messages.length !== next.messages.length) return undefined;
  let changed: string | undefined;
  for (let index = 0; index < next.messages.length; index += 1) {
    const before = previous.messages[index],
      after = next.messages[index];
    if (before === after) continue;
    if (
      !before ||
      !after ||
      changed !== undefined ||
      before.id !== after.id ||
      after.id !== next.activeAssistantId ||
      before.role !== 'assistant' ||
      after.role !== 'assistant' ||
      before.status !== 'streaming' ||
      after.status !== 'streaming' ||
      // An empty bubble shows the awaiting spinner (or an empty preview), a different structure.
      !before.content.trim() ||
      before.content === after.content ||
      before.sequence !== after.sequence ||
      before.usage !== after.usage ||
      !sameFiles(before.files, after.files)
    )
      return undefined;
    changed = after.id;
  }
  return changed;
}

/**
 * Whether `previous` to `next` changes only the running turn's progress text and timing
 * (HS2-BWXC69): a `native_activity` event or another stamped turn event that adds no message.
 * The chat shows those through value holes over the conversation state (the progress line, the
 * dialog header's short progress, the tab or tile summary; HS2-AP0W1V), so such a change needs the
 * app render only when a plain value the last render recorded went stale.
 */
export function liveTurnChangeOnly(previous: ConversationState | undefined, next: ConversationState): boolean {
  if (!previous || previous === next || previous.messages !== next.messages) return false;
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)]) as Set<keyof ConversationState>;
  for (const key of keys)
    if (key !== 'progress' && key !== 'turnTiming' && !Object.is(previous[key], next[key])) return false;
  return true;
}

/**
 * The streaming message's id when `previous` to `next` adds only streamed text apart from the
 * running turn's progress text and timing (HS2-BWXC69): a server stamps every output chunk with the
 * tool in flight, which the progress line shows through value holes.
 */
export function streamedContentApartFromTurn(
  previous: ConversationState | undefined,
  next: ConversationState,
): string | undefined {
  if (!previous) return undefined;
  const neutral: ConversationState = { ...next };
  if (Object.hasOwn(previous, 'progress')) neutral.progress = previous.progress;
  else delete neutral.progress;
  if (Object.hasOwn(previous, 'turnTiming')) neutral.turnTiming = previous.turnTiming;
  else delete neutral.turnTiming;
  return streamedContentOnly(previous, neutral);
}

/** The text each stream host last showed, so an unchanged host is never re-rendered. */
const renderedContent = new WeakMap<Element, string>();

function streamingContent(states: Readonly<Record<string, ConversationState>>, messageId: string) {
  for (const state of Object.values(states))
    if (state.activeAssistantId === messageId)
      return state.messages.find((message) => message.id === messageId)?.content;
  return undefined;
}

/**
 * Write each streaming message's current text into its live bubble under `root`. Idempotent: a
 * host already showing that text is left alone. Returns whether any bubble changed, so the caller
 * keeps the transcript following its end.
 */
export function syncConversationStreams(
  root: ParentNode,
  states: Readonly<Record<string, ConversationState>>,
): boolean {
  let changed = false;
  for (const host of root.querySelectorAll<HTMLElement>(`[${CONVERSATION_STREAM_ATTRIBUTE}]`)) {
    const content = streamingContent(states, host.getAttribute(CONVERSATION_STREAM_ATTRIBUTE) ?? '');
    if (!content?.trim() || renderedContent.get(host) === content) continue;
    // renderMarkdown escapes raw HTML and constrains URL schemes, exactly as MarkdownPreview renders it.
    // eslint-disable-next-line kerfjs/no-raw-with-dynamic-arg -- renderMarkdown sanitizes this HTML upstream (HS2-W0DHRP)
    morph(host, raw(renderMarkdown(content)));
    renderedContent.set(host, content);
    changed = true;
  }
  return changed;
}
