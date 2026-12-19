import { CatalogExample } from '@kerfjs/ui/catalog';

import { GridSidebarGauges } from '../components/grid-sidebar-gauges';
import { LIVE_WORD_LABELS } from '../grid-sidebar-live';
import type { DemoModule } from './demo-module';
import { GRID_SIDEBAR_DEMO_ALL, GRID_SIDEBAR_DEMO_PROJECTS, gridSidebarDemoLive as live } from './grid-sidebar-demo';

const MINUTE = 60_000;

/** One gauge body per state, plus the aggregate without a glyph and the no-live-state rest. */
export function GridSidebarGaugesDemo() {
  const first = GRID_SIDEBAR_DEMO_PROJECTS[0];
  return (
    <>
      {GRID_SIDEBAR_DEMO_PROJECTS.map((project) => (
        <CatalogExample
          label={project.live ? LIVE_WORD_LABELS[project.live.state] : project.name}
          viewport={{ width: 'sidebar' }}
        >
          <GridSidebarGauges projectId={project.id} name={project.name} live={project.live} />
        </CatalogExample>
      ))}
      <CatalogExample label="Waiting on You" viewport={{ width: 'sidebar' }}>
        <GridSidebarGauges
          projectId="review"
          name="UX Review"
          live={live('waiting_on_you', { ticketsUpdatedPerHour: 1, waiting: 2, waitingSlug: 'UXR-7T3Q' })}
        />
      </CatalogExample>
      <CatalogExample label="Stalled" viewport={{ width: 'sidebar' }}>
        <GridSidebarGauges
          projectId="api"
          name="Internal API"
          live={live('stalled', { tokensPeakPerMinute: 1200, stalledSlug: 'API-2M8C', progressAgeMs: 50 * MINUTE })}
        />
      </CatalogExample>
      <CatalogExample label="Halted" viewport={{ width: 'sidebar' }}>
        <GridSidebarGauges
          projectId="api"
          name="Internal API"
          live={live('halted', { tokensPeakPerMinute: 1200, haltedMessage: 'Usage limit reached' })}
        />
      </CatalogExample>
      <CatalogExample label="All Projects (No Glyph)" viewport={{ width: 'sidebar' }}>
        <GridSidebarGauges projectId="all" name="All projects" live={GRID_SIDEBAR_DEMO_ALL} showState={false} />
      </CatalogExample>
      {first ? (
        <CatalogExample label="On the All Projects Scale" viewport={{ width: 'sidebar' }}>
          <GridSidebarGauges
            projectId={first.id}
            name={first.name}
            live={first.live}
            scale={{
              tokensPeakPerMinute: GRID_SIDEBAR_DEMO_ALL.tokensPeakPerMinute,
              ticketsPeakPerHour: GRID_SIDEBAR_DEMO_ALL.ticketsPeakPerHour,
            }}
          />
        </CatalogExample>
      ) : null}
      <CatalogExample label="No Live State" viewport={{ width: 'sidebar' }}>
        <GridSidebarGauges projectId="legacy" name="Legacy Archive" />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from grid-sidebar-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'grid-sidebar-gauges': { catalogExamples: true, Demo: GridSidebarGaugesDemo } },
};
