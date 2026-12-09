/**
 * HS2-NAR3Y0: "Continue with" the next available provider on a chat whose provider is at its limit
 * and on a terminal's limit halt (design v1 of HS2-1D2JED). The server lists the project's saved
 * provider order with each provider's machine capacity reading (the checkout's
 * `ai/launch-availability` read); a `tool_capacity` change event says when to read it again.
 * These pure rules decide what the banner and the halt popup offer:
 *
 * - The next available provider is the first one in the saved order that is not the blocked one
 *   and does not read Limited. Degraded and Unknown count, as in the default-launch walk.
 * - The offer shows only while the blocked provider still reads Limited. Once it reads Available
 *   again (its reset passed, a later turn recovered it) the offer hides, and so does the limit
 *   failure of a chat that failed while its provider read Limited (the maintainer's note).
 * - Nothing here blocks retrying the original chat, and Continue is never automatic.
 */

import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

export type ProviderCapacityState = 'available' | 'limited' | 'degraded' | 'unknown';

/** One provider of the saved order with its capacity reading. */
export interface ProviderAvailability {
  tool: string;
  state: ProviderCapacityState;
  /** When a limited provider's limit resets, in Unix milliseconds. */
  until_ms?: number;
}

/** `GET /checkouts/{reference}/ai/launch-availability`. */
export interface LaunchAvailability {
  providers: ProviderAvailability[];
}

/** The host change event a changed capacity reading sends. */
export const TOOL_CAPACITY_EVENT = 'tool_capacity';

const STATES: readonly string[] = ['available', 'limited', 'degraded', 'unknown'];

export const parseLaunchAvailability: ResponseParser<LaunchAvailability> = (value) => {
  const providers = (value as { providers?: unknown } | null)?.providers;
  if (!Array.isArray(providers)) throw new ServerResponseShapeError('launch availability');
  return {
    providers: providers.map((item: unknown): ProviderAvailability => {
      const { tool, state, until_ms: until } = (item ?? {}) as Record<string, unknown>;
      if (typeof tool !== 'string' || typeof state !== 'string' || !STATES.includes(state))
        throw new ServerResponseShapeError('launch availability');
      if (until !== undefined && (typeof until !== 'number' || !Number.isFinite(until)))
        throw new ServerResponseShapeError('launch availability');
      return {
        tool,
        state: state as ProviderCapacityState,
        ...(typeof until === 'number' ? { until_ms: until } : {}),
      };
    }),
  };
};

/** Whether `tool` reads Limited at `now`: a Limited reading whose reset has passed does not. */
export function readsLimited(availability: LaunchAvailability, tool: string, now: number): boolean {
  const reading = availability.providers.find((item) => item.tool === tool);
  return reading?.state === 'limited' && (reading.until_ms === undefined || reading.until_ms > now);
}

/** The first provider of the saved order, other than `from`, that does not read Limited. */
export function nextAvailableProvider(availability: LaunchAvailability, from: string, now: number): string | undefined {
  return availability.providers.find((item) => item.tool !== from && !readsLimited(availability, item.tool, now))?.tool;
}

/**
 * The earliest future reset among Limited readings: the one time a reading changes without an
 * event, so the client re-renders then (a local timer, never a network poll).
 */
export function nextResetMs(availability: LaunchAvailability, now: number): number | undefined {
  let earliest: number | undefined;
  for (const item of availability.providers)
    if (item.state === 'limited' && item.until_ms !== undefined && item.until_ms > now)
      earliest = earliest === undefined ? item.until_ms : Math.min(earliest, item.until_ms);
  return earliest;
}

/** The typed limit error types a halt carries (the server's `is_usage_limit` set). */
const LIMIT_ERROR_TYPES: ReadonlySet<string> = new Set(['rate_limit', 'rate_limit_exceeded', 'usage_limit_exceeded']);

export function isLimitHalt(errorType: string): boolean {
  return LIMIT_ERROR_TYPES.has(errorType.trim().toLowerCase());
}

/** A chat as the offer sees it. */
export interface ChatLimitSubject {
  connectionId: string;
  tool: string;
  /** The chat's failure as shown today (`conversationError`), if any. */
  error?: string;
}

/**
 * The chats whose shown failure happened while their provider read Limited. A chat stays until
 * its failure clears (a later turn); one joins when it shows a failure while its provider reads
 * Limited. Returns `previous` itself when nothing changed, so a signal write can be skipped.
 */
export function trackLimitBlockedChats<T extends ChatLimitSubject>(
  previous: ReadonlySet<string>,
  chats: readonly T[],
  availability: (chat: T) => LaunchAvailability | undefined,
  now: number,
): ReadonlySet<string> {
  const next = new Set<string>();
  for (const chat of chats) {
    if (!chat.error) continue;
    const reading = availability(chat);
    if (previous.has(chat.connectionId) || (reading && readsLimited(reading, chat.tool, now)))
      next.add(chat.connectionId);
  }
  return next.size === previous.size && [...next].every((id) => previous.has(id)) ? previous : next;
}

/** What a chat shows: its failure (if still relevant) and the provider Continue names, if any. */
export interface ChatContinueView {
  error?: string;
  continueWith?: string;
}

export function chatContinueView(
  chat: ChatLimitSubject,
  limitBlocked: ReadonlySet<string>,
  availability: LaunchAvailability | undefined,
  now: number,
): ChatContinueView {
  if (!chat.error) return {};
  if (availability && readsLimited(availability, chat.tool, now)) {
    const next = nextAvailableProvider(availability, chat.tool, now);
    return next ? { error: chat.error, continueWith: next } : { error: chat.error };
  }
  // The provider reads Available again: a limit failure is no longer the chat's state.
  if (availability && limitBlocked.has(chat.connectionId)) return {};
  return { error: chat.error };
}

/** The provider a terminal's limit halt can continue on, while its tool still reads Limited. */
export function haltContinueTool(
  halt: { error_type: string },
  tool: string | undefined,
  availability: LaunchAvailability | undefined,
  now: number,
): string | undefined {
  if (!tool || !availability || !isLimitHalt(halt.error_type) || !readsLimited(availability, tool, now)) return;
  return nextAvailableProvider(availability, tool, now);
}
