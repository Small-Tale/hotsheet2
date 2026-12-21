import { CatalogExample } from '@kerfjs/ui/catalog';

import { HostStatsPage } from '../components/host-stats-page';
import type { HostGpuVram } from '../host-hardware-feed';
import { formatByteRate, type HostHardwareRow } from '../host-hardware-readings';
import { allowanceSummary } from '../provider-allowances';
import type { DemoModule } from './demo-module';
import {
  hostGaugeDemoReadings,
  remoteHostGaugeDemoReadings,
  unsupportedMemoryBandwidthDemoReadings,
} from './host-gauge-fixtures';
import { DEMO_HOST_CALLOUTS, DemoFrame, projectSidebarLiveSummary } from './project-sidebar-demo';
import {
  edgeAllowances,
  namedProfileAllowances,
  normalAllowances,
  sessionAllowances,
} from './provider-allowance-fixtures';

const DEMO_SNAPSHOTS = {
  normal: normalAllowances,
  edge: edgeAllowances,
  'named-profiles': namedProfileAllowances,
  // HS2-6Q98HJ: Claude Code's newest bound session reading, and before any session has reported.
  session: (now: number) => sessionAllowances(now),
  'session-unreported': (now: number) => sessionAllowances(now, false),
};

/** HS2-DWH09K: synthetic allowance rows read at the demo's render time. */
export const demoAllowances = (scenario: keyof typeof DEMO_SNAPSHOTS) => {
  const now = Date.now();
  return allowanceSummary(DEMO_SNAPSHOTS[scenario](now), now);
};

const GIB = 1024 ** 3;
const dedicated = (used: number, total: number): HostGpuVram => ({
  state: 'dedicated',
  used_bytes: used * GIB,
  total_bytes: total * GIB,
});
const SHARED: HostGpuVram = { state: 'shared', used_bytes: null, total_bytes: null };

/** HS2-5KN88Q: the demo readings with these synthetic GPU devices. */
function withGpus(devices: { name: string; percent: number; vram?: HostGpuVram }[]) {
  return {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row): HostHardwareRow =>
      row.kind === 'gpu'
        ? {
            ...row,
            summary: [],
            devices: devices.map(({ name, percent, vram }, index) => ({
              id: `gpu-${index}`,
              name,
              readings: [{ label: 'Activity', value: `${percent}%`, raw: percent }],
              ...(vram ? { vram } : {}),
            })),
          }
        : row,
    ),
  };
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
  const interfaces = [
    ['wifi', 'en0'],
    ['ethernet', 'en7'],
    ['cellular', 'pdp_ip0'],
    ['vpn', 'utun8'],
    ['virtual', 'bridge100'],
    ['other', 'xyz0'],
  ] as const;
  const everyNetworkTypeReadings = {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row) =>
      row.kind === 'network'
        ? {
            ...row,
            devices: interfaces.map(([kind, name], index) => ({
              id: `network-${kind}`,
              name,
              kind,
              counted: kind === 'wifi' || kind === 'ethernet',
              readings: [
                { label: 'RX', value: formatByteRate((6 - index) * 200_000), raw: (6 - index) * 200_000 },
                { label: 'TX', value: formatByteRate((6 - index) * 100_000), raw: (6 - index) * 100_000 },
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
      <CatalogExample
        label="Memory Bandwidth Unsupported"
        note="Hosts without a verified memory-controller reader say Unsupported instead of a zero (HS2-Z6M1W2)."
        viewport={{ width: 'sidebar' }}
      >
        <HostStatsPage readings={unsupportedMemoryBandwidthDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Stale and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Multiple GPUs Without a Host Total" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={multiGpuReadings} />
      </CatalogExample>
      <CatalogExample
        label="Identical GPUs With Dedicated VRAM"
        note="The model is named once under the title and the cells are numbered; each cell's bar shows that GPU's VRAM in use (HS2-5KN88Q)."
        viewport={{ width: 'sidebar' }}
      >
        <HostStatsPage
          readings={withGpus([
            { name: 'NVIDIA GeForce RTX 4090', percent: 87, vram: dedicated(19, 24) },
            { name: 'NVIDIA GeForce RTX 4090', percent: 31, vram: dedicated(6.2, 24) },
          ])}
        />
      </CatalogExample>
      <CatalogExample
        label="Integrated and Discrete GPUs"
        note="A GPU that shares system memory says so in words instead of drawing an empty bar."
        viewport={{ width: 'sidebar' }}
      >
        <HostStatsPage
          readings={withGpus([
            { name: 'Intel UHD Graphics 630', percent: 12, vram: SHARED },
            { name: 'AMD Radeon Pro 5500M', percent: 58, vram: dedicated(2.9, 8) },
          ])}
        />
      </CatalogExample>
      <CatalogExample
        label="Four GPUs With Shared Memory"
        note="Without dedicated VRAM on any device the grid shows the usage dials only."
        viewport={{ width: 'sidebar' }}
      >
        <HostStatsPage
          readings={withGpus(
            [12, 71, 40, 3].map((percent) => ({ name: 'Synthetic Pro W6800X', percent, vram: SHARED })),
          )}
        />
      </CatalogExample>
      <CatalogExample label="Named Native Profiles" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={hostGaugeDemoReadings} allowances={demoAllowances('named-profiles')} />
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
  },
};
