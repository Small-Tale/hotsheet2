import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import {
  claimHolderName,
  readableClaimHolder,
  REMOTE_CLAIM_HOLDER,
  UNREADABLE_CLAIM_HOLDER,
  UNREADABLE_CLAIM_HOLDER_MARKER,
} from './claim-holder';

describe('claim holder name (HS2-DQJPW0)', () => {
  it('names a remote server instead of its local worker and keeps local and unknown claims', () => {
    expect(claimHolderName({ claimed_by: 'codex-1', worker_label: 'Worktree 2', claim_origin: 'remote' })).toBe(
      REMOTE_CLAIM_HOLDER,
    );
    expect(claimHolderName({ claimed_by: 'codex-1', worker_label: 'Worktree 2', claim_origin: 'local' })).toBe(
      'Worktree 2',
    );
    expect(claimHolderName({ claimed_by: 'codex-1' })).toBe('codex-1');
    expect(claimHolderName({})).toBe('AI');
  });
});

describe('unreadable claim holder (HS2-T0ENZG)', () => {
  it('names the server marker for an undecryptable label briefly and keeps every other holder', () => {
    expect(
      claimHolderName({ claimed_by: UNREADABLE_CLAIM_HOLDER_MARKER, worker_label: UNREADABLE_CLAIM_HOLDER_MARKER }),
    ).toBe(UNREADABLE_CLAIM_HOLDER);
    expect(readableClaimHolder('Session A')).toBe('Session A');
    expect(readableClaimHolder(UNREADABLE_CLAIM_HOLDER_MARKER)).toBe(UNREADABLE_CLAIM_HOLDER);
  });

  it('matches the marker the server writes', () => {
    const rust = readFileSync(new URL('../../../crates/hotsheet-ticketing/src/claim_gate.rs', import.meta.url), 'utf8');
    expect(rust).toContain(`pub const UNREADABLE_HOLDER: &str = "${UNREADABLE_CLAIM_HOLDER_MARKER}";`);
  });
});
