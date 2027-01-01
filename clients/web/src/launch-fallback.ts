/**
 * HS2-1D2JED: a new AI chat the person did not point at a provider starts on the first available
 * one in the saved order (the server chooses; `POST /drive/connections` with tool `default`). The
 * reply's `launch` says which providers were passed over; this names them once, in a toast.
 */

import type { LaunchOutcome, SkippedLaunchProvider } from './api';
import { allowanceTime } from './provider-allowances';

/** The request tool that asks the server to choose. */
export const DEFAULT_LAUNCH_TOOL = 'default';

/** The reply's `launch`, or `undefined` when absent or malformed. */
export function parseLaunchOutcome(value: unknown): LaunchOutcome | undefined {
  if (!value || typeof value !== 'object') return undefined;
  const { skipped, all_limited: allLimited } = value as Record<string, unknown>;
  if (!Array.isArray(skipped) || typeof allLimited !== 'boolean') return undefined;
  const providers = skipped.flatMap((item): SkippedLaunchProvider[] => {
    if (!item || typeof item !== 'object') return [];
    const { tool, reason, until_ms: until, message } = item as Record<string, unknown>;
    if (typeof tool !== 'string' || (reason !== 'limited' && reason !== 'failed')) return [];
    return [
      {
        tool,
        reason,
        ...(typeof until === 'number' ? { until_ms: until } : {}),
        ...(typeof message === 'string' ? { message } : {}),
      },
    ];
  });
  return { skipped: providers, all_limited: allLimited };
}

function names(labels: readonly string[]): string {
  return labels.length <= 1 ? (labels[0] ?? '') : `${labels.slice(0, -1).join(', ')} and ${labels.at(-1)}`;
}

/**
 * The sentence that says why `skipped` were passed over, or `undefined` when nothing was. Shared by
 * the launch toast and the Drive button's tooltip (HS2-99S0ME), so both say the same thing.
 */
export function skippedProvidersSentence(
  skipped: readonly SkippedLaunchProvider[],
  label: (tool: string) => string,
  now = Date.now(),
  locale?: string,
): string | undefined {
  if (skipped.length === 0) return undefined;
  if (skipped.length === 1) {
    const [only] = skipped as [SkippedLaunchProvider];
    if (only.reason === 'failed') return `${label(only.tool)} could not start.`;
    return only.until_ms === undefined
      ? `${label(only.tool)} is at its usage limit.`
      : `${label(only.tool)} is at its usage limit until ${allowanceTime(only.until_ms, now, locale)}.`;
  }
  const limited = skipped.every((item) => item.reason === 'limited');
  return limited
    ? `${names(skipped.map((item) => label(item.tool)))} are at their usage limits.`
    : `${names(skipped.map((item) => label(item.tool)))} could not be used.`;
}

/**
 * The one-time toast for a default launch, or `undefined` when the default itself started with
 * nothing to say. `label` names a provider for people.
 */
export function launchFallbackToast(
  started: string,
  launch: LaunchOutcome | undefined,
  label: (tool: string) => string,
  now = Date.now(),
  locale?: string,
): string | undefined {
  if (!launch) return undefined;
  if (launch.all_limited)
    return `Every AI tool looks limited. Started ${label(started)} anyway; it may stop at its limit.`;
  const sentence = skippedProvidersSentence(
    launch.skipped.filter((item) => item.tool !== started),
    label,
    now,
    locale,
  );
  return sentence === undefined ? undefined : `Started on ${label(started)}. ${sentence}`;
}
