import { mount, signal } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { AdvisoryClaimStatus } from '../api';
import { AdvisoryClaimNotice, type AdvisoryClaimNoticeProps } from './advisory-claim-notice';

const worker = 'synthetic-worker';
const operationId = 'synthetic-operation';
const owned: AdvisoryClaimStatus = {
  projection: {
    claims: [{ worker, operation_id: operationId, expires_unix_ms: Date.now() + 30 * 60_000 }],
    conflicted: false,
    invalid_markers: 0,
  },
  provisional: false,
  remote_verified: true,
  automatic_handoff_safe: true,
  pending_operation_ids: [],
  pending_operations: [],
};

function mountNotice(initial: Partial<AdvisoryClaimNoticeProps> = {}) {
  const root = document.createElement('div');
  document.body.append(root);
  const props = signal<AdvisoryClaimNoticeProps>({ loading: false, busy: false, worker, operationId, ...initial });
  const dispose = mount(root, () => AdvisoryClaimNotice(props.value));
  return {
    button: (action: string) => root.querySelector<HTMLButtonElement>(`button[data-action="${action}"]`),
    update: (patch: Partial<AdvisoryClaimNoticeProps>) => {
      props.value = { ...props.value, ...patch };
    },
    dispose: () => {
      dispose();
      root.remove();
    },
  };
}

describe('HS2-7M1NET advisory claim action identity', () => {
  it('keeps the same live Refresh control from owned through busy and settled states', () => {
    const notice = mountNotice({ status: owned });
    try {
      const refresh = notice.button('advisory-refresh');
      const renew = notice.button('advisory-renew');
      const release = notice.button('advisory-release');
      expect(refresh?.disabled).toBe(false);
      expect(renew?.disabled).toBe(false);
      expect(release?.disabled).toBe(false);

      notice.update({ busy: true });
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(refresh?.disabled).toBe(true);
      expect(refresh?.dataset.action).toBe('advisory-refresh');
      expect(notice.button('advisory-renew')).toBeNull();
      expect(notice.button('advisory-release')).toBeNull();
      expect(renew?.isConnected).toBe(false);
      expect(release?.isConnected).toBe(false);

      notice.update({ busy: false });
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(refresh?.disabled).toBe(false);
      expect(refresh?.dataset.action).toBe('advisory-refresh');
      expect(notice.button('advisory-renew')?.disabled).toBe(false);
      expect(notice.button('advisory-release')?.disabled).toBe(false);

      notice.update({ status: { ...owned, projection: { ...owned.projection, conflicted: true } } });
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(notice.button('advisory-renew')).toBeNull();
      expect(notice.button('advisory-release')?.disabled).toBe(false);
      notice.update({ status: { ...owned, provisional: true } });
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(notice.button('advisory-release')).toBeNull();
    } finally {
      notice.dispose();
    }
  });

  it('keeps explicit claim and provisional claim from reusing one another or Refresh', () => {
    const notice = mountNotice({ status: { ...owned, projection: { ...owned.projection, claims: [] } } });
    try {
      const refresh = notice.button('advisory-refresh');
      const claim = notice.button('advisory-claim');
      expect(claim?.textContent.trim()).toBe('Claim Advisory');
      notice.update({ status: undefined, error: 'Provider unavailable', unreachable: true });
      const provisional = notice.button('advisory-claim');
      expect(provisional?.textContent.trim()).toBe('Claim Provisionally');
      expect(provisional).not.toBe(claim);
      expect(claim?.isConnected).toBe(false);
      expect(notice.button('advisory-refresh')).toBe(refresh);
      notice.update({ busy: true });
      expect(notice.button('advisory-claim')).toBeNull();
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(refresh?.disabled).toBe(true);
      notice.update({ busy: false, unreachable: false });
      expect(notice.button('advisory-claim')).toBeNull();
      expect(notice.button('advisory-refresh')).toBe(refresh);
      expect(refresh?.disabled).toBe(false);
    } finally {
      notice.dispose();
    }
  });
});
