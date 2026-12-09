import './cpu-core-meter.css';

import type { HostCpuCoreKind, HostCpuCoreKindNames } from '../host-cpu-feed';

export interface CpuCoreMeterProps {
  /** Each logical core's busy percent, in OS order. */
  cores: readonly number[];
  /**
   * `natural` keeps 8px a core (narrowing only when it would overflow); `fill` spans its container's
   * full width, as at the top of the Host Stats Resources box (HS2-MKCJZN).
   */
  width?: 'natural' | 'fill';
  /**
   * Each core's kind, in the same order (HS2-MS8V19). A kind is a tier's rank: performance above standard above
   * efficiency. With kinds the meter draws the highest tier first (HS2-DZT1E2); the second tier present draws at
   * three quarters width and the third at half, with a wider gap where the tier changes. The title names every
   * core's tier, so the difference never relies on the drawing alone. Absent, mismatched or all `unknown` kinds
   * draw every core alike, in OS order.
   */
  kinds?: readonly HostCpuCoreKind[];
  /**
   * The OS's name for each kind (HS2-DZT1E2), such as "Super" and "Performance" on an Apple M5 Pro. A kind
   * without a name keeps its generic label.
   */
  kindNames?: HostCpuCoreKindNames;
  /**
   * HS2-A7E4H1: the host's first live reading has not arrived yet. Every column draws unlit and the name says the
   * meter is waiting, so a project switch shows the meter's own shape instead of another chart.
   */
  pending?: boolean;
}

/** Lit segments per column; the top segment lights only at 80% or more. */
export const CPU_CORE_METER_SEGMENTS = 5;
const COLUMN = 6;
const GAP = 2;
const SEGMENT = 3;
const SEGMENT_GAP = 1;
/**
 * HS2-MS8V19 option B, by tier rank (HS2-DZT1E2): the highest tier present draws full width, the next three
 * quarters, and any lower tier half. An `unknown` core draws full width.
 */
const TIER_COLUMN: readonly number[] = [COLUMN, 4.5, 3];
const CLUSTER_GAP = GAP * 3;
/** Kinds from the highest-performance tier to the lowest. */
const KIND_ORDER: readonly HostCpuCoreKind[] = ['performance', 'standard', 'efficiency', 'unknown'];
const HEIGHT = CPU_CORE_METER_SEGMENTS * SEGMENT + (CPU_CORE_METER_SEGMENTS - 1) * SEGMENT_GAP;

/** How many segments a core's busy percent lights: one per started fifth, none when idle. */
export function cpuCoreMeterLevel(percent: number): number {
  if (!(percent > 0)) return 0;
  return Math.min(CPU_CORE_METER_SEGMENTS, Math.ceil(percent / (100 / CPU_CORE_METER_SEGMENTS)));
}

/**
 * HS2-DZT1E2: the OS core index each column draws, highest-performance tier first and OS order within a tier.
 * Without kinds the columns keep OS order.
 */
export function cpuCoreMeterOrder(count: number, kinds?: readonly (HostCpuCoreKind | undefined)[]): number[] {
  const order = Array.from({ length: count }, (_, index) => index);
  if (!kinds) return order;
  const rank = (index: number) => KIND_ORDER.indexOf(kinds[index] ?? 'unknown');
  return order.sort((left, right) => rank(left) - rank(right) || left - right);
}

/**
 * Each column's x position and width, and the meter's total width, for columns whose kinds are given in drawing
 * order. A column's width follows its tier's rank among the tiers present (HS2-DZT1E2).
 */
export function cpuCoreMeterLayout(count: number, kinds?: readonly (HostCpuCoreKind | undefined)[]) {
  const tiers = KIND_ORDER.filter((kind) => kind !== 'unknown' && kinds?.includes(kind));
  const columnWidth = (kind: HostCpuCoreKind) => {
    const rank = tiers.indexOf(kind);
    return rank < 0 ? COLUMN : (TIER_COLUMN[Math.min(rank, TIER_COLUMN.length - 1)] ?? COLUMN);
  };
  const columns: { x: number; width: number }[] = [];
  let cursor = 0;
  for (let index = 0; index < count; index++) {
    if (index > 0) cursor += kinds && kinds[index] !== kinds[index - 1] ? CLUSTER_GAP : GAP;
    const width = columnWidth(kinds?.[index] ?? 'unknown');
    columns.push({ x: cursor, width });
    cursor += width;
  }
  return { columns, width: Math.max(1, cursor) };
}

/** Kinds that describe these cores: the same count and at least one known kind. */
function usableKinds(cores: readonly number[], kinds: readonly HostCpuCoreKind[] | undefined) {
  return kinds?.length === cores.length && kinds.some((kind) => kind !== 'unknown') ? kinds : undefined;
}

/** A kind's label: the OS's tier name when it gives one (HS2-DZT1E2), otherwise the generic kind. */
function kindLabel(kind: HostCpuCoreKind, names: HostCpuCoreKindNames | undefined) {
  return (kind !== 'unknown' && names?.[kind]?.trim()) || kind;
}

/** The meter's name, in drawing order: highest tier first, counts and cores alike. */
function meterLabel(
  cores: readonly number[],
  kinds: readonly HostCpuCoreKind[] | undefined,
  names: HostCpuCoreKindNames | undefined,
) {
  const named = (kind: HostCpuCoreKind | undefined) =>
    kind && kind !== 'unknown' ? ` (${kindLabel(kind, names)})` : '';
  const counts = kinds
    ? ` (${KIND_ORDER.filter((kind) => kinds.includes(kind))
        .map((kind) => `${kinds.filter((each) => each === kind).length} ${kindLabel(kind, names)}`)
        .join(', ')})`
    : '';
  const values = cores.map((value, index) => `core ${index + 1}${named(kinds?.[index])} ${Math.round(value)}%`);
  return `${cores.length} cores${counts}: ${values.join(', ')}`;
}

/**
 * A per-core busy meter for the This Mac CPU card (HS2-CPFBWP): one LED column per logical core, lit
 * from the bottom like a VU meter, with the top segment in the warning tone. Kerf has no meter for
 * this, so it is an app-owned domain visualization like the glance sparkline. The values are in its
 * title and accessible name; it carries no visible text.
 */
export function CpuCoreMeter({
  cores: given,
  width: sizing = 'natural',
  kinds: givenKinds,
  kindNames,
  pending = false,
}: CpuCoreMeterProps) {
  const usable = usableKinds(given, givenKinds);
  // HS2-DZT1E2: highest-performance tier first; the title and accessible name follow the drawing.
  const order = cpuCoreMeterOrder(given.length, usable);
  const cores = order.map((index) => given[index] ?? 0);
  const kinds = usable && order.map((index) => usable[index] ?? 'unknown');
  const { columns, width } = cpuCoreMeterLayout(cores.length, kinds);
  const label = pending ? `${cores.length} cores: waiting for a reading` : meterLabel(cores, kinds, kindNames);
  return (
    <svg
      class="cpu-core-meter"
      data-component="cpu-core-meter"
      data-cores={String(cores.length)}
      data-width={sizing}
      data-core-kinds={kinds ? 'true' : undefined}
      data-pending={pending ? 'true' : undefined}
      viewBox={`0 0 ${width} ${HEIGHT}`}
      preserveAspectRatio="none"
      style={`--_cpu-core-meter-width: ${width / 16}rem`}
      role="img"
      aria-label={label}
    >
      <title>{label}</title>
      {cores.map((value, column) => {
        const lit = pending ? 0 : cpuCoreMeterLevel(value);
        return Array.from({ length: CPU_CORE_METER_SEGMENTS }, (_, segment) => (
          <rect
            class="cpu-core-meter__segment"
            data-lit={String(segment < lit)}
            data-peak={String(segment === CPU_CORE_METER_SEGMENTS - 1)}
            data-kind={kinds?.[column]}
            x={columns[column]?.x}
            y={HEIGHT - (segment + 1) * SEGMENT - segment * SEGMENT_GAP}
            width={columns[column]?.width}
            height={SEGMENT}
            rx={0.5}
          />
        ));
      })}
    </svg>
  );
}
