import type { HostHealthDiskGrowth, HostHealthDiskVolume, HostHealthSnapshot, HostHealthStatus } from '../host-health';

/**
 * Deterministic server-host snapshots in the server's exact `GET /host-health` shape (HS2-DTAVQA)
 * for the This Mac demo and tests (HS2-NS0AYR). Synthetic host name only.
 */

const GIB = 1024 ** 3;
const header = (status: HostHealthStatus, reason: string | null = null) => ({ status, reason, since: null });

export type HostHealthScenario =
  | 'normal'
  | 'crossed'
  | 'unsupported'
  | 'disks'
  | 'long-process'
  | 'growth-measured'
  | 'growth-partial'
  | 'growth-none';

/** HS2-KK02QB: a synthetic worktree name long enough to truncate on a narrow Disk card. */
export const LONG_WORKTREE_LABEL = 'worktrees/agent-synthetic-renderer-diagnostics-background-worker-extended';

/** The largest growing directory for each growth scenario (HS2-KK02QB); synthetic names only. */
export function diskGrowthFixture(
  scenario: 'growth-measured' | 'growth-partial' | 'growth-none',
): HostHealthDiskGrowth | null {
  if (scenario === 'growth-none') return null;
  const partial = scenario === 'growth-partial';
  return {
    status: partial ? 'partial' : 'measured',
    sampled_at: '2026-11-06T10:45:00Z',
    directory: partial ? LONG_WORKTREE_LABEL : 'worktrees/hs2-x',
    kind: 'worktree',
    grew_bytes: partial ? Math.round(3.4 * GIB) : 12 * GIB,
    since: '2026-11-06T09:45:00Z',
    measured: partial ? 9 : 14,
    directories: 14,
  };
}

/** HS2-2TEAFA: a long, unbroken synthetic process name, the kind a CPU card must truncate. */
// HS2-6G0BFT: long enough to overflow the CPU card at every tested width with any platform's fonts.
export const LONG_PROCESS_NAME =
  'com.example.SyntheticRenderer.WebContent.Development.Helper.Extended.Diagnostics.Worker.Subprocess.Background.Agent';

const volume = (id: string, label: string, overrides: Partial<HostHealthDiskVolume> = {}): HostHealthDiskVolume => ({
  id,
  label,
  mount: `/Volumes/${label}`,
  store: false,
  manual: false,
  decision: 'included',
  present: true,
  status: 'normal',
  reason: null,
  free_bytes: 900 * GIB,
  total_bytes: 1863 * GIB,
  consumption_bytes_per_hour: 0,
  hours_to_full: null,
  ...overrides,
});

/**
 * The volumes of the `disks` scenario (HS2-NHK8V8): the store's, an included backup drive past its warning
 * line, a newly detected scratch drive awaiting a choice, an ignored camera card, and an included archive
 * drive that is not connected.
 */
export function hostHealthDisksFixture(): HostHealthDiskVolume[] {
  return [
    volume('store', 'Macintosh HD', { mount: null, store: true, free_bytes: 212 * GIB, total_bytes: 494 * GIB }),
    volume('uuid:0A1B2C3D-0000-4000-8000-000000000001', 'Backup', {
      status: 'warning',
      reason: 'low_free_space',
      free_bytes: 14 * GIB,
      consumption_bytes_per_hour: 1.5 * GIB,
      hours_to_full: 9.3,
    }),
    volume('uuid:0A1B2C3D-0000-4000-8000-000000000002', 'Scratch', {
      decision: 'pending',
      status: null,
      consumption_bytes_per_hour: null,
      free_bytes: 410 * GIB,
      total_bytes: 931 * GIB,
    }),
    volume('uuid:0A1B2C3D-0000-4000-8000-000000000003', 'Camera', {
      decision: 'excluded',
      status: null,
      consumption_bytes_per_hour: null,
      free_bytes: 2 * GIB,
      total_bytes: 64 * GIB,
    }),
    volume('uuid:0A1B2C3D-0000-4000-8000-000000000004', 'Archive', {
      present: false,
      status: null,
      free_bytes: null,
      total_bytes: null,
      consumption_bytes_per_hour: null,
    }),
  ];
}

export function hostHealthFixture(scenario: HostHealthScenario = 'normal'): HostHealthSnapshot {
  if (scenario === 'unsupported')
    return {
      host: { name: 'build-box', os: 'windows', arch: 'x86_64' },
      sampled_at: '2026-11-06T10:47:00Z',
      level: 'normal',
      signals: {
        disk: {
          ...header('unsupported'),
          free_bytes: null,
          total_bytes: null,
          consumption_bytes_per_hour: null,
          hours_to_full: null,
        },
        memory: { ...header('unsupported'), pressure: null, swap_used_bytes: null, swap_growth_bytes_per_hour: null },
        cpu: {
          ...header('unsupported'),
          busy_percent: null,
          busy_for_seconds: null,
          top_process: null,
          top_process_percent: null,
        },
        power: {
          ...header('unavailable'),
          on_battery: null,
          battery_percent: null,
          lid_closed: null,
          sleep_prevented: null,
          idle_sleep_minutes: null,
        },
        network: { ...header('unsupported'), reachable: null, interface: null },
        thermal: { ...header('unsupported'), throttled: null, cpu_speed_limit: null },
      },
    };
  if (scenario === 'long-process') {
    const base = hostHealthFixture('normal');
    return {
      ...base,
      signals: {
        ...base.signals,
        cpu: { ...base.signals.cpu, top_process: LONG_PROCESS_NAME, top_process_percent: 97 },
      },
    };
  }
  if (scenario === 'growth-measured' || scenario === 'growth-partial' || scenario === 'growth-none') {
    const base = hostHealthFixture('normal');
    return {
      ...base,
      signals: { ...base.signals, disk: { ...base.signals.disk, growth: diskGrowthFixture(scenario) } },
    };
  }
  if (scenario === 'disks') {
    const base = hostHealthFixture('normal');
    return {
      ...base,
      level: 'warning',
      signals: {
        ...base.signals,
        disk: {
          ...header('warning', 'low_free_space'),
          free_bytes: 14 * GIB,
          total_bytes: 1863 * GIB,
          consumption_bytes_per_hour: 1.5 * GIB,
          hours_to_full: 9.3,
          volume_id: 'uuid:0A1B2C3D-0000-4000-8000-000000000001',
          volume_label: 'Backup',
        },
      },
      disks: hostHealthDisksFixture(),
    };
  }
  const crossed = scenario === 'crossed';
  return {
    host: { name: 'studio', os: 'macos', arch: 'aarch64' },
    sampled_at: '2026-11-06T10:47:00Z',
    level: crossed ? 'critical' : 'normal',
    signals: {
      disk: {
        ...(crossed ? header('warning', 'projected_full') : header('normal')),
        free_bytes: crossed ? 18 * GIB : 212 * GIB,
        total_bytes: 494 * GIB,
        consumption_bytes_per_hour: crossed ? Math.round(2.1 * GIB) : 0,
        hours_to_full: crossed ? 8.6 : null,
      },
      memory: {
        ...header('normal'),
        pressure: 'normal',
        swap_used_bytes: Math.round(1.2 * GIB),
        swap_growth_bytes_per_hour: 0,
      },
      cpu: {
        ...(crossed ? header('warning', 'sustained_cpu') : header('normal')),
        busy_percent: crossed ? 94 : 34,
        busy_for_seconds: crossed ? 960 : 0,
        top_process: 'cargo',
        top_process_percent: crossed ? 410 : 88,
        history: {
          bucket_seconds: 300,
          ends_at: '2026-11-06T10:50:00Z',
          average_percent: crossed
            ? [41, 38, 52, 60, 71, 88, 93, 95, 96, 94, 95, 94]
            : [null, null, null, 12, 18, 9, 22, 41, 37, 28, 31, 34],
        },
      },
      power: {
        ...header('normal'),
        on_battery: false,
        battery_percent: 100,
        lid_closed: false,
        sleep_prevented: true,
        idle_sleep_minutes: 10,
      },
      network: crossed
        ? { ...header('critical', 'no_default_route'), reachable: false, interface: null }
        : { ...header('normal'), reachable: true, interface: 'en0' },
      thermal: { ...header('normal'), throttled: false, cpu_speed_limit: 100 },
    },
  };
}
