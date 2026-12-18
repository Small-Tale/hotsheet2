import { describe, expect, it } from 'vitest';

import { hostHealthFixture, LONG_PROCESS_NAME, LONG_WORKTREE_LABEL } from '../ux-demo/host-health-fixtures';
import { GlobalWorkspaceSurface } from './global-workspace-surface';
import { StatsThisMac } from './stats-this-mac';

const cardOf = (html: string, id: string) => new RegExp(`<[^>]*data-card="${id}"[^>]*>`).exec(html)?.[0] ?? '';

describe('HS2-NS0AYR StatsThisMac', () => {
  it('labels the group with the server host, its platform, and the sample time', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false } }));
    expect(html).toContain('aria-label="Server Host studio"');
    expect(html).toContain('>studio<');
    expect(html).toMatch(/Server host · macOS · aarch64 · sampled \d/u);
  });

  it('keeps normal cards untinted and tints only crossed ones by severity', () => {
    const normal = String(StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false } }));
    for (const id of ['disk', 'memory', 'cpu', 'power']) expect(cardOf(normal, id)).toContain('data-status="normal"');
    expect(normal).not.toContain('data-card="network"');
    const crossed = String(StatsThisMac({ state: { snapshot: hostHealthFixture('crossed'), loading: false } }));
    expect(cardOf(crossed, 'disk')).toMatch(/data-appearance="warning"/u);
    expect(cardOf(crossed, 'memory')).not.toMatch(/data-appearance="(warning|danger)"/u);
    expect(cardOf(crossed, 'network')).toMatch(/data-appearance="danger"/u);
    expect(crossed).toContain('full in ~8h 36m');
  });

  it('HS2-RBFR94 draws the CPU sparkline on a fixed percent scale, warning-toned once crossed', () => {
    const normal = String(StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false } }));
    const sparklines = normal.match(/<svg[^>]*data-component="glance-sparkline"[^>]*>/gu) ?? [];
    expect(sparklines).toHaveLength(1);
    expect(sparklines[0]).toContain('data-tone="neutral"');
    expect(sparklines[0]).toContain('CPU busy percent, 5-minute averages over the last 45m');
    const crossed = String(StatsThisMac({ state: { snapshot: hostHealthFixture('crossed'), loading: false } }));
    expect(crossed).toMatch(/<svg[^>]*data-component="glance-sparkline"[^>]*data-tone="warning"/u);
  });

  it('HS2-CPFBWP renders the live per-core meter beside the CPU headline only with a live frame', () => {
    const snapshot = hostHealthFixture('normal');
    const live = {
      seq: 1,
      status: 'live' as const,
      sampled_at: null,
      busy_percent: 50,
      core_percent: [100, 0],
      interval_ms: 2000,
    };
    const html = String(StatsThisMac({ state: { snapshot, loading: false }, liveCpu: live }));
    const meters = html.match(/<svg[^>]*data-component="cpu-core-meter"[^>]*>/gu) ?? [];
    expect(meters).toHaveLength(1);
    expect(meters[0]).toContain('data-cores="2"');
    expect(html).toContain('2 cores · top: cargo (88%)');
    expect(String(StatsThisMac({ state: { snapshot, loading: false } }))).not.toContain('cpu-core-meter');
  });

  it('HS2-2TEAFA truncates a long top process name on one line, with the full line as its title', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('long-process'), loading: false } }));
    const line = /<[^>]*data-process-line[^>]*>/u.exec(html)?.[0] ?? '';
    expect(line).toContain(`title="top: ${LONG_PROCESS_NAME} (97%)"`);
    expect(line).toContain('data-wrap="truncate"');
    expect(line).toContain('data-truncate="middle"');
    // The middle truncation keeps the CPU share whole: it ends the line as its own text.
    expect(html).toMatch(/>\s?\(97%\)<\/span>/u);
    expect(html.match(/data-process-line/gu)).toHaveLength(1);
    // Other detail lines keep their normal wrapping.
    expect(html).toContain('of 494 GB');
    expect(/<[^>]*data-process-line[^>]*>[^<]*of 494 GB/u.test(html)).toBe(false);
  });

  it('HS2-NHK8V8 asks about a newly detected disk with Monitor and Ignore, and shows a failed choice', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('disks'), loading: false } }));
    expect(html).toContain('New Disk Detected: Scratch');
    expect(html).toContain('931 GB at /Volumes/Scratch');
    expect(html.match(/data-action="choose-host-disk"/gu)).toHaveLength(2);
    expect(html).toContain('data-disk-monitor="true"');
    expect(html).toContain('data-disk-monitor="false"');
    expect(html).not.toContain('host-disk-message');
    const failed = String(
      StatsThisMac({ state: { snapshot: hostHealthFixture('disks'), loading: false }, diskMessage: 'read-only' }),
    );
    expect(failed).toContain('The disk choice was not saved.');
  });

  it('renders unsupported signals as unsupported, never as values', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('unsupported'), loading: false } }));
    expect(html).toContain('Server host · Windows · x86_64');
    expect(html.match(/Not supported/gu)).toHaveLength(3);
    expect(html).toContain('Unavailable');
    expect(html).not.toContain(' free');
  });

  it('distinguishes loading, a failed first read, and a stale snapshot', () => {
    expect(String(StatsThisMac({ state: { loading: true } }))).toContain('Loading Server Host Health');
    expect(String(StatsThisMac({ state: { loading: false, error: 'offline' } }))).toContain(
      'Server host health is unavailable.',
    );
    const stale = String(
      StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false, error: 'offline' } }),
    );
    expect(stale).toContain('Host health may be out of date.');
    expect(stale).toContain('data-card="disk"');
  });

  it('follows the Projects table and precedes Ticket flow and usage in both Stats scopes', () => {
    for (const projectName of ['demo', undefined]) {
      const html = String(
        GlobalWorkspaceSurface({
          kind: 'stats',
          projectName,
          analytics: [],
          rightNow: { scope: { kind: 'all' }, stores: 0, tiles: {} as never, rows: [] },
          hosts: [{ state: { snapshot: hostHealthFixture('normal'), loading: false } }],
        }),
      );
      const rightNow = html.indexOf('data-component="stats-right-now"');
      const thisMac = html.indexOf('data-component="stats-this-mac"');
      expect(rightNow).toBeGreaterThan(-1);
      expect(thisMac).toBeGreaterThan(rightNow);
      expect(thisMac).toBeLessThan(html.indexOf('data-component="stats-dashboard"'));
    }
  });
});

describe('HS2-2396Q3 cross-project Stats host sections', () => {
  it('renders one section per host in order, between Right now and Ticket flow and usage', () => {
    const html = String(
      GlobalWorkspaceSurface({
        kind: 'stats',
        analytics: [],
        rightNow: { scope: { kind: 'all' }, stores: 0, tiles: {} as never, rows: [] },
        hosts: [
          { state: { snapshot: hostHealthFixture('normal'), loading: false } },
          { state: { loading: true }, context: 'Paired Remote', machineName: 'Analysis Lab', diskChoices: 'elsewhere' },
          {
            state: { loading: false, error: 'The remote did not answer.' },
            context: 'Paired Remote',
            machineName: 'Build Host',
            diskChoices: 'elsewhere',
          },
        ],
      }),
    );
    const sections = html.match(/<section[^>]*data-component="stats-this-mac"[^>]*>/gu) ?? [];
    expect(sections.map((tag) => /aria-label="([^"]*)"/u.exec(tag)?.[1])).toEqual([
      'Server Host studio',
      'Paired Remote Analysis Lab',
      'Paired Remote Build Host',
    ]);
    expect(html).toContain('Loading Analysis Lab Health');
    expect(html).toContain('Build Host health is unavailable.');
    expect(html.indexOf('data-component="stats-this-mac"')).toBeGreaterThan(
      html.indexOf('data-component="stats-right-now"'),
    );
    expect(html.lastIndexOf('data-component="stats-this-mac"')).toBeLessThan(
      html.indexOf('data-component="stats-dashboard"'),
    );
  });
});

describe('HS2-KK02QB StatsThisMac growth line', () => {
  it('truncates a long directory in the middle on its own line, with the full line as its title', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('growth-partial'), loading: false } }));
    const line = /<[^>]*data-growth-line[^>]*>/u.exec(html)?.[0] ?? '';
    expect(line).toContain(`title="Grew most: ${LONG_WORKTREE_LABEL}"`);
    expect(line).toContain('data-wrap="truncate"');
    expect(html).toContain('+3.4 GB in 1h 00m · partial walk');
  });

  it('renders none yet as a plain quiet line', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('growth-none'), loading: false } }));
    expect(html).toContain('No growth measured yet');
  });
});

describe('HS2-0TRWE1 StatsThisMac for a paired remote', () => {
  const remote = { context: 'Paired Remote', machineName: 'Build Host', diskChoices: 'elsewhere' as const };

  it('names the remote machine while it loads or cannot be read, never the local server', () => {
    const loading = String(StatsThisMac({ state: { loading: true }, ...remote }));
    expect(loading).toContain('Loading Build Host Health');
    expect(loading).toContain('aria-label="Paired Remote Build Host"');
    expect(loading).not.toContain('Server Host');
    const failed = String(StatsThisMac({ state: { loading: false, error: 'The remote did not answer.' }, ...remote }));
    expect(failed).toContain('Build Host health is unavailable.');
    expect(failed).toContain('The remote did not answer.');
    expect(failed).not.toContain('data-card=');
  });

  it('heads a read snapshot with its own host name and the Paired Remote context', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false }, ...remote }));
    expect(html).toContain('aria-label="Paired Remote studio"');
    expect(html).toMatch(/Paired Remote · macOS · aarch64 · sampled \d/u);
    const stale = String(
      StatsThisMac({ state: { snapshot: hostHealthFixture('normal'), loading: false, error: 'offline' }, ...remote }),
    );
    expect(stale).toContain('Host health may be out of date.');
    expect(stale).toContain('data-card="disk"');
  });

  it('names a new disk with where to choose instead of choices that would save on this server', () => {
    const html = String(StatsThisMac({ state: { snapshot: hostHealthFixture('disks'), loading: false }, ...remote }));
    expect(html).toContain('New Disk Detected: Scratch');
    expect(html).toContain('Choose whether host health watches its free space in Hot Sheet on studio.');
    expect(html).not.toContain('data-action="choose-host-disk"');
    expect(html).not.toContain('Should host health watch its free space?');
    // The default and Systems' remote form are unchanged.
    const local = String(StatsThisMac({ state: { snapshot: hostHealthFixture('disks'), loading: false } }));
    expect(local.match(/data-action="choose-host-disk"/gu)).toHaveLength(2);
    const systemsRemote = String(
      StatsThisMac({ state: { snapshot: hostHealthFixture('disks'), loading: false }, diskChoices: false }),
    );
    expect(systemsRemote).not.toContain('New Disk Detected');
  });
});
