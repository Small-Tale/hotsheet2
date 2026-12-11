import * as z from 'zod/v3';

const count = z.number().int().nonnegative();

export const sourceCompletionSchema = z.object({
  // instance:<store instance id>, store:<legacy id>, or connection:<provider id>.
  source: z.string(),
  started: count,
  completed_today: count,
  completion_trend: z.array(count),
});

/** Counted checkout replies. Older hosts may omit the optional totals and source breakdown. */
export const checkoutTicketCountsSchema = z.object({
  total: count,
  queued: count,
  backlog: count,
  archive: count,
  trash: count.optional(),
  open: count,
  up_next: count,
  active: count,
  /** Claims on other hosts, omitted by older servers (HS2-J5HH6J). */
  remote_active: count.optional(),
  started: count,
  verified: count.optional(),
  completed_today: count,
  completion_trend: z.array(count).optional(),
  /** Stable per-source completion shares, omitted by older servers (HS2-AP1ZCS). */
  sources: z.array(sourceCompletionSchema).optional(),
});

export type CheckoutTicketCounts = z.infer<typeof checkoutTicketCountsSchema>;
export type SourceCompletion = z.infer<typeof sourceCompletionSchema>;
