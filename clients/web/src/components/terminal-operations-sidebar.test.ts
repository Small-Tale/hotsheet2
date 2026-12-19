import { readFileSync } from 'node:fs';

import { afterEach, describe, expect, it } from 'vitest';

import type { LiveWord } from '../api';
import { allFeaturesOn, featureSettings, featureSettingsView, resetFeatureSettings } from '../feature-areas';
import { type GridSidebarLive, LIVE_WORD_LABELS } from '../grid-sidebar-live';
import { LIVE_STATE_ICONS } from '../live-state-icons';
import { type HostCallout, projectLiveSummary } from '../project-live-summary';
import { defined } from '../test-defined';
import { hostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { DEMO_LIVE_NOW_MS, demoLiveState } from '../ux-demo/live-section-fixtures';
import { HostResourceSummary } from './host-resource-summary';
import { HostStatsPage } from './host-stats-page';
import { ProjectSidebar, type ProjectSidebarProps } from './project-sidebar';
import {
  aggregateTerminalProjectSummaries,
  GRID_SIDEBAR_PAGED_VIEW_ID,
  GRID_SIDEBAR_PAGES,
  gridSidebarPageContent,
  gridSidebarPages,
  parseGridSidebarPage,
  sourceCompletions,
  TerminalOperationsSidebar,
  visibleGridSidebarPage,
} from './terminal-operations-sidebar';

const MINUTE = 60_000;
/** The pages whose bodies are per-project groups; Host Stats (HS2-0WVTWP) is the host's page. */
const GROUP_PAGES = ['completion', 'gauges', 'triage'] as const;
function reading(state: LiveWord, overrides: Partial<GridSidebarLive> = {}): GridSidebarLive {
  return {
    state,
    tokensPerMinute: 1200,
    tokensPeakPerMinute: 2400,
    ticketsUpdatedPerHour: 6,
    ticketsPeakPerHour: 12,
    waiting: 0,
    workersLive: 1,
    workersExpected: 1,
    ...overrides,
  };
}

describe('TerminalOperationsSidebar', () => {
  afterEach(resetFeatureSettings);

  const projects = [
    { id: 'one', name: 'One', completedToday: 2, inProgress: 3, trend: [1, 0, 2] },
    { id: 'two', name: 'Two', completedToday: 4, inProgress: 1, trend: [0, 3, 4] },
  ];

  it('sums project counts and aligned trend days', () => {
    expect(aggregateTerminalProjectSummaries(projects)).toEqual({
      id: 'all',
      name: 'All projects',
      completedToday: 6,
      inProgress: 4,
      trend: [1, 3, 6],
    });
  });
  it('counts each ticket-store set once when one project is open in two tabs (HS2-AZX4H6)', () => {
    const local = { ...defined(projects[0]), storeKeys: ['store-a'] },
      remote = { ...defined(projects[0]), id: 'remote-one', name: 'Host · One', storeKeys: ['store-a'] },
      other = { ...defined(projects[1]), storeKeys: ['store-b'] };
    expect(aggregateTerminalProjectSummaries([local, remote, other])).toMatchObject({
      completedToday: 6,
      inProgress: 4,
      trend: [1, 3, 6],
    });
    // A partly shared store set, and a project without live store keys, still count on their own.
    const overlapping = { ...defined(projects[1]), id: 'three', storeKeys: ['store-a', 'store-b'] };
    expect(aggregateTerminalProjectSummaries([local, overlapping]).completedToday).toBe(6);
    expect(aggregateTerminalProjectSummaries([defined(projects[0]), defined(projects[0])]).completedToday).toBe(4);
  });
  it('counts each reported source once when projects share only some sources (HS2-AP1ZCS)', () => {
    const share = (source: string, completed: number, started: number, trend: number[]) => ({
      source,
      completed_today: completed,
      started,
      completion_trend: trend,
    });
    const s1 = share('instance:S1', 2, 1, [0, 2]),
      s2 = share('instance:S2', 3, 2, [1, 3]);
    // A reads S1 and S2; B reads only S2: S2 counts once.
    const a = { ...defined(projects[0]), completedToday: 5, inProgress: 3, trend: [1, 5], sources: [s1, s2] },
      b = { ...defined(projects[1]), completedToday: 3, inProgress: 2, trend: [1, 3], sources: [s2] };
    expect(aggregateTerminalProjectSummaries([a, b])).toMatchObject({
      completedToday: 5,
      inProgress: 3,
      trend: [1, 5],
    });
    // Order does not matter, and a third project with a new source adds only that source.
    const c = { ...defined(projects[1]), id: 'three', sources: [s2, share('connection:gh', 4, 0, [4, 0])] };
    expect(aggregateTerminalProjectSummaries([b, c, a])).toMatchObject({
      completedToday: 9,
      inProgress: 3,
      trend: [5, 5],
    });
    // A project from an older server without shares still counts on its own.
    const legacy = { ...defined(projects[1]), id: 'legacy', completedToday: 1, inProgress: 1, trend: [0, 1] };
    expect(aggregateTerminalProjectSummaries([a, legacy])).toMatchObject({ completedToday: 6, inProgress: 4 });
  });

  it('keeps only well-formed source shares (HS2-AP1ZCS)', () => {
    const good = { source: 'instance:S1', started: 1, completed_today: 2, completion_trend: [0, 2] };
    expect(sourceCompletions([good])).toEqual([good]);
    expect(sourceCompletions(undefined)).toEqual([]);
    expect(sourceCompletions('x')).toEqual([]);
    expect(
      sourceCompletions([
        null,
        { ...good, source: 7 },
        { ...good, started: -1 },
        { ...good, completed_today: Number.NaN },
        { ...good, completion_trend: [1, 'x'] },
        { ...good, completion_trend: undefined },
        good,
      ]),
    ).toEqual([good]);
  });

  it('marks the aggregate incomplete when one project has a partial source', () => {
    expect(
      aggregateTerminalProjectSummaries([{ ...defined(projects[0]), partial: true }, defined(projects[1])]).partial,
    ).toBe(true);
  });

  it('adds an aggregate group only when multiple projects are open', () => {
    const multiple = String(TerminalOperationsSidebar({ projects })),
      single = String(TerminalOperationsSidebar({ projects: [defined(projects[0])] }));
    expect(multiple).toContain('class="kui-pane terminal-operations-sidebar"');
    expect(multiple).toContain('data-component="pane"');
    expect(multiple).toContain(
      '<section class="kui-pane__content kui-content" aria-label="Terminal operations sidebar">',
    );
    expect(multiple).toContain('data-control-insets="trbl"');
    expect(multiple).toContain('All projects');
    expect(multiple).toContain('data-chart-tone="success"');
    expect(multiple.match(/data-chart-tone="brand"/g)).toHaveLength(2);
    expect(multiple.match(/data-component="project-summary"/g)).toHaveLength(3);
    expect(multiple.match(/data-chart-maximum="6"/g)).toHaveLength(3);
    expect(multiple.match(/data-chart-background="true"/g)).toHaveLength(2);
    expect(multiple.match(/data-chart-background="false"/g)).toHaveLength(1);
    expect(multiple.match(/data-background-bar=/g)).toHaveLength(6);
    expect(multiple).toContain('All projects: 1, 3, 6');
    expect(multiple).toContain('data-project-id="one"');
    expect(multiple).toContain('--bar-height:33%');
    expect(single).not.toContain('All projects');
    expect(single.match(/data-component="project-summary"/g)).toHaveLength(1);
    expect(single).toContain('data-chart-maximum="2"');
    expect(single).toContain('data-chart-background="false"');
    expect(single).not.toContain('data-background-bar=');
  });

  it('draws every completion chart on the All projects scale so heights compare (HS2-0Y4447, HS2-C9JM65)', () => {
    const page = String(gridSidebarPageContent('completion', { projects }));
    // One shared maximum: All projects' largest day (6), not each project's own (2 and 4).
    expect(page.match(/data-chart-maximum="6"/g)).toHaveLength(3);
    expect(page).not.toContain('data-chart-maximum="2"');
    expect(page).not.toContain('data-chart-maximum="4"');
    // Project two's best day (4) stands at two thirds of the All projects scale, not full height.
    const two = page.slice(page.indexOf('data-project-id="two"'));
    expect(two).toContain('--bar-height:67%');
  });

  it('separates only the multi-project aggregate through the List divider API', () => {
    const multiple = String(TerminalOperationsSidebar({ projects }));
    expect(multiple).toContain('data-project-id="all"');
    // One divider per page, each under that page's All projects group (HS2-E1AQE8).
    expect(multiple.match(/divider-sides="b"/g)).toHaveLength(GROUP_PAGES.length);
    expect(String(TerminalOperationsSidebar({ projects: [defined(projects[0])] }))).not.toContain('divider-sides="b"');
  });

  it('aligns the group ListHeader label with the ProjectSummary content on one gutter (HS2-RSJ796)', () => {
    const markup = String(TerminalOperationsSidebar({ projects }));
    expect(markup).not.toContain('data-control-insets="rl"');
    expect(markup).toContain('data-inline="true"');
    // ListHeader owns its text inset; no wrapper doubles that gutter.
    expect(markup.match(/class="project-summary" data-component="project-summary" data-size="compact"/g)).toHaveLength(
      projects.length + 1,
    );
    const summaryCss = readFileSync(new URL('./project-summary.css', import.meta.url), 'utf8');
    expect(summaryCss).toMatch(/\.project-summary\[data-size='compact'\] \{[^}]*min-height: remify\(68px\);/);
    // The compact size sets the chart height through the summary's private property (HS2-H0THQW).
    expect(summaryCss).toMatch(
      /\.project-summary\[data-size='compact'\] \{[^}]*--_project-summary-chart-height: remify\(44px\);/,
    );
  });

  describe('pages share one group structure (HS2-E1AQE8)', () => {
    const live = [
      { id: 'one', name: 'One', completedToday: 2, inProgress: 3, trend: [1, 0, 2], live: reading('stopped') },
      {
        id: 'two',
        name: 'Two',
        completedToday: 4,
        inProgress: 1,
        trend: [0, 3, 4],
        live: reading('may_be_stuck', { progressAgeMs: 34 * MINUTE, claim: { slug: 'TWO-1', phase: 'working' } }),
      },
    ];
    const allLive = reading('may_be_stuck', { waiting: 2, workersLive: 3, workersExpected: 4 });
    const groupsOf = (markup: string) =>
      [...markup.matchAll(/data-project-id="([^"]+)" data-grid-sidebar-group=""/g)].map((match) => match[1]);

    it('renders the same header, divider, and group per project on every page', () => {
      for (const page of GROUP_PAGES) {
        const markup = String(gridSidebarPageContent(page, { projects: live, allLive }));
        expect(markup, page).toContain(`data-grid-sidebar-page="${page}"`);
        expect(markup.match(/class="kui-list grid-sidebar-group"/g), page).toHaveLength(3);
        expect(markup.match(/divider-sides="b"/g), page).toHaveLength(1);
        expect(markup.match(/data-component="list-header"/g), page).toHaveLength(3);
        expect(groupsOf(markup)[0], page).toBe('all');
        expect(new Set(groupsOf(markup)), page).toEqual(new Set(['all', 'one', 'two']));
      }
      // Completion and gauges keep the open-project order; triage puts the most need first.
      expect(groupsOf(String(gridSidebarPageContent('completion', { projects: live })))).toEqual(['all', 'one', 'two']);
      expect(groupsOf(String(gridSidebarPageContent('gauges', { projects: live })))).toEqual(['all', 'one', 'two']);
      expect(groupsOf(String(gridSidebarPageContent('triage', { projects: live })))).toEqual(['all', 'two', 'one']);
    });

    it('groups minimized projects after the open ones under a collapsed header on every page (HS2-RNW1YT)', () => {
      const three = [...live, { id: 'three', name: 'Three', completedToday: 1, inProgress: 0, trend: [0, 0, 1] }];
      const header = /data-grid-sidebar-minimized=""/;
      for (const page of GROUP_PAGES) {
        const collapsed = String(gridSidebarPageContent(page, { projects: three, minimizedProjectIds: ['one'] }));
        // All projects still counts every open project, minimized ones included.
        expect(groupsOf(collapsed), page).toEqual(['all', 'two', 'three']);
        expect(collapsed, page).toMatch(header);
        expect(collapsed, page).toContain('Minimized Projects');
        expect(collapsed, page).toContain('aria-expanded="false"');
        expect(collapsed, page).toContain('1 minimized project');
        expect(collapsed, page).toContain('data-action="toggle-grid-sidebar-minimized-projects"');
        expect(collapsed, page).not.toContain('data-grid-sidebar-minimized-groups');
        const expanded = String(
          gridSidebarPageContent(page, { projects: three, minimizedProjectIds: ['one'], minimizedExpanded: true }),
        );
        expect(groupsOf(expanded), page).toEqual(['all', 'two', 'three', 'one']);
        expect(expanded, page).toContain('aria-expanded="true"');
        expect(expanded, page).toContain(`aria-controls="grid-sidebar-minimized-${page}"`);
        expect(expanded, page).toContain(`id="grid-sidebar-minimized-${page}"`);
        // The header follows the open groups and precedes the minimized ones.
        expect(expanded.search(header), page).toBeGreaterThan(expanded.indexOf('data-project-id="three"'));
        expect(expanded.search(header), page).toBeLessThan(expanded.indexOf('data-project-id="one"'));
      }
      expect(
        String(gridSidebarPageContent('completion', { projects: three, minimizedProjectIds: ['one', 'three'] })),
      ).toContain('2 minimized projects');
      // Triage orders by need inside each group: Two needs more than Three and One.
      expect(
        groupsOf(
          String(
            gridSidebarPageContent('triage', {
              projects: three,
              minimizedProjectIds: ['two'],
              minimizedExpanded: true,
            }),
          ),
        ),
      ).toEqual(['all', 'one', 'three', 'two']);
      // No minimized project, no header; a stale id draws nothing either.
      for (const ids of [[], ['gone']]) {
        expect(String(gridSidebarPageContent('completion', { projects: three, minimizedProjectIds: ids }))).not.toMatch(
          header,
        );
      }
      // Every project minimized: All projects stays, and only the header follows it.
      const all = String(
        gridSidebarPageContent('completion', { projects: three, minimizedProjectIds: ['one', 'two', 'three'] }),
      );
      expect(groupsOf(all)).toEqual(['all']);
      expect(all).toContain('3 minimized projects');
    });

    it('pages Completion, Gauges, and Triage through Kerf PagedView, Completion by default (HS2-EZSQDF)', () => {
      const markup = String(TerminalOperationsSidebar({ projects: live, allLive }));
      expect(markup).toContain(`id="${GRID_SIDEBAR_PAGED_VIEW_ID}"`);
      expect(markup).toContain('data-component="paged-view"');
      expect(markup).toContain('data-page="completion"');
      expect(markup).toContain('aria-label="Sidebar pages"');
      expect(markup.match(/role="tab"/g)).toHaveLength(3);
      for (const page of GROUP_PAGES) expect(markup).toContain(`data-grid-sidebar-page="${page}"`);
      expect(markup).not.toContain('Host Stats');
      expect(markup).toContain('Page 2 of 3: Gauges');
      expect(markup).toContain('Page 3 of 3: Triage');
      expect(String(TerminalOperationsSidebar({ projects: live, page: 'triage' }))).toContain('data-page="triage"');
    });

    it('parses stored pages, falling back to Completion', () => {
      expect(parseGridSidebarPage('gauges')).toBe('gauges');
      expect(parseGridSidebarPage('triage')).toBe('triage');
      expect(parseGridSidebarPage('host-stats')).toBe('host-stats');
      for (const value of [null, undefined, '', 'Gauges', 'stats', 'Host Stats', 'host'])
        expect(parseGridSidebarPage(value)).toBe('completion');
    });

    it('gives each gauge group two bare gauges and its state glyph, the aggregate none', () => {
      featureSettings.value = allFeaturesOn();
      const markup = String(gridSidebarPageContent('gauges', { projects: live, allLive }));
      expect(markup.match(/data-component="grid-sidebar-gauges"/g)).toHaveLength(3);
      expect(markup.match(/data-variant="bare" data-tone="brand"/g)).toHaveLength(3);
      expect(markup.match(/data-variant="bare" data-tone="success"/g)).toHaveLength(3);
      expect(markup.match(/data-live-word="/g)).toHaveLength(2);
      expect(markup).toContain('data-live-word="may_be_stuck"');
      expect(markup).toContain('Two: May be stuck, no progress for 34 minutes');
      expect(markup).toContain(
        'aria-label="Open project statistics, 1.2k fresh tokens/min, 6 tickets updated in the last hour, May be stuck"',
      );
      expect(markup).toContain('data-action="open-project-stats"');
    });

    describe('host readout reuses the Project sidebar summary (HS2-Y3E10H)', () => {
      const summary = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);
      const expected = String(HostResourceSummary({ readings: hostGaugeDemoReadings, summary }));
      const projectSidebar: ProjectSidebarProps = {
        completedToday: 0,
        inProgress: 0,
        completionTrend: [],
        branch: 'main',
        unpushed: 0,
        uncommitted: 0,
        views: [{ id: 'all', label: 'Queue', count: 1, icon: 'all' }],
        selectedViewId: 'all',
        commandGroupLabel: 'Commands',
        commands: [],
        commandGroupExpanded: true,
        driveRunning: false,
        driveTool: 'claude',
        openCount: 1,
        upNextCount: 0,
        activeCount: 0,
        live: { callouts: [], host: hostGaugeDemoReadings, summary },
      };

      it('renders the same compact HostResourceSummary markup as the Project sidebar', () => {
        featureSettings.value = allFeaturesOn();
        const markup = String(
          gridSidebarPageContent('gauges', {
            projects: live,
            allLive,
            host: hostGaugeDemoReadings,
            hostSummary: summary,
          }),
        );
        expect(expected).toContain('data-host-resource-summary="compact"');
        expect(markup).toContain(expected);
        expect(String(ProjectSidebar(projectSidebar))).toContain(expected);
        expect(markup.match(/data-host-resource-summary=/g)).toHaveLength(1);
        // The per-project gauge groups stay below it, unchanged.
        expect(markup.indexOf('data-host-resource-summary')).toBeLessThan(markup.indexOf('grid-sidebar-gauges'));
        expect(markup.match(/data-component="grid-sidebar-gauges"/g)).toHaveLength(3);
      });

      it('shows no per-disk or per-interface rows, though the readings carry them', () => {
        expect(hostGaugeDemoReadings.hardware?.some((row) => row.kind === 'disk' || row.kind === 'network')).toBe(true);
        const markup = String(gridSidebarPageContent('gauges', { projects: live, host: hostGaugeDemoReadings }));
        expect(markup).not.toContain('data-host-hardware');
        expect(markup).not.toContain('Disk I/O');
        expect(markup).not.toContain('Network I/O');
        expect(markup).not.toContain('data-component="host-gauges"');
      });

      it('shows the host readout only on the Gauges page and only with readings', () => {
        for (const page of ['completion', 'triage'] as const)
          expect(
            String(gridSidebarPageContent(page, { projects: live, host: hostGaugeDemoReadings })),
            page,
          ).not.toContain('data-host-resource-summary');
        expect(String(gridSidebarPageContent('gauges', { projects: live }))).not.toContain(
          'data-host-resource-summary',
        );
      });

      it('imports the shared component, not a copy', () => {
        const source = readFileSync(new URL('./terminal-operations-sidebar.tsx', import.meta.url), 'utf8');
        expect(source).toContain("import { HostResourceSummary } from './host-resource-summary';");
        expect(source).not.toMatch(/from '\.\/host-gauges'/);
      });
    });

    describe('Host Stats page reuses the Project sidebar page (HS2-0WVTWP)', () => {
      const summary = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);
      const callouts: HostCallout[] = [{ signal: 'disk', level: 'warning', text: 'Disk almost full' }];
      const allowances = { error: 'Allowances unavailable' };
      const hostless = { ...hostGaugeDemoReadings, hasReport: false };
      const tabsOf = (markup: string) => [...markup.matchAll(/role="tab"[^>]*aria-label="([^"]+)"/g)].map((m) => m[1]);

      it('offers Host Stats fourth only while the host has a report and Live activity is on', () => {
        featureSettings.value = allFeaturesOn();
        expect(gridSidebarPages({ host: hostGaugeDemoReadings })).toEqual([
          'completion',
          'gauges',
          'triage',
          'host-stats',
        ]);
        expect(gridSidebarPages({})).toEqual(['completion', 'gauges', 'triage']);
        expect(gridSidebarPages({ host: hostless })).toEqual(['completion', 'gauges', 'triage']);
        const markup = String(TerminalOperationsSidebar({ projects: live, allLive, host: hostGaugeDemoReadings }));
        expect(markup.match(/role="tab"/g)).toHaveLength(4);
        expect(markup).toContain('Page 4 of 4: Host Stats');
        // Live activity off withholds the page even with a report (HS2-0F8V45), then returns it.
        featureSettings.value = featureSettingsView({ 'live-activity': false });
        expect(gridSidebarPages({ host: hostGaugeDemoReadings })).toEqual(['completion', 'gauges', 'triage']);
        expect(String(TerminalOperationsSidebar({ projects: live, host: hostGaugeDemoReadings }))).not.toContain(
          'Host Stats',
        );
        featureSettings.value = allFeaturesOn();
        expect(gridSidebarPages({ host: hostGaugeDemoReadings })).toContain('host-stats');
      });

      it('shows Completion while a persisted Host Stats page is not offered, and Host Stats once it is', () => {
        featureSettings.value = allFeaturesOn();
        expect(visibleGridSidebarPage(['completion', 'gauges', 'triage'], 'host-stats')).toBe('completion');
        expect(visibleGridSidebarPage(['completion', 'gauges', 'triage'], undefined)).toBe('completion');
        expect(visibleGridSidebarPage(GRID_SIDEBAR_PAGES, 'host-stats')).toBe('host-stats');
        const without = String(TerminalOperationsSidebar({ projects: live, page: 'host-stats', host: hostless }));
        expect(without).toContain('data-page="completion"');
        expect(tabsOf(without)).toEqual(['Page 1 of 3: Completion', 'Page 2 of 3: Gauges', 'Page 3 of 3: Triage']);
        const withReport = String(
          TerminalOperationsSidebar({ projects: live, page: 'host-stats', host: hostGaugeDemoReadings }),
        );
        expect(withReport).toContain('data-page="host-stats"');
        expect(withReport).toContain('data-host-stats-page=""');
      });

      it('renders the same HostStatsPage markup, with the same props, as the Project sidebar', () => {
        featureSettings.value = allFeaturesOn();
        const expected = String(
          HostStatsPage({
            readings: hostGaugeDemoReadings,
            summary,
            callouts,
            hostIsRemote: true,
            allowances,
          }),
        );
        expect(expected).toContain('data-host-header="remote"');
        const grid = String(
          gridSidebarPageContent('host-stats', {
            projects: live,
            host: hostGaugeDemoReadings,
            hostSummary: summary,
            hostCallouts: callouts,
            hostIsRemote: true,
            allowances,
          }),
        );
        expect(grid).toBe(expected);
        // The Project sidebar's Host Stats page, fed the same values, renders the same markup.
        const projectSidebar = String(
          ProjectSidebar({
            completedToday: 0,
            inProgress: 0,
            completionTrend: [],
            branch: 'main',
            unpushed: 0,
            uncommitted: 0,
            views: [{ id: 'all', label: 'Queue', count: 1, icon: 'all' }],
            selectedViewId: 'all',
            commandGroupLabel: 'Commands',
            commands: [],
            commandGroupExpanded: true,
            driveRunning: false,
            driveTool: 'claude',
            openCount: 1,
            upNextCount: 0,
            activeCount: 0,
            live: { callouts, host: hostGaugeDemoReadings, summary, hostIsRemote: true },
            allowances,
            page: 'host-stats',
          }),
        );
        expect(projectSidebar).toContain(expected);
        // No group bodies on Host Stats, and no page body without readings.
        expect(grid).not.toContain('data-grid-sidebar-group');
        expect(String(gridSidebarPageContent('host-stats', { projects: live }))).toBe('');
      });

      it('imports the shared HostStatsPage, not a copy', () => {
        const source = readFileSync(new URL('./terminal-operations-sidebar.tsx', import.meta.url), 'utf8');
        expect(source).toContain("import { HostStatsPage } from './host-stats-page';");
        expect(source).not.toMatch(/function HostStatsPage|data-host-stats-page/);
      });
    });

    describe('statistics openers follow their feature (HS2-CB0QBX)', () => {
      afterEach(resetFeatureSettings);
      const openers = (markup: string) =>
        [...markup.matchAll(/data-action="open-project-stats"[^>]*?data-project-id="([^"]+)"/g)].map((m) => m[1]);
      const markupOf = (page: (typeof GRID_SIDEBAR_PAGES)[number]) =>
        String(gridSidebarPageContent(page, { projects: live, allLive }));
      // A triage row whose statistics feature is off is Kerf's undimmed display row: a non-focusable
      // named group with no action, never a disabled button (HS2-YJQWXX, KF-0JPY4R).
      const displayRows = (markup: string) =>
        [...markup.matchAll(/<div[^>]*data-component="list-item"[^>]*>/g)].filter(
          ([tag]) => /role="group"/.test(tag) && !tag.includes('data-action') && !/data-kui-disabled/.test(tag),
        ).length;
      const disabledButtons = (markup: string) =>
        [...markup.matchAll(/<button[^>]*>/g)].filter(([tag]) => /\sdisabled[\s>=]/.test(tag)).length;

      it('renders every opener as a plain summary while both statistics features are off', () => {
        featureSettings.value = featureSettingsView({ 'project-stats': false, 'cross-project-stats': false });
        const gauges = markupOf('gauges');
        expect(openers(gauges)).toEqual([]);
        expect(gauges.match(/data-interactive="false"/g)).toHaveLength(3);
        expect(gauges).not.toContain('Open project statistics');
        expect(gauges).toContain(
          'aria-label="Live gauges: 1.2k fresh tokens/min, 6 tickets updated in the last hour, May be stuck"',
        );
        const completion = markupOf('completion');
        expect(openers(completion)).toEqual([]);
        expect(completion.match(/data-interactive="false"/g)).toHaveLength(3);
        // Each triage row keeps its live state at full contrast as a display row (HS2-YJQWXX).
        const triage = markupOf('triage');
        expect(triage).not.toContain('Open project statistics');
        expect(openers(triage)).toEqual([]);
        expect(displayRows(triage)).toBe(4);
        expect(disabledButtons(triage)).toBe(0);
      });

      it('opens project statistics only from project groups while cross-project stats is off', () => {
        featureSettings.value = featureSettingsView({ 'project-stats': true, 'cross-project-stats': false });
        for (const page of ['completion', 'gauges'] as const)
          expect(new Set(openers(markupOf(page))), page).toEqual(new Set(['one', 'two']));
        expect(displayRows(markupOf('triage'))).toBe(2);
      });

      it('opens cross-project stats only from All projects while project statistics is off', () => {
        featureSettings.value = featureSettingsView({ 'project-stats': false, 'cross-project-stats': true });
        for (const page of ['completion', 'gauges'] as const)
          expect(new Set(openers(markupOf(page))), page).toEqual(new Set(['all']));
        expect(displayRows(markupOf('triage'))).toBe(2);
      });

      it('restores every opener when both features return, then removes them again', () => {
        featureSettings.value = featureSettingsView({ 'project-stats': true, 'cross-project-stats': true });
        for (const page of ['completion', 'gauges'] as const)
          expect(new Set(openers(markupOf(page))), page).toEqual(new Set(['all', 'one', 'two']));
        expect(markupOf('gauges')).not.toContain('data-interactive="false"');
        expect(displayRows(markupOf('triage'))).toBe(0);
        expect(markupOf('triage')).toContain('Open project statistics');
        featureSettings.value = featureSettingsView({ 'project-stats': false, 'cross-project-stats': false });
        for (const page of ['completion', 'gauges'] as const) expect(openers(markupOf(page)), page).toEqual([]);
        expect(displayRows(markupOf('triage'))).toBe(4);
        expect(disabledButtons(markupOf('triage'))).toBe(0);
      });
    });

    it('scales project gauges to the All projects scale so needles compare (HS2-VFQM4D)', () => {
      // All projects reads 1.2k of a 4.8k peak; each project 1.2k of its own 2.4k peak.
      const shared = { ...allLive, tokensPeakPerMinute: 4800, ticketsPeakPerHour: 24 };
      const markup = String(gridSidebarPageContent('gauges', { projects: live, allLive: shared }));
      expect(markup.match(/data-gauge-scale="all-projects"/g)).toHaveLength(2);
      expect(markup.match(/data-gauge-scale="own"/g)).toHaveLength(1);
      // Every needle (aggregate and both projects) sits at a quarter of the shared full scale.
      expect(markup.match(/data-tone="brand"[^>]*data-fraction="0.25"/g)).toHaveLength(3);
      expect(markup.match(/data-tone="success"[^>]*data-fraction="0.25"/g)).toHaveLength(3);
      // Titles name the shared scale; the aggregate names its own.
      expect(markup.match(/Fresh token rate: 1.2k tokens\/min \(All projects 24-hour peak 4.8k\)/g)).toHaveLength(4);
      expect(markup.match(/Fresh token rate: 1.2k tokens\/min \(24-hour peak 4.8k\)/g)).toHaveLength(2);
      // A lone project has no All projects group and keeps its own scale.
      const single = String(gridSidebarPageContent('gauges', { projects: [defined(live[0])], allLive: shared }));
      expect(single).not.toContain('data-gauge-scale="all-projects"');
      expect(single).toContain('Fresh token rate: 1.2k tokens/min (24-hour peak 2.4k)');
      // Before All projects reports, projects keep their own scale.
      const pending = String(gridSidebarPageContent('gauges', { projects: live }));
      expect(pending).not.toContain('data-gauge-scale="all-projects"');
    });

    it('rests the gauges at zero with no glyph before live state arrives', () => {
      const markup = String(
        gridSidebarPageContent('gauges', {
          projects: live.map(({ id, name, completedToday, inProgress, trend }) => ({
            id,
            name,
            completedToday,
            inProgress,
            trend,
          })),
        }),
      );
      expect(markup).toContain('data-live-state="none"');
      expect(markup).not.toContain('data-live-word=');
      expect(markup.match(/data-empty="true"/g)).toHaveLength(6);
    });

    it.each(Object.keys(LIVE_STATE_ICONS) as LiveWord[])(
      'shows the %s glyph and title on gauges and triage',
      (word) => {
        const projects = [{ id: 'p', name: 'P', completedToday: 0, inProgress: 0, trend: [], live: reading(word) }];
        for (const page of ['gauges', 'triage'] as const) {
          const markup = String(gridSidebarPageContent(page, { projects }));
          expect(markup, page).toContain(`data-lucide="${LIVE_STATE_ICONS[word].name}"`);
          expect(markup, page).toContain(`data-live-word="${word}"`);
          expect(markup, page).toContain(`P: ${LIVE_WORD_LABELS[word]}`);
        }
      },
    );

    it('lists triage rows with the state word and work, durations only in the title', () => {
      const markup = String(gridSidebarPageContent('triage', { projects: live, allLive }));
      expect(markup).toContain('May be stuck');
      expect(markup).toContain('TWO-1 · working');
      expect(markup).toContain('title="Two: May be stuck, no progress for 34 minutes');
      expect(markup).not.toMatch(/>\s*34 ?m(inutes)?\s*</);
      expect(markup).toContain('data-triage-summary="waiting"');
      expect(markup).toContain('3 of 4');
      const calm = String(gridSidebarPageContent('triage', { projects: live, allLive: reading('active') }));
      expect(calm).not.toContain('data-triage-summary="waiting"');
      const unknown = String(
        gridSidebarPageContent('triage', { projects: [{ ...defined(live[0]), live: undefined }] }),
      );
      expect(unknown).toContain('No live state');
      expect(unknown).toContain('data-live-word="none"');
    });
  });
});
