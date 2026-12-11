import * as z from 'zod/v3';

const text = z.string();
const count = z.number().int().nonnegative();
const flag = z.boolean();
const phase = z.enum(['no_projects', 'no_plan', 'proposed', 'running', 'paused']);
const waveKind = z.enum(['done', 'working_now', 'next', 'then', 'later', 'planned']);
const estimate = z.enum(['started', 'measured', 'default']);
const itemState = z.enum([
  'running',
  'provisional',
  'ready',
  'waits_for_prerequisite',
  'waits_for_permission',
  'waits_for_decision',
  'waits_for_accept',
  'done',
]);
const location = z.enum(['local', 'remote', 'unbound']);
const startBlocked = z.enum(['no_projects', 'no_plan', 'project_software', 'running']);
const ticket = z.object({ connection_id: text, native_id: text });
const targetTicket = ticket.extend({ target_id: text });

export const timelineTargetSchema = z.object({
  target_id: text,
  label: text,
  location,
  machine_label: text.optional(),
  checkout_id: text.optional(),
});

export const timelineRunSchema = z.object({
  run_id: text,
  state: text,
  worker_id: text.optional(),
  lease_expires_at_ms: count.optional(),
  paused: flag,
  cancel_requested: flag,
  unreachable_since_ms: count.optional(),
  last_confirmed_at_ms: count.optional(),
  created_at_ms: count,
  finished_at_ms: count.optional(),
  ci_gate: text.optional(),
  deployment_gate: text.optional(),
  review_gate: text.optional(),
});

export const timelinePermissionSchema = z.object({
  kind: z.literal('permission'),
  request_id: text,
  action: text,
  operation_id: text.optional(),
  requested_at_ms: count.optional(),
});

export const timelineWaitsOnSchema = targetTicket.extend({
  slug: text.optional(),
  step_id: text.optional(),
  reason: text,
});

const timelineMilestoneMemberSchema = ticket.extend({
  slug: text.optional(),
  step_id: text.optional(),
  code: text,
});

const timelineMilestoneWaitSchema = z.object({
  target_id: text,
  milestone_id: text,
  rule: z.enum(['members_finished', 'closed']),
  reason: text,
  title: text.optional(),
  due_on: text.optional(),
  state: text.optional(),
  member_count: count,
  members: z.array(timelineMilestoneMemberSchema).optional(),
});

export const timelinePlacementSchema = z.object({
  at_ms: count,
  decision: z.enum(['start', 'keep', 'unplaced']),
  reason: text.optional(),
  tool: text.optional(),
  model: text.optional(),
  session_id: text.optional(),
  outcome: text.optional(),
  detail: text.optional(),
  retry_at_ms: count.optional(),
});

const timelineProvisionalSchema = z.object({
  state: text,
  basis_review_required: flag.optional(),
  gates: z.array(targetTicket.extend({ slug: text.optional(), result: text })),
});

export const timelineItemSchema = z.object({
  step_id: text,
  goal: ticket,
  goal_slug: text.optional(),
  goal_title: text.optional(),
  target: targetTicket,
  slug: text.optional(),
  title: text.optional(),
  status: text.optional(),
  priority: text.optional(),
  category: text.optional(),
  // The declared site the scheduler chose, or the site the plan names before a run.
  site_id: text.optional(),
  project_label: text,
  location,
  machine_label: text.optional(),
  tool: text.optional(),
  model: text.optional(),
  session_id: text.optional(),
  session_state: text.optional(),
  // Another worker holds the exact ticket and the session placed for it here is free.
  worked_elsewhere: flag.optional(),
  state: itemState,
  level: text,
  reasons: z.array(text).optional(),
  waits_on: z.array(timelineWaitsOnSchema).optional(),
  waits_on_milestones: z.array(timelineMilestoneWaitSchema).optional(),
  run: timelineRunSchema.optional(),
  permission: timelinePermissionSchema.optional(),
  decision: z.object({ note_id: text.optional() }).optional(),
  accept: z.object({ operation_id: text, template_name: text }).optional(),
  placement: timelinePlacementSchema.optional(),
  started_at_ms: count.optional(),
  finished_at_ms: count.optional(),
  estimated_start_ms: count.optional(),
  provisional: timelineProvisionalSchema.optional(),
});

export const timelineWaveSchema = z.object({
  kind: waveKind,
  ordinal: count,
  estimated_start_ms: count.optional(),
  estimate: estimate.optional(),
  items: z.array(timelineItemSchema),
});

const outageReason = z.enum(['disabled', 'unbound', 'unreachable', 'pool_unreadable']);
export const HOME_OUTAGE_REASONS: readonly HomeOutageReason[] = outageReason.options;
export const timelineHomeOutageSchema = z.object({
  home_target_id: text,
  sites: z.array(text),
  since_ms: count.optional(),
  reason: outageReason.optional(),
  detail: text.optional(),
  announced: flag.optional(),
  returned_at_ms: count.optional(),
});

export const timelineKickOffSchema = z.object({
  can_start: flag,
  start_blocked: startBlocked.optional(),
  default_policy: flag.optional(),
  can_pause: flag,
  policy_revision: text.optional(),
});

export const orchestrationTimelineSchema = z.object({
  version: text,
  now_ms: count,
  declared: flag,
  phase,
  automatic: flag,
  // Placement is on because the saved policy leaves it Auto (HS2-R2N33M).
  automatic_by_default: flag.optional(),
  // Placement has never been enabled for this project (HS2-38R8J2).
  never_started: flag.optional(),
  kick_off: timelineKickOffSchema,
  running_since_ms: count.optional(),
  sessions: count,
  targets: z.array(timelineTargetSchema),
  waves: z.array(timelineWaveSchema),
  counts: z.record(text, count),
  wave_minutes: count.min(1),
  estimate,
  home_outages: z.array(timelineHomeOutageSchema).optional(),
});

export const orchestrationTargetLineSchema = z.object({
  owner_checkout_id: text,
  owner_label: text,
  proposed: flag,
  also_planned: count.optional(),
  observed_from: text.optional(),
  item: timelineItemSchema,
});
export const orchestrationTargetLinesSchema = z.object({
  version: text,
  orchestrated: flag,
  lines: z.array(orchestrationTargetLineSchema),
});

export type TimelinePhase = z.infer<typeof phase>;
export type WaveKind = z.infer<typeof waveKind>;
export type EstimateBasis = z.infer<typeof estimate>;
export type TimelineItemState = z.infer<typeof itemState>;
export type TargetLocation = z.infer<typeof location>;
export type StartBlocked = z.infer<typeof startBlocked>;
export type TimelineTarget = z.infer<typeof timelineTargetSchema>;
export type TimelineRun = z.infer<typeof timelineRunSchema>;
export type TimelinePermission = z.infer<typeof timelinePermissionSchema>;
export type TimelineWaitsOn = z.infer<typeof timelineWaitsOnSchema>;
export type TimelineMilestoneMember = z.infer<typeof timelineMilestoneMemberSchema>;
export type TimelineMilestoneWait = z.infer<typeof timelineMilestoneWaitSchema>;
export type TimelinePlacement = z.infer<typeof timelinePlacementSchema>;
export type TimelineItem = z.infer<typeof timelineItemSchema>;
export type TimelineProvisional = z.infer<typeof timelineProvisionalSchema>;
export type TimelineWave = z.infer<typeof timelineWaveSchema>;
export type HomeOutageReason = z.infer<typeof outageReason>;
export type TimelineHomeOutage = z.infer<typeof timelineHomeOutageSchema>;
export type OrchestrationTimeline = z.infer<typeof orchestrationTimelineSchema>;
export type OrchestrationTargetLine = z.infer<typeof orchestrationTargetLineSchema>;
export type OrchestrationTargetLines = z.infer<typeof orchestrationTargetLinesSchema>;
