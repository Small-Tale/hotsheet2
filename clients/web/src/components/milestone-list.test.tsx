import { describe, expect, it } from 'vitest';

import { parseMilestoneListing } from '../server-response-parsers';
import { MilestoneList } from './milestone-list';

const payload = { registry: true, time_zone: 'UTC', milestones: [] };

describe('milestone publication warning (HS2-BXKWB4)', () => {
  it.each(['blocked', 'failed'])('explains a %s publication using the reported status', (state) => {
    const listing = parseMilestoneListing({
      ...payload,
      registry_sync: { state, detail: 'the synthetic upstream refused the registry' },
    });
    const output = String(MilestoneList({ listing, closedExpanded: false }));
    expect(output).toContain(`data-milestone-registry-sync="${state}"`);
    expect(output).toContain('Milestone Publication Needs Attention');
    expect(output).toContain('The synthetic upstream refused the registry.');
    expect(output.includes('Hot Sheet retries on its next sync.')).toBe(state === 'failed');
  });

  it.each(['synced', 'local_only', 'waiting', 'untracked', null])('clears the warning for %s', (state) => {
    const listing = parseMilestoneListing({
      ...payload,
      registry_sync: state ? { state, detail: 'synthetic outcome' } : undefined,
    });
    expect(String(MilestoneList({ listing, closedExpanded: false }))).not.toContain('data-milestone-registry-sync');
  });

  it('refuses malformed publication status fields', () => {
    expect(() => parseMilestoneListing({ ...payload, registry_sync: { state: 'broken' } })).toThrow();
  });
});
