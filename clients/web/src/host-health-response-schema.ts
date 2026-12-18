import * as z from 'zod/v3';

const quantity = z.number().finite();
const integer = z.number().int();
const count = integer.nonnegative();
const safeCount = count.max(Number.MAX_SAFE_INTEGER);
const nullableText = z.string().nullable();
const nullableCount = count.nullable();
const nullableQuantity = quantity.nullable();
const nullableFlag = z.boolean().nullable();

const levels = ['normal', 'warning', 'critical'] as const;
const level = z.enum(levels);
// Unsupported readers and unavailable samples never produce a callout.
const status = z.enum([...levels, 'unsupported', 'unavailable']);
const header = z.object({ status, reason: nullableText, since: nullableText });
const diskSpace = {
  free_bytes: nullableCount,
  total_bytes: nullableCount,
  consumption_bytes_per_hour: nullableCount,
  hours_to_full: nullableQuantity,
};

/** The largest growing Hot Sheet-managed directory (HS2-KK02QB); the name appears only in this snapshot. */
export const hostHealthDiskGrowthSchema = z.object({
  status: z.enum(['baseline', 'measured', 'partial']),
  sampled_at: nullableText,
  directory: nullableText,
  kind: z.enum(['worktree', 'build_cache', 'packages', 'data', 'temp']).nullable(),
  grew_bytes: safeCount.nullable(),
  since: nullableText,
  measured: count,
  directories: count,
});

export const hostHealthDiskSchema = header.extend({
  ...diskSpace,
  volume_id: nullableText,
  volume_label: nullableText,
  // Null before the first walk; older servers omit it.
  growth: hostHealthDiskGrowthSchema.nullish(),
});

export const hostHealthDiskVolumeSchema = z.object({
  // The ticket-store volume has id `store`; other volumes use stable identifiers.
  id: z.string(),
  label: z.string(),
  mount: nullableText,
  store: z.boolean(),
  manual: z.boolean(),
  decision: z.enum(['included', 'excluded', 'pending']),
  present: z.boolean(),
  status: status.nullable(),
  reason: nullableText,
  ...diskSpace,
});

export const hostHealthMemorySchema = header.extend({
  pressure: level.nullable(),
  swap_used_bytes: nullableCount,
  swap_growth_bytes_per_hour: integer.nullable(),
  available_bytes: safeCount.nullish(),
  total_bytes: safeCount.min(1).nullish(),
});

export const hostHealthCpuHistorySchema = z.object({
  bucket_seconds: count.min(1),
  ends_at: nullableText,
  // Epoch-aligned buckets, oldest first. Null marks a bucket with no sample.
  average_percent: z.array(nullableQuantity),
});

export const hostHealthCpuSchema = header.extend({
  busy_percent: nullableQuantity,
  busy_for_seconds: nullableCount,
  top_process: nullableText,
  top_process_percent: nullableQuantity,
  history: hostHealthCpuHistorySchema,
});

export const hostHealthPowerSchema = header.extend({
  on_battery: nullableFlag,
  battery_percent: nullableCount,
  lid_closed: nullableFlag,
  sleep_prevented: nullableFlag,
  idle_sleep_minutes: nullableCount,
});

export const hostHealthNetworkSchema = header.extend({ reachable: nullableFlag, interface: nullableText });
export const hostHealthThermalSchema = header.extend({ throttled: nullableFlag, cpu_speed_limit: nullableCount });

const signals = z.object({
  disk: hostHealthDiskSchema,
  memory: hostHealthMemorySchema,
  cpu: hostHealthCpuSchema,
  power: hostHealthPowerSchema,
  network: hostHealthNetworkSchema,
  thermal: hostHealthThermalSchema,
});

export const hostHealthSnapshotSchema = z.object({
  // Identity and samples describe the server machine, even when viewed remotely.
  host: z.object({ name: z.string(), os: z.string(), arch: z.string() }),
  sampled_at: nullableText,
  valid_until_ms: safeCount.nullish(),
  level,
  signals,
  disks: z.array(hostHealthDiskVolumeSchema),
});

// The disk inventory, volume names and CPU history can be omitted by older servers.
export const hostHealthReplySchema = hostHealthSnapshotSchema.partial({ disks: true }).extend({
  signals: signals.extend({
    disk: hostHealthDiskSchema.partial({ volume_id: true, volume_label: true }),
    cpu: hostHealthCpuSchema.partial({ history: true }),
  }),
});

const thresholdNames = [
  'sample_seconds',
  'disk_warning_free_gib',
  'disk_critical_free_gib',
  'disk_warning_hours_to_full',
  'disk_critical_hours_to_full',
  'swap_warning_growth_mib_per_hour',
  'cpu_warning_percent',
  'cpu_sustain_minutes',
  'battery_critical_percent',
] as const;
type ThresholdName = (typeof thresholdNames)[number];

export const hostHealthThresholdValuesSchema = z.object(
  Object.fromEntries(thresholdNames.map((name) => [name, count])) as Record<ThresholdName, typeof count>,
);
const configuredCount = count.nullish();
export const hostHealthConfiguredThresholdSchema = z.object(
  Object.fromEntries(thresholdNames.map((name) => [name, configuredCount])) as Record<
    ThresholdName,
    typeof configuredCount
  >,
);
export const hostHealthThresholdsSchema = z.object({
  defaults: hostHealthThresholdValuesSchema,
  configured: hostHealthConfiguredThresholdSchema,
  effective: hostHealthThresholdValuesSchema,
});

export type HostHealthLevel = z.infer<typeof level>;
export type HostHealthStatus = z.infer<typeof status>;
export type HostHealthSignalHeader = z.infer<typeof header>;
export type HostHealthCpuHistory = z.infer<typeof hostHealthCpuHistorySchema>;
export type HostHealthDiskVolume = z.infer<typeof hostHealthDiskVolumeSchema>;
export type HostHealthDiskGrowth = z.infer<typeof hostHealthDiskGrowthSchema>;
export type HostHealthDiskDecision = HostHealthDiskVolume['decision'];
export type HostHealthSnapshot = z.infer<typeof hostHealthReplySchema>;
export type HostHealthSignals = HostHealthSnapshot['signals'];
export type HostHealthSignalId = keyof HostHealthSignals;
export type HostHealthThresholdValues = z.infer<typeof hostHealthThresholdValuesSchema>;
export type HostHealthConfiguredThresholds = z.infer<typeof hostHealthConfiguredThresholdSchema>;
export type HostHealthThresholds = z.infer<typeof hostHealthThresholdsSchema>;
