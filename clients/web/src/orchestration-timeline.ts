/**
 * HS2-J89JC7: the timeline read model returned by the orchestration timeline and target lines routes.
 * Members skipped by the Rust DTO are optional. Accepted wire objects retain extra fields.
 */
import { isRecord } from './json-value';
import {
  type OrchestrationTargetLines,
  orchestrationTargetLinesSchema,
  type OrchestrationTimeline,
  orchestrationTimelineSchema,
} from './orchestration-timeline-schema';
import { ServerResponseShapeError } from './server-response-parsers';

export type {
  EstimateBasis,
  OrchestrationTargetLine,
  OrchestrationTargetLines,
  OrchestrationTimeline,
  StartBlocked,
  TargetLocation,
  TimelineItem,
  TimelineItemState,
  TimelineMilestoneMember,
  TimelineMilestoneWait,
  TimelinePermission,
  TimelinePhase,
  TimelinePlacement,
  TimelineProvisional,
  TimelineRun,
  TimelineTarget,
  TimelineWaitsOn,
  TimelineWave,
  WaveKind,
} from './orchestration-timeline-schema';

function invalidTimeline(): never {
  throw new ServerResponseShapeError('orchestration timeline');
}

export function parseOrchestrationTimeline(value: unknown): OrchestrationTimeline {
  if (!orchestrationTimelineSchema.safeParse(value).success) invalidTimeline();
  return value as OrchestrationTimeline;
}

/** HS2-S3FKJ7: the target project reads the same validated item shape. */
export function parseOrchestrationTargetLines(value: unknown): OrchestrationTargetLines {
  if (!orchestrationTargetLinesSchema.safeParse(value).success) invalidTimeline();
  return value as OrchestrationTargetLines;
}

/** An orchestration answer the inspector reads a few members of (gates, run events, control results). */
export function parseOrchestrationRecord(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : invalidTimeline();
}

/** An orchestration list answer (validation evidence). */
export function parseOrchestrationList(value: unknown): Array<Record<string, unknown>> {
  return Array.isArray(value) ? value.map(parseOrchestrationRecord) : invalidTimeline();
}
