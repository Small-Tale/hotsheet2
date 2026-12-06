import { describe, expect, it } from 'vitest';

import { MilestoneSettings } from './milestone-settings';

describe('MilestoneSettings', () => {
  it('HS2-ZVFBV6 offers Edit… first in each row menu, then the order moves, with pin unchanged', () => {
    const html = String(
      MilestoneSettings({
        projectKey: 'demo',
        listing: {
          milestones: [
            { id: 'beta', title: 'Public Beta' },
            { id: 'docs', title: 'Documentation Refresh' },
          ],
          pinned_ids: ['beta'],
        },
      }),
    );
    const edits = [...html.matchAll(/data-action="edit-milestone"[^>]*data-milestone-command-id="([^"]+)"/gu)].map(
      (match) => match[1],
    );
    const editsReversed = [
      ...html.matchAll(/data-milestone-command-id="([^"]+)"[^>]*data-action="edit-milestone"/gu),
    ].map((match) => match[1]);
    expect([...edits, ...editsReversed].sort()).toEqual(['beta', 'docs']);
    expect(html.match(/Milestone Actions/gu)?.length).toBeGreaterThanOrEqual(2);
    // Edit… leads the menu; the moves follow the divider.
    expect(html.indexOf('Edit…')).toBeLessThan(html.indexOf('Move Up'));
    expect(html).toContain('aria-label="Pin Public Beta"');
    expect(html).toContain('Reorder Documentation Refresh');
  });
});
