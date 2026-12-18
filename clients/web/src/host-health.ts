import {
  type HostHealthDiskVolume,
  hostHealthReplySchema,
  type HostHealthSignalId,
  type HostHealthSnapshot,
  hostHealthSnapshotSchema,
  type HostHealthStatus,
  type HostHealthThresholds,
  hostHealthThresholdsSchema,
} from './host-health-response-schema';
import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

export type {
  HostHealthConfiguredThresholds,
  HostHealthCpuHistory,
  HostHealthDiskDecision,
  HostHealthDiskGrowth,
  HostHealthDiskVolume,
  HostHealthLevel,
  HostHealthSignalHeader,
  HostHealthSignalId,
  HostHealthSignals,
  HostHealthSnapshot,
  HostHealthStatus,
  HostHealthThresholds,
  HostHealthThresholdValues,
} from './host-health-response-schema';

export const HOST_HEALTH_SIGNALS: readonly HostHealthSignalId[] = hostHealthReplySchema.shape.signals.keyof().options;

/** Volumes detected but not yet included or ignored (HS2-NHK8V8), in the server's order. */
export function pendingDisks(snapshot: HostHealthSnapshot | undefined): HostHealthDiskVolume[] {
  return (snapshot?.disks ?? []).filter((disk) => disk.present && disk.decision === 'pending');
}

/** The server host's health (`GET /host-health`, HS2-DTAVQA, docs/host-health.md). */
export const parseHostHealth: ResponseParser<HostHealthSnapshot> = (value) => {
  if (!hostHealthReplySchema.safeParse(value).success) throw new ServerResponseShapeError('host health');
  return value as HostHealthSnapshot;
};

/** Host-channel snapshots use the complete current health contract. */
export function parseHostHealthSnapshot(value: unknown) {
  const parsed = hostHealthSnapshotSchema.safeParse(value);
  if (!parsed.success) throw new ServerResponseShapeError('host health snapshot');
  return parsed.data;
}

/** `GET`/`PUT /host-health/thresholds`. */
export const parseHostHealthThresholds: ResponseParser<HostHealthThresholds> = (value) => {
  if (!hostHealthThresholdsSchema.safeParse(value).success)
    throw new ServerResponseShapeError('host health thresholds');
  return value as HostHealthThresholds;
};

/** The signals that currently call out, worst first (the dark cockpit shows one line when empty). */
export function hostHealthCallouts(snapshot: HostHealthSnapshot | undefined): HostHealthSignalId[] {
  if (!snapshot) return [];
  const rank = (status: HostHealthStatus) => (status === 'critical' ? 2 : status === 'warning' ? 1 : 0);
  return HOST_HEALTH_SIGNALS.filter((id) => rank(snapshot.signals[id].status) > 0).sort(
    (a, b) => rank(snapshot.signals[b].status) - rank(snapshot.signals[a].status),
  );
}
