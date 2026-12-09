import { CatalogExample } from '@kerfjs/ui/catalog';

import { HostGauges } from '../components/host-gauges';
import type { DemoModule } from './demo-module';
import {
  hostGaugeDemoReadings,
  remoteHostGaugeDemoReadings,
  unsupportedMemoryBandwidthDemoReadings,
} from './host-gauge-fixtures';

/** The sidebar's host gauges with current, per-core, compact, unsupported-bandwidth and old or missing remote readings. */
function HostGaugesDemo() {
  return (
    <>
      <CatalogExample label="Per-Core Readings" viewport={{ width: 'sidebar' }}>
        <HostGauges readings={{ ...hostGaugeDemoReadings, cpuCores: [12, 81, 64, 46, 0, 35, 18, 82] }} showTrend />
      </CatalogExample>
      <CatalogExample label="Current Readings" viewport={{ width: 'sidebar' }}>
        <HostGauges readings={hostGaugeDemoReadings} showTrend />
      </CatalogExample>
      <CatalogExample label="Compact Readings" viewport={{ width: 'sidebar' }}>
        <HostGauges readings={hostGaugeDemoReadings} compact />
      </CatalogExample>
      <CatalogExample label="Memory Bandwidth Unsupported" viewport={{ width: 'sidebar' }}>
        <HostGauges readings={unsupportedMemoryBandwidthDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Remote Host with Old or Missing Readings" viewport={{ width: 'sidebar' }}>
        <HostGauges readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from grid-sidebar-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'host-gauges': { catalogExamples: true, Demo: HostGaugesDemo } },
};
