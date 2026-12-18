import { describe, expect, it } from 'vitest';

import {
  initialStatsThisMacScenario,
  resetStatsThisMacDemo,
  StatsThisMacDemo,
  statsThisMacSettings,
} from './stats-this-mac-demo';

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

describe('HS2-0TRWE1 Stats This Mac demo machine setting', () => {
  it('renders the paired remote read-only form and resets to the server host', () => {
    statsThisMacSettings.scenario.value = 'disks';
    statsThisMacSettings.machine.value = 'remote';
    const remote = String(StatsThisMacDemo());
    expect(remote).toContain('Paired Remote · macOS');
    expect(remote).toContain('in Hot Sheet on studio.');
    expect(remote).not.toContain('data-action="choose-host-disk"');
    statsThisMacSettings.scenario.value = 'loading';
    expect(String(StatsThisMacDemo())).toContain('Loading Build Host Health');
    resetStatsThisMacDemo();
    expect(statsThisMacSettings.machine.value).toBe('server');
    expect(String(StatsThisMacDemo())).toContain('Server host · macOS');
  });
});
