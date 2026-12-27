/**
 * HS2-7NSYRN: "Continue with <next>" on a terminal's limit halt (HS2-NAR3Y0) opens a new AI shell
 * whose session the server seeds with the halted terminal's transcript, read from the tool's own
 * session record. The `POST /terminals` reply's `seed` says whether it did; the one toast after
 * Continue says so, or says why the new shell opened without it.
 */

import type { TerminalContinueSeed } from './api';

/** The halted terminal a "Continue with" opens a new shell from. */
export interface ContinuedTerminal {
  terminalId: string;
  /** The halted terminal's tool, naming its transcript when the reply does not. */
  tool?: string;
}

const REASONS: readonly string[] = [
  'no_session_record',
  'transcript_unavailable',
  'transcript_empty',
  'target_cannot_receive',
];

/** The reply's `seed`, or `undefined` when absent or malformed. */
export function parseContinueSeed(value: unknown): TerminalContinueSeed | undefined {
  if (!value || typeof value !== 'object') return undefined;
  const { status, source_tool: source, turns, omitted_turns: omitted, reason } = value as Record<string, unknown>;
  if (status !== 'seeded' && status !== 'unseeded') return undefined;
  if (typeof turns !== 'number' || typeof omitted !== 'number') return undefined;
  if (status === 'unseeded' && (typeof reason !== 'string' || !REASONS.includes(reason))) return undefined;
  return {
    status,
    turns,
    omitted_turns: omitted,
    ...(typeof source === 'string' ? { source_tool: source } : {}),
    ...(status === 'unseeded' ? { reason: reason as TerminalContinueSeed['reason'] } : {}),
  };
}

/**
 * The toast after Continue opened a `target` shell, continuing a `source` terminal. `seed` is the
 * reply's account; a server that predates it sends none, and the shell is unseeded.
 */
export function continueSeedToast(seed: TerminalContinueSeed | undefined, target: string, source: string): string {
  if (!seed) return `Opened a ${target} shell without the ${source} transcript.`;
  if (seed.status === 'seeded')
    return seed.omitted_turns > 0
      ? `Continued on ${target} with the latest ${seed.turns} turns of the ${source} transcript.`
      : `Continued on ${target} with the ${source} transcript.`;
  switch (seed.reason) {
    case 'transcript_empty':
      return `Opened a ${target} shell. The ${source} session had no conversation to carry over.`;
    case 'target_cannot_receive':
      return `Opened a ${target} shell without the ${source} transcript. ${target} cannot receive it.`;
    case 'transcript_unavailable':
      return `Opened a ${target} shell without the transcript. ${source} keeps none that Hot Sheet can read.`;
    case 'no_session_record':
    case undefined:
      return `Opened a ${target} shell without the transcript. The ${source} session reported none.`;
  }
}
