import { describe, expect, it } from 'vitest';

import type { IntegrationStrategyPolicy } from '../api';
import {
  allowIntegrationWith,
  changeIntegrationAllowField,
  integrationAllowDraft,
  integrationHasCircuitBreaker,
  integrationModeStatus,
  withIntegrationDefault,
  withoutIntegration,
} from './integration-policy-interactions';

const serialOnly: IntegrationStrategyPolicy = { default: 'serial', allowed: [] };

describe('integration policy edits (HS2-NJZ495)', () => {
  it('allows a mode with its reason, optional staging branch and circuit breaker', () => {
    let draft = integrationAllowDraft('ci-staged');
    for (const [field, value] of [
      ['reason', ' Synthetic staged review '],
      ['staging_branch', ' integration '],
      ['max_red_batches', '2'],
      ['strategy', 'batch'],
      ['unknown', 'x'],
    ] as const)
      draft = changeIntegrationAllowField(draft, field, value);
    expect(draft.strategy).toBe('ci-staged');
    expect(allowIntegrationWith(serialOnly, draft)).toEqual({
      default: 'serial',
      allowed: [
        {
          strategy: 'ci-staged',
          reason: 'Synthetic staged review',
          staging_branch: 'integration',
          circuit_breaker: { max_red_batches: 2 },
        },
      ],
    });
    const batch = changeIntegrationAllowField(integrationAllowDraft('batch'), 'reason', 'Throughput');
    expect(allowIntegrationWith(serialOnly, { ...batch, staging_branch: 'ignored' }).allowed).toEqual([
      { strategy: 'batch', reason: 'Throughput' },
    ]);
  });

  it('HS2-SHA5NM allows pr-review with its reason only: it has no staging branch or circuit breaker', () => {
    let draft = integrationAllowDraft('pr-review');
    for (const [field, value] of [
      ['reason', ' Synthetic review requirement '],
      ['staging_branch', 'integration'],
      ['max_red_batches', '0'],
      ['max_red_minutes', 'x'],
    ] as const)
      draft = changeIntegrationAllowField(draft, field, value);
    expect(integrationHasCircuitBreaker('pr-review')).toBe(false);
    expect(integrationHasCircuitBreaker('batch')).toBe(true);
    expect(integrationHasCircuitBreaker('ci-staged')).toBe(true);
    const allowed = allowIntegrationWith(serialOnly, draft);
    expect(allowed).toEqual({
      default: 'serial',
      allowed: [{ strategy: 'pr-review', reason: 'Synthetic review requirement' }],
    });
    expect(integrationModeStatus(allowed, 'pr-review')).toEqual({ kind: 'allowed', entry: allowed.allowed[0] });
    const reviewDefault = withIntegrationDefault(allowed, 'pr-review');
    expect(integrationModeStatus(reviewDefault, 'pr-review').kind).toBe('default');
    expect(() => withoutIntegration(reviewDefault, 'pr-review')).toThrow('Make another mode');
    expect(withoutIntegration(allowed, 'pr-review')).toEqual(serialOnly);
    expect(() => withIntegrationDefault(serialOnly, 'pr-review')).toThrow('Allow this mode');
  });

  it('refuses a missing reason, a bad limit and an already allowed mode', () => {
    expect(() => allowIntegrationWith(serialOnly, integrationAllowDraft('batch'))).toThrow('Give a reason');
    expect(() =>
      allowIntegrationWith(serialOnly, { ...integrationAllowDraft('batch'), reason: 'r', max_red_minutes: '0' }),
    ).toThrow('Maximum red minutes');
    const allowed: IntegrationStrategyPolicy = { default: 'serial', allowed: [{ strategy: 'batch', reason: 'r' }] };
    expect(() => allowIntegrationWith(allowed, { ...integrationAllowDraft('batch'), reason: 'again' })).toThrow(
      'already allowed',
    );
  });

  it('makes only an allowed mode the default and never withdraws the default', () => {
    const allowed: IntegrationStrategyPolicy = { default: 'serial', allowed: [{ strategy: 'batch', reason: 'r' }] };
    expect(withIntegrationDefault(allowed, 'batch')).toEqual({ ...allowed, default: 'batch' });
    expect(withIntegrationDefault({ ...allowed, default: 'batch' }, 'serial').default).toBe('serial');
    expect(() => withIntegrationDefault(allowed, 'ci-staged')).toThrow('Allow this mode');
    expect(withoutIntegration(allowed, 'batch')).toEqual(serialOnly);
    expect(() => withoutIntegration({ ...allowed, default: 'batch' }, 'batch')).toThrow('Make another mode');
  });

  it('reports each mode as the default, allowed or not allowed', () => {
    const policy: IntegrationStrategyPolicy = { default: 'batch', allowed: [{ strategy: 'batch', reason: 'r' }] };
    expect(integrationModeStatus(policy, 'batch')).toEqual({ kind: 'default', entry: policy.allowed[0] });
    expect(integrationModeStatus(policy, 'serial')).toEqual({ kind: 'allowed', entry: undefined });
    expect(integrationModeStatus(policy, 'ci-staged')).toEqual({ kind: 'not-allowed' });
    expect(integrationModeStatus(serialOnly, 'serial').kind).toBe('default');
  });
});
