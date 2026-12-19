import type { AllowedIntegrationStrategy, IntegrationStrategy, IntegrationStrategyPolicy } from '../api';
import { allowanceReason, integrationAllowed } from './development-strategy-settings-interactions';

/** A mode the project can allow: serial is always allowed and never listed. */
export type AllowableIntegration = Exclude<IntegrationStrategy, 'serial'>;

/** The open Allow dialog's fields (HS2-NJZ495), as typed; validated when it saves. */
export interface IntegrationAllowDraft {
  strategy: AllowableIntegration;
  reason: string;
  staging_branch: string;
  max_red_batches: string;
  max_red_minutes: string;
}

export function integrationAllowDraft(strategy: AllowableIntegration): IntegrationAllowDraft {
  return { strategy, reason: '', staging_branch: '', max_red_batches: '', max_red_minutes: '' };
}

/** Apply one Allow dialog field by its `integration-allow-<field>` name; an unknown field changes nothing. */
export function changeIntegrationAllowField(
  draft: IntegrationAllowDraft,
  field: string,
  value: string,
): IntegrationAllowDraft {
  if (field === 'strategy') return draft;
  return field in draft ? { ...draft, [field]: value } : draft;
}

function optionalCount(value: string, label: string): number | undefined {
  if (!value.trim()) return undefined;
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed < 1) throw new Error(`${label} must be a whole number of at least 1.`);
  return parsed;
}

/** Whether a mode falls back to serial through a circuit breaker; pr-review has none (HS2-SHA5NM). */
export function integrationHasCircuitBreaker(strategy: AllowableIntegration): boolean {
  return strategy !== 'pr-review';
}

/**
 * The policy with the dialog's mode allowed, as `coordination strategy-allow` would write it: a required
 * reason, CI Staged's optional staging branch, and optional circuit-breaker limits for a mode that has one.
 * The server validates the rest.
 */
export function allowIntegrationWith(
  policy: IntegrationStrategyPolicy,
  draft: IntegrationAllowDraft,
): IntegrationStrategyPolicy {
  if (integrationAllowed(policy, draft.strategy)) throw new Error('This mode is already allowed.');
  const breaker = integrationHasCircuitBreaker(draft.strategy),
    maxRedBatches = breaker ? optionalCount(draft.max_red_batches, 'Maximum red batches') : undefined,
    maxRedMinutes = breaker ? optionalCount(draft.max_red_minutes, 'Maximum red minutes') : undefined,
    branch = draft.staging_branch.trim();
  const entry: AllowedIntegrationStrategy = {
    strategy: draft.strategy,
    reason: allowanceReason(draft.reason),
    // An empty branch takes the server's default staging branch, as strategy-allow does (HS2-N0KNHK).
    ...(draft.strategy === 'ci-staged' && branch ? { staging_branch: branch } : {}),
    ...(maxRedBatches === undefined && maxRedMinutes === undefined
      ? {}
      : {
          circuit_breaker: {
            ...(maxRedBatches === undefined ? {} : { max_red_batches: maxRedBatches }),
            ...(maxRedMinutes === undefined ? {} : { max_red_minutes: maxRedMinutes }),
          },
        }),
  };
  return { ...policy, allowed: [...policy.allowed, entry] };
}

/** The policy with `strategy` as the project default; only an allowed mode (or serial) can be. */
export function withIntegrationDefault(
  policy: IntegrationStrategyPolicy,
  strategy: IntegrationStrategy,
): IntegrationStrategyPolicy {
  if (!integrationAllowed(policy, strategy)) throw new Error('Allow this mode before making it the default.');
  return { ...policy, default: strategy };
}

/** The policy without `strategy`; the default cannot be withdrawn, as `coordination strategy-disallow` refuses. */
export function withoutIntegration(
  policy: IntegrationStrategyPolicy,
  strategy: AllowableIntegration,
): IntegrationStrategyPolicy {
  if (policy.default === strategy) throw new Error('Make another mode the default before withdrawing this one.');
  return { ...policy, allowed: policy.allowed.filter((entry) => entry.strategy !== strategy) };
}

/** The row status for a mode: the project default, its allowance, or neither. */
export function integrationModeStatus(
  policy: IntegrationStrategyPolicy,
  strategy: IntegrationStrategy,
): { kind: 'default' | 'allowed' | 'not-allowed'; entry?: AllowedIntegrationStrategy } {
  const entry = policy.allowed.find((item) => item.strategy === strategy);
  if (policy.default === strategy) return { kind: 'default', entry };
  if (strategy === 'serial' || entry) return { kind: 'allowed', entry };
  return { kind: 'not-allowed' };
}
