import { describe, expect, it } from 'vitest';

import { initialStatsThisMacScenario } from './stats-this-mac-demo';

describe('Stats This Mac catalog deep links (HS2-XF6W6M)', () => {
  it.each(['normal', 'crossed', 'unsupported', 'disks', 'long-process', 'loading', 'failed', 'stale'])(
    'seeds the existing %s scenario',
    (scenario) => {
      expect(initialStatsThisMacScenario(`?component=stats-this-mac&scenario=${scenario}`)).toBe(scenario);
    },
  );

  it('decodes an explicit scenario value', () => {
    expect(initialStatsThisMacScenario('?scenario=%66ailed&component=stats-this-mac')).toBe('failed');
  });

  it.each([
    '',
    '?scenario=failed',
    '?component=stats-this-mac',
    '?component=stats-this-mac&scenario=',
    '?component=stats-this-mac&scenario=unknown',
    '?component=systems-view&scenario=failed',
    '?component=stats-this-mac&component=systems-view&scenario=failed',
    '?component=stats-this-mac&scenario=failed&scenario=stale',
  ])('falls back to All Normal for %s', (search) => {
    expect(initialStatsThisMacScenario(search)).toBe('normal');
  });
});
