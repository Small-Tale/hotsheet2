import * as z from 'zod/v3';

const nonnegativeInteger = z.number().int().nonnegative();
const itemKind = z.enum(['rule', 'skill']);

export const guidanceRevisionSchema = z.object({
  version: nonnegativeInteger,
  sha256: z.string(),
  commit: z.string(),
  minimum_hotsheet_version: z.string().nullable(),
  compatible: z.boolean(),
});

export const guidanceRuleSchema = z.object({
  name: z.string(),
  description: z.string(),
  version: nonnegativeInteger,
  installed_version: nonnegativeInteger.nullable(),
  owner: z.string().nullable(),
  tags: z.array(z.string()),
  selected: z.boolean(),
  chosen_version: nonnegativeInteger,
  pinned_sha256: z.string(),
  chosen_sha256: z.string(),
  chosen_commit: z.string(),
  compatible: z.boolean(),
  minimum_hotsheet_version: z.string().nullable(),
  historical_versions: z.array(guidanceRevisionSchema),
});

export const guidanceSkillSchema = z.object({ name: z.string(), selected: z.boolean() });

export const guidanceSourceSchema = z.object({
  id: z.string(),
  group_id: z.string().nullish(),
  repository: z.string(),
  requested_ref: z.string(),
  commit: z.string(),
  rules: z.array(guidanceRuleSchema),
  skills: z.array(guidanceSkillSchema),
});

/** A bundled Hot Sheet guidance section and whether the project keeps it (HS2-0CE1A1). */
export const guidanceBundledSectionSchema = z.object({
  name: z.string(),
  version: z.number().int().nonnegative(),
  enabled: z.boolean(),
});

export const guidanceOverviewSchema = z.object({
  owner: z.enum(['builtin', 'rulesync']),
  pending_consolidation_review: z.boolean(),
  explicit_selection: z.boolean(),
  default_repository: z.string(),
  local_rules: z.array(z.string()),
  bundled_sections: z.array(guidanceBundledSectionSchema),
  sources: z.array(guidanceSourceSchema),
});

// Older servers omit the review inventory and rule selection metadata (HS2-D3SXNB).
const guidanceRuleReplySchema = guidanceRuleSchema.partial({
  chosen_version: true,
  pinned_sha256: true,
  chosen_sha256: true,
  chosen_commit: true,
  compatible: true,
  minimum_hotsheet_version: true,
  historical_versions: true,
});
export const guidanceOverviewReplySchema = guidanceOverviewSchema
  // Servers before HS2-0CE1A1 omit bundled_sections; the page then shows no bundled section list.
  .partial({ pending_consolidation_review: true, local_rules: true, bundled_sections: true })
  .extend({ sources: z.array(guidanceSourceSchema.extend({ rules: z.array(guidanceRuleReplySchema) })) });

export const guidanceSourceUpdateSchema = z.object({
  id: z.string(),
  requested_ref: z.string(),
  pinned_commit: z.string(),
  observed_commit: z.string().nullable(),
  state: z.enum(['current', 'revision_changed', 'pinned', 'tag_moved', 'check_failed']),
  reason: z.string().optional(),
  other_refs: z.array(z.object({ reference: z.string(), commit: z.string() })),
  other_refs_truncated: z.boolean(),
  other_refs_reason: z.string().optional(),
});

export const guidanceChangeSchema = z.object({
  name: z.string(),
  kind: itemKind,
  change: z.enum(['added', 'removed', 'updated']),
  selected: z.boolean(),
  before_version: nonnegativeInteger.nullable(),
  after_version: nonnegativeInteger.nullable(),
});

export const guidanceSourceReviewSchema = z.object({
  update: guidanceSourceUpdateSchema,
  changes: z.array(guidanceChangeSchema),
});

export const guidanceBatchSourceSchema = z.object({
  id: z.string(),
  repository: z.string(),
  refs: z.array(z.string()),
});

export const guidanceReviewedPinSchema = z.object({
  id: z.string(),
  group_id: z.string(),
  repository: z.string(),
  requested_ref: z.string(),
  commit: z.string(),
  rules: nonnegativeInteger,
  skills: nonnegativeInteger,
});

export const guidanceBatchReviewSchema = z.object({
  requests: z.array(guidanceBatchSourceSchema),
  pins: z.array(guidanceReviewedPinSchema),
});

export const guidanceRulePreviewSchema = z.object({
  owner: z.enum(['builtin', 'rulesync']),
  current: z.string().nullable(),
  pinned: z.string(),
  after: z.string().nullable(),
  outcome: z.enum(['add', 'replace', 'current', 'protected']),
});

export const guidanceRecommendationSchema = z.object({
  source: z.string(),
  kind: itemKind,
  name: z.string(),
  version: nonnegativeInteger,
  description: z.string(),
  pinned_commit: z.string(),
  evidence: z.array(z.string()),
  fingerprint: z.string(),
  selected: z.boolean(),
  installed_version: nonnegativeInteger.nullable(),
  state: z.enum(['new', 'accepted', 'dismissed', 'selected']),
});

export const guidanceRecommendationReportSchema = z.object({
  fingerprint: z.string(),
  signals: z.array(z.object({ key: z.string(), evidence: z.string() })),
  candidates: z.array(guidanceRecommendationSchema),
  changes: z.array(
    z.object({
      source: z.string(),
      kind: itemKind,
      name: z.string(),
      change: z.enum(['new', 'changed', 'withdrawn']),
    }),
  ),
  source_registration_suggested: z.boolean(),
  first_accept_replaces_bundled_default: z.boolean(),
});

export const guidanceInterviewCandidateSchema = z.object({
  id: z.string(),
  source: z.string(),
  kind: itemKind,
  name: z.string(),
  version: nonnegativeInteger,
  pinned_commit: z.string(),
  selected: z.boolean(),
  evidence: z.array(z.string()),
});

export const guidanceInterviewAdviceSchema = z.object({
  candidate_id: z.string(),
  stance: z.enum(['consider', 'avoid', 'uncertain']),
  explanation: z.string(),
});

export const guidanceInterviewAnswerSchema = z.object({ advice: z.array(guidanceInterviewAdviceSchema) });

export const guidanceInterviewReviewSchema = z.object({
  state: z.enum(['not_started', 'awaiting_answer', 'answered']),
  preview: z.object({
    fingerprint: z.string(),
    context: z.object({
      signals: z.array(z.string()),
      candidates: z.array(guidanceInterviewCandidateSchema),
    }),
    questions: z.array(z.object({ id: z.string(), prompt: z.string(), choices: z.array(z.string()) })),
    outbound_prompt: z.string().nullable(),
  }),
  answer: guidanceInterviewAnswerSchema.nullable(),
});

const rulesyncState = z.enum(['current', 'outdated', 'unlocked', 'unknown']);
export const rulesyncSourceUpdateSchema = z.object({
  source: z.string(),
  state: rulesyncState,
  requested_ref: z.string().nullable(),
  locked_ref: z.string().nullable(),
  latest_ref: z.string().nullable(),
});

export const rulesyncUpdateReportSchema = z.object({
  state: rulesyncState,
  executable_version: z.string().nullable(),
  reason: z.string().optional(),
  sources: z.array(rulesyncSourceUpdateSchema),
});

export type GuidanceOverview = z.infer<typeof guidanceOverviewReplySchema>;
export type GuidanceSourceUpdate = z.infer<typeof guidanceSourceUpdateSchema>;
export type GuidanceSourceReview = z.infer<typeof guidanceSourceReviewSchema>;
export type GuidanceBatchSource = z.infer<typeof guidanceBatchSourceSchema>;
export type GuidanceBatchReview = z.infer<typeof guidanceBatchReviewSchema>;
export type GuidanceRulePreview = z.infer<typeof guidanceRulePreviewSchema>;
export type GuidanceRecommendationReport = z.infer<typeof guidanceRecommendationReportSchema>;
export type GuidanceInterviewReview = z.infer<typeof guidanceInterviewReviewSchema>;
export type RulesyncUpdateReport = z.infer<typeof rulesyncUpdateReportSchema>;
