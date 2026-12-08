import { CatalogExample } from '@kerfjs/ui/catalog';

import { AiAllowanceSummary } from '../components/ai-allowance-summary';
import { HostStatsPage } from '../components/host-stats-page';
import { allowanceProviders } from '../provider-allowances';
import type { DemoModule } from './demo-module';
import { hostGaugeDemoReadings, remoteHostGaugeDemoReadings } from './host-gauge-fixtures';
import { DEMO_HOST_CALLOUTS, DemoFrame, projectSidebarLiveSummary } from './project-sidebar-demo';
import { edgeAllowances, normalAllowances } from './provider-allowance-fixtures';

/** HS2-DWH09K: synthetic allowance rows read at the demo's render time. */
const demoAllowances = (scenario: 'normal' | 'edge') => {
  const now = Date.now();
  return { providers: allowanceProviders((scenario === 'normal' ? normalAllowances : edgeAllowances)(now), now) };
};

/** The AI allowances readout on its own: every state the Host Stats page can show (HS2-DWH09K). */
export function AiAllowanceSummaryDemo() {
  return (
    <>
      <CatalogExample label="Windows, Limits, and Credits" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('normal')} />
      </CatalogExample>
      <CatalogExample label="Accounts, Stale, Unavailable, and Not Reported" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary {...demoAllowances('edge')} />
      </CatalogExample>
      <CatalogExample label="Before the First Reading" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary />
      </CatalogExample>
      <CatalogExample label="No Readings" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary providers={[]} />
      </CatalogExample>
      <CatalogExample label="Read Failed" viewport={{ width: 'sidebar' }}>
        <AiAllowanceSummary error="The server did not answer." />
      </CatalogExample>
    </>
  );
}

/** The Host Stats sidebar page: resources, per-disk storage, and active network interfaces (HS2-NJE8DW). */
export function HostStatsPageDemo() {
  const multiGpuReadings = {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row) =>
      row.kind === 'gpu'
        ? {
            ...row,
            summary: [],
            devices: [
              ...row.devices,
              { id: 'gpu-two', name: 'GPU 2', readings: [{ label: 'Activity', value: '64%', raw: 64 }] },
            ],
          }
        : row,
    ),
  };
  // HS2-R5W6CP: one interface of each best-guess type; only the physical ones count toward the total.
  const kinds = ['wifi', 'ethernet', 'cellular', 'vpn', 'virtual', 'other'] as const;
  const everyNetworkTypeReadings = {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row) =>
      row.kind === 'network'
        ? {
            ...row,
            devices: kinds.map((kind, index) => ({
              id: `network-${kind}`,
              name: ['en0', 'en7', 'pdp_ip0', 'utun8', 'bridge100', 'xyz0'][index],
              kind,
              counted: kind === 'wifi' || kind === 'ethernet',
              readings: [
                { label: 'RX', value: `${(6 - index) * 2} kB/s`, raw: (6 - index) * 2_000 },
                { label: 'TX', value: `${6 - index} kB/s`, raw: (6 - index) * 1_000 },
              ],
            })),
          }
        : row,
    ),
  };
  return (
    <>
      <DemoFrame label="Local Host">
        <HostStatsPage
          readings={hostGaugeDemoReadings}
          summary={projectSidebarLiveSummary}
          allowances={demoAllowances('normal')}
        />
      </DemoFrame>
      <CatalogExample label="Every Network Interface Type" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={everyNetworkTypeReadings} />
      </CatalogExample>
      <CatalogExample label="Stale and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Multiple GPUs Without a Host Total" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={multiGpuReadings} />
      </CatalogExample>
      <CatalogExample label="Remote Host With Callouts" viewport={{ width: 'sidebar' }}>
        <HostStatsPage
          readings={{ ...hostGaugeDemoReadings, hostName: 'Build host' }}
          callouts={DEMO_HOST_CALLOUTS}
          hostIsRemote
          allowances={demoAllowances('edge')}
        />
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
    'host-stats-page': { catalogExamples: true, Demo: HostStatsPageDemo },
    'ai-allowance-summary': { catalogExamples: true, Demo: AiAllowanceSummaryDemo },
  },
};
