import { describe, expect, it } from 'vitest';

import { hostCallouts, projectLiveSummary } from '../project-live-summary';
import { DEMO_LIVE_NOW_MS, demoHostHealth, demoLiveState } from '../ux-demo/live-section-fixtures';
import { ProjectLiveSection } from './project-live-section';
import { projectSidebarPanel } from './project-sidebar';

const attention = projectLiveSummary([demoLiveState('attention')], DEMO_LIVE_NOW_MS);
const quiet = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);

function count(markup: string, pattern: RegExp): number {
  return markup.match(new RegExp(pattern.source, 'g'))?.length ?? 0;
}

describe('ProjectLiveSection (HS2-F788GW)', () => {
  it('renders compact by default: two bare chip gauges and glyph chips, no sentences on the face', () => {
    const markup = String(ProjectLiveSection({ summary: attention }));
    expect(markup).toContain('data-component="project-live-section"');
    expect(markup).toContain('data-mode="compact"');
    expect(count(markup, /data-component="glance-gauge"/)).toBe(2);
    expect(count(markup, /data-variant="bare"/)).toBe(2);
    expect(count(markup, /data-size="chip"/)).toBe(2);
    expect(markup).toContain('data-tone="brand"');
    expect(markup).toContain('data-tone="success"');
    expect(markup).toContain('aria-label="Fresh token rate: 1.6k tokens/min (24-hour peak 6.2k)"');
    expect(markup).toContain('aria-label="Tickets updated: 14 tickets/h (24-hour peak 22)"');
    for (const kind of ['waiting', 'overrun']) expect(markup).toContain(`data-live-chip="${kind}"`);
    expect(markup).not.toContain('data-live-chip="state"');
    // Queue runway is gone (HS2-5A83MR).
    expect(markup).not.toContain('data-live-chip="runway"');
    // The explanations are titles and accessible names only.
    // HS2-15TCAN: the Needs-you chip is its own action, named for what it shows.
    expect(markup).toContain('aria-label="Show tickets waiting on you (2)"');
    // HS2-AS98S9: the hint is the action chip's own native title.
    expect(markup).toMatch(
      /<button[^>]*title="Needs you · 2 tickets waiting on you"[^>]*data-live-chip="waiting"|<button[^>]*data-live-chip="waiting"[^>]*title="Needs you · 2 tickets waiting on you"/u,
    );
    expect(markup).toContain('title="HS2-R76MMW past ETA by 18m"');
    expect(markup).not.toContain('>Needs you<');
    expect(markup).not.toContain('data-live-row');
  });

  it('renders the compact Needs-you chip as its own action in the passive flow (HS2-15TCAN)', () => {
    const markup = String(ProjectLiveSection({ summary: attention }));
    expect(markup).toMatch(/<button[^>]*data-action="show-needs-you-tickets"[^>]*>/);
    // The other chips are passive badges beside it, in the same compact row.
    expect(markup).toContain('data-live-chip="overrun"');
    expect(count(markup, /<button/)).toBe(1);
    // Expanded keeps the Needs you detail row, with no separate action.
    const expanded = String(ProjectLiveSection({ summary: attention, expanded: true }));
    expect(expanded).not.toContain('show-needs-you-tickets');
    // Without anyone waiting there is no action chip.
    const quietMarkup = String(ProjectLiveSection({ summary: quiet }));
    expect(quietMarkup).not.toContain('show-needs-you-tickets');
  });

  it('HS2-D1QK9S has no header bar and no compact/detail disclosure in either mode', () => {
    for (const showGauges of [true, false]) {
      const compact = String(ProjectLiveSection({ summary: quiet, showGauges }));
      expect(compact).not.toContain('data-component="list-header"');
      expect(compact).not.toContain('chevrons-up-down');
      expect(compact).not.toContain('<button');
      expect(compact).not.toContain('toggle-live-section');
      expect(compact).not.toContain('project-live-section__toggle');
      expect(compact).not.toContain('aria-expanded');
      expect(compact).not.toContain('Show live details');
    }
    const expanded = String(ProjectLiveSection({ summary: attention, expanded: true }));
    expect(expanded).not.toContain('<button');
    expect(expanded).not.toContain('aria-expanded');
    expect(expanded).not.toContain('Show compact live summary');
    expect(expanded).not.toContain('chevrons-down-up');
    expect(String(ProjectLiveSection({}))).not.toContain('<button');
  });

  it('centers the gauges horizontally in expanded mode only, through the Row prop (HS2-80SWPT)', () => {
    const expanded = String(ProjectLiveSection({ summary: quiet, expanded: true }));
    expect(expanded).toMatch(/<div data-live-gauges=""[^>]*data-h-align="center"/);
    const compact = String(ProjectLiveSection({ summary: quiet }));
    expect(compact).not.toContain('data-live-gauges');
    expect(compact).not.toContain('data-h-align="center"');
  });

  it('shows only the rows that have something to say when expanded', () => {
    const full = String(ProjectLiveSection({ summary: attention, expanded: true }));
    expect(full).toContain('data-mode="expanded"');
    expect(count(full, /data-variant="full"/)).toBe(2);
    for (const row of ['state', 'waiting', 'overrun']) expect(full).toContain(`data-live-row="${row}"`);
    expect(full).toContain('HS2-R76MMW past ETA');
    expect(full).not.toContain('data-live-row="runway"');
    expect(full).not.toContain('Queue runway');
    expect(full).toContain('2m ago');
    const calm = String(
      ProjectLiveSection({ summary: projectLiveSummary([demoLiveState('stopped')], DEMO_LIVE_NOW_MS), expanded: true }),
    );
    expect(calm).toContain('data-live-row="state"');
    for (const row of ['waiting', 'overrun']) expect(calm).not.toContain(`data-live-row="${row}"`);
  });

  it('keeps a full-width host callout in both modes, toned by level', () => {
    const callouts = hostCallouts(demoHostHealth('disk-critical'));
    for (const expanded of [false, true]) {
      const markup = String(ProjectLiveSection({ summary: quiet, callouts, expanded }));
      expect(markup).toContain('data-host-callout="disk"');
      // Mapped banners carry a diff key (HS2-3TNEJF).
      expect(markup).toContain('data-key="host-callout:disk"');
      expect(markup).toContain('Disk 4 GB free · full in ~2h');
      expect(markup).toContain('data-tone="danger"');
    }
    const warning = String(ProjectLiveSection({ callouts: hostCallouts(demoHostHealth('disk-warning')) }));
    expect(warning).toContain('data-tone="warning"');
    expect(warning).not.toContain('data-component="glance-gauge"');
  });

  it('puts 16px between the gauges and badges and the host callouts, 8px between callouts (HS2-0EQMZZ)', () => {
    const callouts = [
      ...hostCallouts(demoHostHealth('disk-critical')),
      ...hostCallouts(demoHostHealth('disk-warning')),
    ];
    for (const expanded of [false, true]) {
      const markup = String(ProjectLiveSection({ summary: quiet, callouts, expanded }));
      // The section's outer List spaces the live content from the callouts on the 8px grid (Kerf m = 16px).
      expect(markup).toMatch(/<section[^>]*>\s*<div class="kui-list"[^>]*--_kui-list-gap:var\(--kui-space-m\)/);
      expect(markup).toMatch(/data-host-callouts=""[^>]*--_kui-list-gap:var\(--kui-space-xs\)/);
    }
    expect(String(ProjectLiveSection({ summary: quiet }))).not.toContain('data-host-callouts');
  });

  it('sits under the completion chart in the real project sidebar, and is absent without data', () => {
    const base = {
      completedToday: 6,
      inProgress: 3,
      completionTrend: [1, 2, 3],
      branch: 'main',
      unpushed: 0,
      uncommitted: 0,
      views: [],
      selectedViewId: 'all',
      commandGroupLabel: 'Project commands',
      commands: [],
      commandGroupExpanded: true,
      driveRunning: false,
      driveTool: 'codex',
      openCount: 1,
      upNextCount: 0,
      activeCount: 0,
    };
    const withLive = String(projectSidebarPanel({ ...base, live: { summary: quiet } }).content);
    const summaryAt = withLive.indexOf('data-component="project-summary"'),
      liveAt = withLive.indexOf('data-component="project-live-section"'),
      repositoryAt = withLive.indexOf('data-component="repository-summary"');
    expect(summaryAt).toBeGreaterThan(-1);
    expect(liveAt).toBeGreaterThan(summaryAt);
    expect(repositoryAt).toBeGreaterThan(liveAt);
    expect(String(projectSidebarPanel(base).content)).not.toContain('project-live-section');
  });
});

describe('ProjectLiveSection main CI (HS2-57BYEA)', () => {
  const ci = {
    status: 'failure' as const,
    checkout: 'demo-ab12',
    branch: 'main',
    sha: '9f8e7d6c5b4a',
    run_url: null,
    workflow: 'CI',
    started_at_ms: DEMO_LIVE_NOW_MS - 18 * 60_000,
    finished_at_ms: DEMO_LIVE_NOW_MS - 12 * 60_000,
    reported_at_ms: DEMO_LIVE_NOW_MS - 12 * 60_000,
  };
  const failing = projectLiveSummary([{ ...demoLiveState('quiet'), ci }], DEMO_LIVE_NOW_MS);
  const passing = projectLiveSummary(
    [{ ...demoLiveState('quiet'), ci: { ...ci, status: 'success' } }],
    DEMO_LIVE_NOW_MS,
  );

  it('shows a labelled danger chip for a failing run in compact mode, titled with the run (HS2-505PHC)', () => {
    const markup = String(ProjectLiveSection({ summary: failing }));
    expect(markup).toContain('data-live-chip="ci"');
    expect(markup).toContain('title="main CI failed · 9f8e7d6"');
    expect(markup).toContain('data-lucide="circle-x"');
    expect(markup).toContain('CI failed');
  });

  it('labels running and queued chips, the running one with its elapsed time (HS2-505PHC)', () => {
    const at = (status: 'in_progress' | 'queued') =>
      projectLiveSummary(
        [
          {
            ...demoLiveState('quiet'),
            ci: { ...ci, status, started_at_ms: DEMO_LIVE_NOW_MS - 65_000, finished_at_ms: null },
          },
        ],
        DEMO_LIVE_NOW_MS,
      );
    const running = String(ProjectLiveSection({ summary: at('in_progress') }));
    expect(running).toContain('CI · 1:05');
    expect(running).toContain('title="main CI running for 1:05 · 9f8e7d6"');
    expect(running).toContain('data-lucide="loader-circle"');
    const queued = String(ProjectLiveSection({ summary: at('queued') }));
    expect(queued).toContain('CI · queued');
    expect(queued).toContain('data-lucide="clock"');
  });

  it('shows no chip for a passing run, but an expanded row for any reported run', () => {
    expect(String(ProjectLiveSection({ summary: passing }))).not.toContain('data-live-chip="ci"');
    const expanded = String(ProjectLiveSection({ summary: passing, expanded: true }));
    expect(expanded).toContain('data-live-row="ci"');
    expect(expanded).toContain('main CI passed · 9f8e7d6');
    expect(expanded).toContain('12m ago');
    expect(expanded).toContain('data-lucide="circle-check"');
    expect(String(ProjectLiveSection({ summary: quiet, expanded: true }))).not.toContain('data-live-row="ci"');
  });

  it('names the run Clear CI Status forgets on each shown chip and row (HS2-7PSBHQ, HS2-D3JJ49)', () => {
    for (const expanded of [false, true]) {
      const markup = String(ProjectLiveSection({ summary: failing, expanded }));
      expect(markup).toContain('data-ci-clear-checkout="demo-ab12"');
      expect(markup).toContain(`data-ci-clear-reported-at-ms="${ci.reported_at_ms}"`);
      expect(markup).toContain('data-ci-clear-workflow="CI"');
    }
    // A passing run has a row, not a chip; nothing reported names nothing.
    expect(String(ProjectLiveSection({ summary: passing }))).not.toContain('data-ci-clear-checkout');
    expect(String(ProjectLiveSection({ summary: passing, expanded: true }))).toContain('data-ci-clear-checkout');
    expect(String(ProjectLiveSection({ summary: quiet }))).not.toContain('data-ci-clear-checkout');
  });

  it('shows nothing for an unverifiable run and never an unknown chip (HS2-D3JJ49)', () => {
    const hidden = projectLiveSummary(
      [{ ...demoLiveState('quiet'), ci_runs: [{ ...ci, status: 'in_progress', verification: 'unverifiable' }] }],
      DEMO_LIVE_NOW_MS,
    );
    for (const expanded of [false, true]) {
      const markup = String(ProjectLiveSection({ summary: hidden, expanded }));
      expect(markup).not.toContain('data-live-chip="ci"');
      expect(markup).not.toContain('data-live-row="ci"');
      expect(markup).not.toContain('unknown');
    }
  });

  it('makes a CI chip whose run has a page a native link in the compact flow (HS2-P46CQ5, HS2-AS98S9)', () => {
    const url = 'https://github.com/example/repo/actions/runs/42';
    const linked = projectLiveSummary([{ ...demoLiveState('quiet'), ci: { ...ci, run_url: url } }], DEMO_LIVE_NOW_MS);
    const markup = String(ProjectLiveSection({ summary: linked }));
    const anchor = /<a\b[^>]*data-live-chip="ci"[^>]*>/u.exec(markup)?.[0] ?? '';
    expect(anchor).toContain(`href="${url}"`);
    expect(anchor).toContain('target="_blank"');
    expect(anchor).toMatch(/rel="[^"]*noopener/u);
    // Kerf names the new tab after the app's text.
    expect(anchor).toContain('aria-label="CI failed: open the main CI run (opens in new tab)"');
    // HS2-AS98S9: its hover title is Kerf Chip's own native title (KF-AYF812), with no app wrapper.
    expect(anchor).toContain('title="main CI failed · 9f8e7d6"');
    expect(markup).not.toContain('data-live-chip-hint');
    expect(markup).not.toContain('open-live-ci-run');
    // It keeps its Clear CI Status target for the section's context menu (HS2-7PSBHQ).
    expect(anchor).toContain('data-ci-clear-label="main CI"');
    // A run without a page stays a passive badge; expanded mode has no separate link.
    expect(String(ProjectLiveSection({ summary: failing }))).not.toMatch(/<a\b[^>]*data-live-chip="ci"/u);
    expect(String(ProjectLiveSection({ summary: linked, expanded: true }))).not.toMatch(/<a\b[^>]*data-live-chip/u);
    // A page that is not http(s) never becomes a link (an older remote server's report).
    const odd = projectLiveSummary(
      [{ ...demoLiveState('quiet'), ci: { ...ci, run_url: 'file:///etc/hosts' } }],
      DEMO_LIVE_NOW_MS,
    );
    expect(String(ProjectLiveSection({ summary: odd }))).not.toContain('file:///etc/hosts');
  });

  it('HS2-CZ0NY7 ends the passive CI runs with a "…" menu listing Clear CI Status for each shown run', () => {
    const url = 'https://github.com/example/repo/actions/runs/42';
    const menuOf = (markup: string) => markup.slice(markup.indexOf('data-live-ci-menu'));
    const markup = String(ProjectLiveSection({ summary: failing }));
    expect(count(markup, /data-live-ci-menu=""/)).toBe(1);
    // An icon-only Kerf PopupMenu trigger named for the menu, with no caret, after the passive run's badge.
    expect(markup).toMatch(/<button[^>]*aria-haspopup="menu"/);
    expect(markup).toContain('data-lucide="ellipsis"');
    expect(markup).toContain('Live Actions');
    expect(markup.indexOf('data-live-ci-menu')).toBeGreaterThan(markup.indexOf('data-live-chip="ci"'));
    // One run: the context menu's unnamed item, its action, icon and clear target.
    const menu = menuOf(markup);
    expect(count(menu, /data-action="clear-live-ci"/)).toBe(1);
    expect(menu).toContain('Clear CI Status');
    expect(menu).toContain('data-lucide="eraser"');
    expect(menu).toContain('data-ci-clear-checkout="demo-ab12"');
    expect(menu).toContain(`data-ci-clear-reported-at-ms="${ci.reported_at_ms}"`);

    // Several shown runs, one with a page: the menu names each, linked runs included.
    const both = projectLiveSummary(
      [
        {
          ...demoLiveState('quiet'),
          ci_runs: [
            { ...ci, status: 'in_progress', finished_at_ms: null },
            { ...ci, status: 'in_progress', finished_at_ms: null, workflow: 'Platforms', run_url: url },
          ],
        },
      ],
      DEMO_LIVE_NOW_MS,
    );
    const several = menuOf(String(ProjectLiveSection({ summary: both })));
    expect(count(several, /data-action="clear-live-ci"/)).toBe(2);
    expect(several).toContain('Clear main CI Status');
    expect(several).toContain('Clear main Platforms Status');

    // No passive run, nothing shown, or the expanded rows: no "…" menu.
    const linked = projectLiveSummary([{ ...demoLiveState('quiet'), ci: { ...ci, run_url: url } }], DEMO_LIVE_NOW_MS);
    expect(String(ProjectLiveSection({ summary: linked }))).not.toContain('data-live-ci-menu');
    expect(String(ProjectLiveSection({ summary: passing }))).not.toContain('data-live-ci-menu');
    expect(String(ProjectLiveSection({ summary: quiet }))).not.toContain('data-live-ci-menu');
    expect(String(ProjectLiveSection({ summary: failing, expanded: true }))).not.toContain('data-live-ci-menu');
    // A passive run Clear CI Status cannot name (no report time) offers no menu.
    const unnamed = projectLiveSummary(
      [{ ...demoLiveState('quiet'), ci: { ...ci, reported_at_ms: null } }],
      DEMO_LIVE_NOW_MS,
    );
    expect(String(ProjectLiveSection({ summary: unnamed }))).not.toContain('data-live-ci-menu');
  });

  it('shows one chip and one row per run in flight, each naming its run (HS2-D3JJ49)', () => {
    const running = (workflow: string, startedAgoMs: number) => ({
      ...ci,
      workflow,
      status: 'in_progress' as const,
      started_at_ms: DEMO_LIVE_NOW_MS - startedAgoMs,
      finished_at_ms: null,
      reported_at_ms: DEMO_LIVE_NOW_MS - 5_000,
    });
    const several = projectLiveSummary(
      [{ ...demoLiveState('quiet'), ci_runs: [running('CI', 65_000), running('Platforms', 190_000)] }],
      DEMO_LIVE_NOW_MS,
    );
    const compact = String(ProjectLiveSection({ summary: several }));
    expect(compact.match(/data-live-chip="ci"/gu)).toHaveLength(2);
    // HS2-T1N4H8: one wrapping flow row holds the gauges and every run's chip, each keyed by its run.
    expect(count(compact, /data-live-compact-row=""/)).toBe(1);
    expect(count(compact, /data-live-ci-line=""/)).toBe(0);
    expect(compact).toContain('data-key="ci:main:CI"');
    expect(compact).toContain('data-key="ci:main:Platforms"');
    expect(compact.indexOf('data-live-chip="ci"')).toBeGreaterThan(
      compact.lastIndexOf('data-component="glance-gauge"'),
    );
    expect(compact).toContain('CI · 1:05');
    expect(compact).toContain('Platforms · 3:10');
    expect(compact).toContain('title="main Platforms running for 3:10 · 9f8e7d6"');
    expect(compact).toContain('data-ci-clear-workflow="Platforms"');
    expect(compact).toContain('data-ci-clear-label="main Platforms"');
    const expanded = String(ProjectLiveSection({ summary: several, expanded: true }));
    expect(expanded.match(/data-live-row="ci"/gu)).toHaveLength(2);
    expect(expanded).toContain('>CI running<');
    expect(expanded).toContain('>Platforms running<');
  });
});

describe('ProjectLiveSection passive line (HS2-NJE8DW)', () => {
  it('hides a passive line with nothing to show so it takes no gap', () => {
    const markup = String(ProjectLiveSection({ summary: undefined, showGauges: false, expanded: false }));
    expect(markup).toMatch(/<section[^>]*\bhidden\b/);
  });

  it('shows a passive line that has chips, and hides one whose summary has none', () => {
    const passive = { showGauges: false, expanded: false } as const;
    expect(String(ProjectLiveSection({ summary: attention, ...passive }))).not.toMatch(/<section[^>]*\bhidden\b/);
    expect(String(ProjectLiveSection({ summary: quiet, ...passive }))).toMatch(/<section[^>]*\bhidden\b/);
  });
});
