import { CatalogExample } from '@kerfjs/ui/catalog';

import { HostResourceSummary } from '../components/host-resource-summary';
import type { DemoModule } from './demo-module';
import { hostGaugeDemoReadings, remoteHostGaugeDemoReadings } from './host-gauge-fixtures';
import { DEMO_LIVE_NOW_MS } from './live-section-fixtures';
import { busyAiSummary, DemoFrame, projectSidebarLiveSummary } from './project-sidebar-demo';

/**
 * HS2-2W0XBE: the AI line on the gauges' tick, from synthetic 10 s buckets over the last eight minutes:
 * bursts of model responses with quiet stretches, and a filling bucket that is not drawn.
 */
const slidingAiSummary = projectSidebarLiveSummary && {
  ...projectSidebarLiveSummary,
  tokenSeries: {
    bucketMs: 10_000,
    buckets: Array.from({ length: 48 }, (_, index) => ({
      startMs: Math.floor(DEMO_LIVE_NOW_MS / 10_000) * 10_000 - (47 - index) * 10_000,
      tokens: ([0, 1_800, 400, 0, 0, 2_600, 3_100, 900, 0, 0, 0, 1_200][index % 12] ?? 0) * (1 + (index % 5) / 4),
    })),
  },
};

/** The non-interactive resource summary in both of its layouts (HS2-JS0ZQW). */
export function HostResourceSummaryDemo() {
  return (
    <>
      <DemoFrame label="Project Page">
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={projectSidebarLiveSummary} />
      </DemoFrame>
      <CatalogExample label="Host Stats with CPU History" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={projectSidebarLiveSummary} layout="page" />
      </CatalogExample>
      <CatalogExample label="Host Stats with Per-Core CPU" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary
          readings={{ ...hostGaugeDemoReadings, cpuCores: [14, 33, 72, 0, 46, 11, 86, 38], cpuCoreCount: 8 }}
          summary={projectSidebarLiveSummary}
          layout="page"
        />
      </CatalogExample>
      <CatalogExample label="Host Stats with Per-Core CPU by Core Type" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary
          readings={{
            ...hostGaugeDemoReadings,
            cpuCores: [6, 3, 72, 41, 18, 86, 54, 33, 9, 61],
            cpuCoreKinds: [
              'efficiency',
              'efficiency',
              'performance',
              'performance',
              'performance',
              'performance',
              'performance',
              'performance',
              'performance',
              'performance',
            ],
            cpuCoreCount: 10,
          }}
          summary={projectSidebarLiveSummary}
          layout="page"
        />
      </CatalogExample>
      <CatalogExample label="Host Stats Waiting for Per-Core CPU" viewport={{ width: 'sidebar' }}>
        {/* HS2-A7E4H1: a switched host before its first live frame, with and without a known core layout. */}
        <HostResourceSummary
          readings={{ ...hostGaugeDemoReadings, cpuCoresPending: { count: 8 } }}
          summary={projectSidebarLiveSummary}
          layout="page"
        />
        <HostResourceSummary
          readings={{ ...hostGaugeDemoReadings, cpuCoresPending: {} }}
          summary={projectSidebarLiveSummary}
          layout="page"
        />
      </CatalogExample>
      <CatalogExample label="Sliding AI Usage" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary
          readings={{ ...hostGaugeDemoReadings, nowMs: DEMO_LIVE_NOW_MS }}
          summary={slidingAiSummary}
        />
      </CatalogExample>
      <CatalogExample label="Busy AI Rate" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={busyAiSummary} />
      </CatalogExample>
      <CatalogExample label="Stale and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Measured and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={{ ...remoteHostGaugeDemoReadings, cpu: hostGaugeDemoReadings.cpu }} />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'host-resource-summary': { catalogExamples: true, Demo: HostResourceSummaryDemo },
  },
};
