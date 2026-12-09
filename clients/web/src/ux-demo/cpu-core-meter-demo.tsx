import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { Row } from '@kerfjs/ui/row';

import { CpuCoreMeter } from '../components/cpu-core-meter';
import type { HostCpuCoreKind } from '../host-cpu-feed';
import type { DemoModule } from './demo-module';

const MIXED = [96, 81, 62, 44, 33, 21, 12, 6, 2, 0];
const MANY = Array.from({ length: 64 }, (_, index) => (index * 37) % 101);
const kinds = (...runs: [HostCpuCoreKind, number][]) =>
  runs.flatMap(([kind, count]) => Array<HostCpuCoreKind>(count).fill(kind));
/**
 * HS2-MS8V19 synthetic topologies: a two-tier laptop chip, a three-tier chip, and a 24-core hybrid desktop. Each
 * lists its cores in OS order; the meter draws the highest tier first (HS2-DZT1E2).
 */
const TWO_TIER = kinds(['efficiency', 2], ['performance', 8]);
const THREE_TIER = kinds(['standard', 4], ['efficiency', 4], ['performance', 2]);
/** HS2-DZT1E2: an M5 Pro-shaped chip, 10 Performance (`M`) cores on the low ids, then 5 Super (`P`) cores. */
const SUPER_PERFORMANCE = kinds(['standard', 10], ['performance', 5]);
const SUPER_PERFORMANCE_CORES = [8, 22, 41, 13, 5, 37, 60, 18, 2, 29, 94, 71, 88, 46, 83];
const SUPER_PERFORMANCE_NAMES = { performance: 'Super', standard: 'Performance' };
const APPLE_P_E_NAMES = { performance: 'Performance', efficiency: 'Efficiency' };
const HYBRID = kinds(['performance', 8], ['efficiency', 16]);
const HYBRID_CORES = Array.from({ length: 24 }, (_, index) => (index * 41) % 97);

/** Fixed per-core readings (HS2-CPFBWP). Hover the meter for each core's value. */
export function CpuCoreMeterDemo() {
  return (
    <CatalogExampleStack>
      <CatalogExample
        label="Ten Cores"
        note="Each column is one logical core, lit from the bottom in fifths; the top segment takes the warning tone at 80% or more."
      >
        <Row gap="m" vAlign="middle" wrap>
          {CpuCoreMeter({ cores: MIXED })}
          {CpuCoreMeter({ cores: new Array<number>(10).fill(0) })}
        </Row>
      </CatalogExample>
      <CatalogExample
        label="Many Cores"
        note="A machine with many cores narrows its columns to fit the card instead of widening it."
      >
        {CpuCoreMeter({ cores: MANY })}
      </CatalogExample>
      <CatalogExample
        label="Full Width"
        note="At the top of the Host Stats Resources box the meter spans the box, so its columns widen to fit (HS2-MKCJZN)."
      >
        {CpuCoreMeter({ cores: MIXED, width: 'fill' })}
      </CatalogExample>
      <CatalogExample
        label="Core Types"
        note="When the host reports core types, the highest tier draws first at full width, the second tier at three quarters and a third at half, with a wider gap between tiers; the title names each core's tier with the OS's name when it gives one (HS2-MS8V19, HS2-DZT1E2)."
      >
        <Row gap="m" vAlign="middle" wrap>
          {CpuCoreMeter({ cores: MIXED, kinds: TWO_TIER, kindNames: APPLE_P_E_NAMES })}
          {CpuCoreMeter({ cores: MIXED, kinds: THREE_TIER })}
        </Row>
      </CatalogExample>
      <CatalogExample
        label="Super and Performance Cores"
        note="An Apple M5 Pro names its tiers Super and Performance and has no efficiency cores. The five Super cores draw first even though the OS numbers them last (HS2-DZT1E2)."
      >
        {CpuCoreMeter({ cores: SUPER_PERFORMANCE_CORES, kinds: SUPER_PERFORMANCE, kindNames: SUPER_PERFORMANCE_NAMES })}
      </CatalogExample>
      <CatalogExample
        label="Core Types at Full Width"
        note="A 24-core hybrid desktop (8 performance, 16 efficiency) spanning the Resources box."
      >
        {CpuCoreMeter({ cores: HYBRID_CORES, kinds: HYBRID, width: 'fill' })}
      </CatalogExample>
      <CatalogExample
        label="Waiting for a Reading"
        note="After a project switch, before the host's first live frame, every column draws unlit in the host's layout (HS2-A7E4H1)."
      >
        {CpuCoreMeter({ cores: HYBRID_CORES.map(() => 0), kinds: HYBRID, width: 'fill', pending: true })}
      </CatalogExample>
    </CatalogExampleStack>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'cpu-core-meter': { catalogExamples: true, Demo: CpuCoreMeterDemo },
  },
};
