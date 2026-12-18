import * as z from 'zod/v3';

const strings = z.array(z.string());
const count = z.number().int().nonnegative();
const nullableString = z.string().nullable();

// The current TicketRow and ApiTicket producers and the first protocol-1 checkout rows all emit
// these fields. Later additions such as feedback_needed can be absent on an older full row.
const completeRowFields = {
  connection_id: z.string(),
  native_id: z.string(),
  qualified_id: z.string(),
  id: z.string(),
  slug: z.string(),
  title: z.string(),
  up_next: z.boolean(),
  tags: strings,
  blocked_by: strings,
  claim_count: count,
};

// A requested field is required only if both producers always serialize it. Several Rust
// Option fields serialize as null, while fields like group and details can be omitted.
const alwaysProjected = {
  ...completeRowFields,
  feedback_needed: z.boolean(),
  category: nullableString,
  priority: nullableString,
  status: nullableString,
  created_at: nullableString,
  updated_at: nullableString,
  completed_at: nullableString,
  verified_at: nullableString,
  closed_at: nullableString,
  close_reason: nullableString,
  duplicate_of: nullableString,
  claimed_by: nullableString,
  claim_lease_expires_at: nullableString,
  worker_label: nullableString,
  needs_review: z.boolean(),
  auto_context: z.array(z.object({ source: z.string(), key: z.string(), text: z.string() }).passthrough()),
};

const creator = z
  .object({
    role: z.enum(['human', 'ai', 'system']),
    id: z.string().optional(),
    on_behalf_of: z.literal('human').optional(),
  })
  .passthrough();
const claimStanding = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('provisional') }).passthrough(),
  z
    .object({
      kind: z.literal('lost'),
      worker: z.string(),
      holder: z.string(),
      holder_confirmed: z.boolean().optional(),
      detected_at: z.string(),
    })
    .passthrough(),
]);
const claimEvent = z
  .object({
    id: z.string(),
    kind: z.enum(['claim', 'renew', 'release']),
    worker: z.string(),
    at: z.string(),
    lease_expires_at: z.string().optional(),
    eta_at: z.string().optional(),
    worker_label: z.string().optional(),
    host: z.string().optional(),
    reason: z.enum(['lost_after_sync', 'unknown']).optional(),
    holder: z.string().optional(),
  })
  .passthrough();
const followUp = z
  .object({
    project_id: z.string(),
    connection_id: z.string(),
    native_id: z.string(),
  })
  .passthrough();
const orchestrationLink = z
  .object({
    target_id: z.string(),
    connection_id: z.string(),
    relation: z.enum(['planned', 'observed', 'created', 'validated']),
    native_id: z.string().optional(),
    operation_id: z.string().optional(),
  })
  .passthrough();
const reviewRequest = z
  .object({
    who: z.string(),
    kind: z.enum(['work', 'feedback', 'review', 'fyi']),
    by: z.string(),
    at: z.string(),
    requested_by: z.string().optional(),
  })
  .passthrough();

const rowFields = z
  .object({
    ...alwaysProjected,
    store: z.string(),
    pending_operation_ids: strings,
    details: z.string(),
    started_phase: z.string(),
    blocked_reason: nullableString,
    group: nullableString,
    milestone: z.string(),
    due_on: z.string(),
    created_by: creator,
    claim_eta_at: z.string(),
    claim_started_at: z.string(),
    started_phase_since: z.string(),
    started_phase_estimate_ms: count,
    claim_origin: z.enum(['local', 'remote']),
    claim_standing: claimStanding,
    legacy_number: z.string(),
    latest_confidence: count.max(100),
    // Non-compact provider rows use ApiTicket, which can expose these fields beside common rows.
    native_url: nullableString,
    concurrency_token: nullableString,
    follow_ups: z.array(followUp),
    orchestration_links: z.array(orchestrationLink),
    follow_up_link_error: z.string(),
    copied_from: nullableString,
    transfer_operation_id: nullableString,
    transferred_from: nullableString,
    moved_to_store: nullableString,
    moved_at: nullableString,
    claim_history: z.array(claimEvent),
    assignees: strings,
    review_requests: z.array(reviewRequest),
    schema: count,
    notes: z.array(
      z.object({ id: z.string(), kind: z.string(), text: z.string(), created_at: z.string().optional() }).passthrough(),
    ),
    attachments: z.array(
      z
        .object({
          id: z.string(),
          filename: z.string(),
          annotations: z.array(z.record(z.unknown())).optional(),
        })
        .passthrough(),
    ),
    warnings: strings,
  })
  .partial()
  .passthrough();

/** Older hosts may omit fields added after the stable complete-row contract. */
export const ticketRowReplySchema = rowFields.extend({
  ...completeRowFields,
  // Protocol-1 hosts predating feedback flags represent the default state by omitting the flag.
  feedback_needed: alwaysProjected.feedback_needed.default(false),
});

const sparseRowReplySchema = rowFields.extend({ slug: completeRowFields.slug });

export type ProjectedTicketRow = z.infer<typeof sparseRowReplySchema>;

/** The server treats an absent or commas-only fields list as an ordinary full row request. */
export function ticketRowResponseSchema(fields?: string) {
  const requested = new Set(
    fields
      ?.split(',')
      // Match Rust str::trim for the wire request, including U+0085.
      .map((name) => name.replace(/^\p{White_Space}+|(\P{White_Space})\p{White_Space}+$/gu, '$1'))
      .filter(Boolean),
  );
  if (!requested.size) return ticketRowReplySchema;

  const required = [...requested].filter((key) => Object.hasOwn(alwaysProjected, key));
  return sparseRowReplySchema.superRefine((row, context) => {
    for (const key of required) {
      if (row[key] === undefined)
        context.addIssue({ code: z.ZodIssueCode.custom, path: [key], message: 'Requested ticket field is missing.' });
    }
  });
}
