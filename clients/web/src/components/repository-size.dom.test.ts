import { afterEach, describe, expect, it } from 'vitest';

import type { CompactionPlan, RepositorySizeEntry, RepositorySizeReport } from '../api';
import { hostOnlyActionMessage } from '../host-only-actions';
import { RepositorySize } from './repository-size';

const store: RepositorySizeEntry = {
  kind: 'ticket_store',
  connection_id: 'abc123',
  provider: 'git',
  label: 'synthetic.hs2',
  locator: '/work/synthetic.hs2',
  status: 'measured',
  git: { loose_objects: 0, loose_bytes: 0, packed_objects: 1, packs: 1, packed_bytes: 10, total_bytes: 10 },
  attachments: { bytes: 5, files: 1, truncated: false },
  shared_with_code: false,
  level: 'ok',
};
const report: RepositorySizeReport = {
  checkout_id: 'synthetic-1a2b3c',
  thresholds: { warning_bytes: 5_000_000_000, critical_bytes: 10_000_000_000 },
  level: 'ok',
  entries: [store],
};
const plan: CompactionPlan = {
  head: 'a'.repeat(40),
  branch: 'main',
  min_age_days: 90,
  oversized_bytes: 10,
  candidates: [
    {
      ticket_id: 'one',
      ticket_slug: 'SYN-ONE',
      attachment_id: 'att',
      filename: 'old.png',
      path: 'attachments/one/att/old.png',
      bytes: 12,
      sha256: 'b'.repeat(64),
      reason: 'oversized',
    },
  ],
  reclaimable_payload_bytes: 12,
  fingerprint: 'c'.repeat(64),
};

function mount(hostActionsAvailable: boolean) {
  document.body.innerHTML = String(
    RepositorySize({
      state: { status: 'ready', report },
      compaction: { status: 'ready', source: 'abc123', plan },
      hostActionsAvailable,
    }),
  );
  const form = document.querySelector<HTMLFormElement>('form[data-source="abc123"]')!;
  const submit = form.querySelector<HTMLButtonElement>('button[type="submit"]')!;
  const field = (name: string) => form.querySelector(`[name="${name}"]`)!;
  return { form, submit, field };
}

afterEach(() => {
  document.body.replaceChildren();
});

describe('repository compaction on a remote client (HS2-9H01J2)', () => {
  it('keeps the plan readable but disables the execute form with the host-only reason', () => {
    const reason = hostOnlyActionMessage('repository-compaction');
    const { form, submit, field } = mount(false);
    expect(document.body.textContent).toContain('SYN-ONE: old.png');
    expect(submit.disabled).toBe(true);
    expect(submit.title).toBe(reason);
    expect(field('backup').hasAttribute('disabled')).toBe(true);
    expect(field('confirm').hasAttribute('disabled')).toBe(true);
    expect(form.textContent).toContain(reason);
  });

  it('leaves the execute form enabled on the host', () => {
    const { form, submit, field } = mount(true);
    expect(submit.disabled).toBe(false);
    expect(submit.hasAttribute('title')).toBe(false);
    expect(field('backup').hasAttribute('disabled')).toBe(false);
    expect(field('confirm').hasAttribute('disabled')).toBe(false);
    expect(form.textContent).not.toContain(hostOnlyActionMessage('repository-compaction'));
  });
});
