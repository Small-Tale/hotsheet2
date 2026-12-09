import {
  frameCoreKindNames,
  frameCoreKinds,
  type HostCpuCoreKind,
  type HostCpuCoreKindNames,
  type HostCpuFeedState,
} from './host-cpu-feed';
import type { HostHardwareFeedState } from './host-hardware-feed';
import { type HostHardwareRow, hostHardwareRows } from './host-hardware-readings';
import type { HostHealthCpuHistory, HostHealthDiskVolume } from './host-health';
import type { HostHealthResourceState } from './host-health-resource';
import { formatBytes } from './stats-this-mac';

export type HostGaugeReading =
  { status: 'live'; percent: number; valueText: string } | { status: 'stale' | 'unavailable' };

export interface HostGaugeReadings {
  hostName: string;
  hasReport: boolean;
  cpu: HostGaugeReading;
  memory: HostGaugeReading;
  /** The host's physical memory (HS2-NX41K9); capacity does not go stale with the sample. */
  memoryTotalBytes?: number;
  cpuCores?: readonly number[];
  /** Each of `cpuCores`' kind (HS2-MS8V19); absent when the host cannot tell its cores apart. */
  cpuCoreKinds?: readonly HostCpuCoreKind[];
  /** The OS's names for `cpuCoreKinds` (HS2-DZT1E2); absent keeps the generic labels. */
  cpuCoreKindNames?: HostCpuCoreKindNames;
  /** Logical cores in the host's newest live CPU frame (HS2-D2TY03), the per-core meter's count; it does not go stale. */
  cpuCoreCount?: number;
  /**
   * HS2-A7E4H1: the selected host's live CPU feed has not delivered its first live frame yet (nothing, or only
   * `starting`), so the per-core meter is on its way. Carries the core layout when the starting frame or this
   * host's last layout tells it. Absent once cores arrive, and for a feed that is unsupported, failed or stale.
   */
  cpuCoresPending?: CpuCoreLayout;
  cpuTrend: readonly number[];
  hardware?: readonly HostHardwareRow[];
  disks?: readonly HostHealthDiskVolume[];
  /** How current the selected host's report is (HS2-34KY0D). `ageMs` is time since its newest sample, absent when
   * no sample carries a time; `current` is false once every sample is past its freshness cutoff or the feed errs. */
  report?: { ageMs?: number; current: boolean };
  /**
   * HS2-RV6YTR: the host gauges' tick, the sample time of the newest current CPU or hardware frame. The AI
   * usage graph beside them ends its time axis here, so it moves when the gauges do. It changes only when a
   * frame arrives, never on an unrelated render; absent while no live frame is current.
   */
  nowMs?: number;
}

/** A host's per-core meter layout: how many logical cores, and their kinds when the host tells them apart. */
export interface CpuCoreLayout {
  count?: number;
  kinds?: readonly HostCpuCoreKind[];
  /** The OS's names for `kinds` (HS2-DZT1E2). */
  kindNames?: HostCpuCoreKindNames;
}

/** HS2-A7E4H1: the layout a frame describes, if it lists any cores. */
export function cpuCoreLayout(frame: HostCpuFeedState['frame']): CpuCoreLayout | undefined {
  const count = coreCount(frame);
  if (count === undefined) return undefined;
  const kinds = frameCoreKinds(frame);
  const kindNames = frameCoreKindNames(frame);
  return kinds ? { count, kinds, ...(kindNames ? { kindNames } : {}) } : { count };
}

const FAST_FRAME_MAX_AGE_MS = 15_000;
// Older servers publish crossings and coarse changes but provide no freshness deadline.
const LEGACY_SAMPLE_MAX_AGE_MS = 10 * 60_000;

const asPercent = (value: number | null | undefined) =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100 ? value : undefined;

function reading(percent: number | undefined, stale: boolean, detail?: string): HostGaugeReading {
  if (percent === undefined) return { status: 'unavailable' };
  if (stale) return { status: 'stale' };
  return { status: 'live', percent, valueText: detail ?? `${Math.round(percent)}%` };
}

function recentCpuTrend(history: HostHealthCpuHistory | undefined): number[] {
  if (!history?.ends_at) return [];
  const samples: number[] = [];
  for (const value of history.average_percent.slice(-6).reverse()) {
    const percent = asPercent(value);
    if (percent === undefined) break;
    samples.push(Math.round(percent));
  }
  return samples.length > 1 ? samples.reverse() : [];
}

/** HS2-D2TY03: a frame's logical core count, the same cores the per-core meter draws; none without a reading. */
function coreCount(frame: HostCpuFeedState['frame']): number | undefined {
  const cores: unknown = frame?.core_percent;
  return Array.isArray(cores) && cores.length > 0 ? cores.length : undefined;
}

/** Project the selected host's current values. Absence never becomes zero. */
export function hostGaugeReadings(
  health: HostHealthResourceState | undefined,
  cpuFeed: HostCpuFeedState | undefined,
  fallbackName: string,
  nowMs: number,
  hardware?: HostHardwareFeedState,
  /** HS2-A7E4H1: this host's last known core layout, for the meter shown before the first live frame. */
  rememberedCores?: CpuCoreLayout,
): HostGaugeReadings {
  const snapshot = health?.snapshot;
  const sampledAt = Date.parse(snapshot?.sampled_at ?? '');
  const expiresAt = snapshot?.valid_until_ms ?? sampledAt + LEGACY_SAMPLE_MAX_AGE_MS;
  const stale = Boolean(health?.error) || !Number.isFinite(expiresAt) || nowMs >= expiresAt;
  const frame = cpuFeed?.frame;
  const hardwareFrame = hardware?.frame;
  const fastPercent = frame?.status === 'live' ? asPercent(frame.busy_percent) : undefined;
  const fastAt = Date.parse(frame?.sampled_at ?? '');
  const fastStale = Boolean(cpuFeed?.error) || !Number.isFinite(fastAt) || nowMs - fastAt >= FAST_FRAME_MAX_AGE_MS;
  const cores = frame?.status === 'live' && !fastStale ? frame.core_percent : undefined;
  const sampledPercent = asPercent(snapshot?.signals.cpu.busy_percent);
  const cpu =
    fastPercent !== undefined && !fastStale
      ? reading(fastPercent, false)
      : sampledPercent !== undefined
        ? reading(sampledPercent, stale)
        : reading(fastPercent, fastStale);

  const { available_bytes: available, total_bytes: total } = snapshot?.signals.memory ?? {};
  let memory: HostGaugeReading = { status: 'unavailable' };
  if (available != null && total != null && total > 0 && available >= 0 && available <= total) {
    const used = total - available;
    const percent = (100 * used) / total;
    memory = reading(percent, stale, `${Math.round(percent)}%, ${formatBytes(used)} of ${formatBytes(total)} used`);
  }
  // The header's freshness follows the newest sample from any feed (HS2-34KY0D).
  const hardwareAt = Date.parse(hardwareFrame?.sampled_at ?? '');
  const hardwareCurrent = !hardware?.error && Number.isFinite(hardwareAt) && nowMs - hardwareAt < FAST_FRAME_MAX_AGE_MS;
  const newestAt = Math.max(...[fastAt, sampledAt, hardwareAt].filter(Number.isFinite));
  const current = (Number.isFinite(fastAt) && !fastStale) || (snapshot !== undefined && !stale) || hardwareCurrent;
  // The newest live frame's own time, not the render's clock (HS2-RV6YTR).
  const liveTimes = [
    ...(Number.isFinite(fastAt) && !fastStale ? [fastAt] : []),
    ...(hardwareCurrent ? [hardwareAt] : []),
  ];
  const tickAt = liveTimes.length ? Math.max(...liveTimes) : undefined;
  const failed = Boolean(health?.error || cpuFeed?.error || hardware?.error);
  // A selected feed still waiting for its first live frame (HS2-A7E4H1); no feed means no sidebar meter at all.
  const coresPending = cpuFeed !== undefined && !cpuFeed.error && (frame === undefined || frame.status === 'starting');
  const pendingLayout = cpuCoreLayout(frame) ?? rememberedCores ?? {};
  const hasReport =
    snapshot !== undefined ||
    frame?.sampled_at != null ||
    frame?.status === 'unavailable' ||
    hardwareFrame?.readings != null ||
    hardwareFrame?.status === 'unavailable';
  return {
    hostName: snapshot?.host.name.trim() || fallbackName,
    // Older servers' HTTP 404 becomes an unsupported hardware placeholder with no readings.
    hasReport,
    ...(tickAt === undefined ? {} : { nowMs: tickAt }),
    cpu,
    memory,
    ...(total != null && Number.isFinite(total) && total > 0 ? { memoryTotalBytes: total } : {}),
    ...(cores?.length && cores.every((value) => asPercent(value) !== undefined)
      ? {
          cpuCores: cores,
          ...(frameCoreKinds(frame) ? { cpuCoreKinds: frameCoreKinds(frame) } : {}),
          ...(frameCoreKindNames(frame) ? { cpuCoreKindNames: frameCoreKindNames(frame) } : {}),
        }
      : {}),
    ...(coreCount(frame) ? { cpuCoreCount: coreCount(frame) } : {}),
    ...(coresPending ? { cpuCoresPending: pendingLayout } : {}),
    cpuTrend: stale ? [] : recentCpuTrend(snapshot?.signals.cpu.history),
    ...(hardware ? { hardware: hostHardwareRows(hardware, nowMs) } : {}),
    // A feed that answered without a sample time (starting, unavailable) makes no freshness claim unless it failed.
    ...(Number.isFinite(newestAt)
      ? { report: { ageMs: Math.max(0, nowMs - newestAt), current } }
      : failed
        ? { report: { current: false } }
        : {}),
    ...(snapshot?.disks
      ? { disks: snapshot.disks.filter((disk) => disk.present && disk.decision === 'included') }
      : {}),
  };
}
