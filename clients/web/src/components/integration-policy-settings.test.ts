import { describe, expect, it } from 'vitest';

import type { IntegrationStrategyReport } from '../api';
import { integrationAllowDraft } from './integration-policy-interactions';
import { IntegrationPolicySettings } from './integration-policy-settings';

const registry: IntegrationStrategyReport['registry'] = [
  { name: 'serial', implemented: true, ticket: 'HS2-NEY1QH', summary: 'One handoff at a time.' },
  { name: 'batch', implemented: true, ticket: 'HS2-9G0M3V', summary: 'Several handoffs per push.' },
  { name: 'ci-staged', implemented: true, ticket: 'HS2-GT57BQ', summary: 'Staged batches, green SHA to main.' },
  { name: 'pr-review', implemented: true, ticket: 'HS2-SHA5NM', summary: 'One reviewed pull request per ticket.' },
];

const rowOf = (markup: string, mode: string) => {
  const start = markup.indexOf(`data-integration-mode="${mode}"`);
  const next = markup.indexOf('data-integration-mode="', start + 1);
  return markup.slice(start, next === -1 ? undefined : next);
};

describe('IntegrationPolicySettings (HS2-NJZ495, HS2-SVD5WA)', () => {
  it('renders nothing before the policy is read', () => {
    expect(IntegrationPolicySettings({})).toBeNull();
  });

  it('shows each mode with its status and only the commands that apply', () => {
    const markup = String(
      IntegrationPolicySettings({
        report: {
          policy: {
            default: 'serial',
            allowed: [
              {
                strategy: 'batch',
                reason: 'Synthetic throughput',
                circuit_breaker: { max_red_batches: 2 },
              },
            ],
          },
          registry,
        },
      }),
    );
    expect(markup).toContain('Integration policy');
    const serial = rowOf(markup, 'serial'),
      batch = rowOf(markup, 'batch'),
      staged = rowOf(markup, 'ci-staged');
    expect(serial).toContain('data-integration-status="default"');
    expect(serial).toContain('Project default');
    expect(serial).not.toContain('data-action=');
    expect(batch).toContain('Allowed');
    expect(batch).toContain('Reason: Synthetic throughput.');
    expect(batch).toContain('stops after 2 red batches');
    expect(batch).toContain('make-integration-default');
    expect(batch).toContain('withdraw-integration-mode');
    expect(batch).not.toContain('allow-integration-mode');
    expect(staged).toContain('Not allowed');
    expect(staged).toContain('allow-integration-mode');
    expect(staged).not.toContain('make-integration-default');
    expect(markup).not.toContain('integration-allow');
  });

  it('offers Make Default on Serial when another mode is the default, and never Withdraw on the default', () => {
    const markup = String(
      IntegrationPolicySettings({
        report: {
          policy: { default: 'batch', allowed: [{ strategy: 'batch', reason: 'r' }] },
          registry,
        },
        busy: true,
        message: 'Policy changed elsewhere.',
      }),
    );
    expect(rowOf(markup, 'serial')).toContain('Always allowed');
    expect(rowOf(markup, 'serial')).toContain('make-integration-default');
    expect(rowOf(markup, 'serial')).not.toContain('withdraw-integration-mode');
    expect(rowOf(markup, 'batch')).toContain('Project default');
    expect(rowOf(markup, 'batch')).not.toContain('withdraw-integration-mode');
    expect(markup).toContain('disabled');
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('Policy changed elsewhere.');
  });

  it('marks an unimplemented mode and opens the Allow dialog with the staged fields', () => {
    const report: IntegrationStrategyReport = {
      policy: { default: 'serial', allowed: [] },
      registry: registry.map((item) => (item.name === 'batch' ? { ...item, implemented: false } : item)),
    };
    expect(rowOf(String(IntegrationPolicySettings({ report })), 'batch')).toContain('Not implemented');
    expect(rowOf(String(IntegrationPolicySettings({ report })), 'batch')).not.toContain('allow-integration-mode');
    const dialog = String(
      IntegrationPolicySettings({ report, allow: integrationAllowDraft('ci-staged'), message: 'Refused.' }),
    );
    expect(dialog).toContain('data-dialog-component="integration-allow"');
    expect(dialog).toContain('Allow CI Staged Integration');
    expect(dialog).toContain('name="integration-allow-reason"');
    expect(dialog).toContain('name="integration-allow-staging_branch"');
    expect(dialog).toContain('save-integration-allow');
    expect(dialog).toContain('cancel-integration-allow');
    expect(dialog.split('Refused.').length - 1).toBe(1);
    const batchDialog = String(IntegrationPolicySettings({ report, allow: integrationAllowDraft('batch') }));
    expect(batchDialog).not.toContain('integration-allow-staging_branch');
    expect(batchDialog).toContain('integration-allow-max_red_batches');
  });

  it('HS2-SHA5NM lists PR Review after CI Staged and allows it with a reason alone', () => {
    const report: IntegrationStrategyReport = { policy: { default: 'serial', allowed: [] }, registry };
    const markup = String(IntegrationPolicySettings({ report }));
    const order = ['serial', 'batch', 'ci-staged', 'pr-review'].map((mode) =>
      markup.indexOf(`data-integration-mode="${mode}"`),
    );
    expect(order.every((at, index) => at > (order[index - 1] ?? -1))).toBe(true);
    const review = rowOf(markup, 'pr-review');
    expect(review).toContain('PR Review');
    expect(review).toContain('One reviewed pull request per ticket.');
    expect(review).toContain('Not allowed');
    expect(review).toContain('allow-integration-mode');
    const dialog = String(IntegrationPolicySettings({ report, allow: integrationAllowDraft('pr-review') }));
    expect(dialog).toContain('Allow PR Review Integration');
    expect(dialog).toContain('name="integration-allow-reason"');
    expect(dialog).not.toContain('integration-allow-staging_branch');
    expect(dialog).not.toContain('integration-allow-max_red_batches');
    expect(dialog).not.toContain('integration-allow-max_red_minutes');
    const asDefault = String(
      IntegrationPolicySettings({
        report: { ...report, policy: { default: 'pr-review', allowed: [{ strategy: 'pr-review', reason: 'Review' }] } },
      }),
    );
    expect(rowOf(asDefault, 'pr-review')).toContain('Project default');
    expect(rowOf(asDefault, 'pr-review')).toContain('Reason: Review.');
    expect(rowOf(asDefault, 'pr-review')).not.toContain('withdraw-integration-mode');
  });
});
