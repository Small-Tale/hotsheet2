import * as z from 'zod/v3';

export const ticketSourceSchema = z.object({
  connection_id: z.string(),
  provider: z.string(),
  locator: z.string(),
});

const stringMap = z.record(z.string(), z.string());
const checkoutFields = {
  id: z.string(),
  root: z.string(),
  alias: z.string(),
  repository: z.optional(z.string()),
  stores: z.array(z.string()),
  store_instance_ids: z.optional(stringMap),
  /** Current Git source id to former path for a reviewed, unverified legacy recovery. */
  unverified_store_sources: z.optional(stringMap),
  source_colors: z.optional(stringMap),
  default_source: z.optional(z.string()),
  default_source_cleared: z.optional(z.boolean()),
  permission_vault_registered: z.optional(z.boolean()),
  sources: z.array(ticketSourceSchema),
};

/** The current Checkout wire contract, including the required source list. */
export const checkoutSchema = z.object(checkoutFields);

/** List and get preserve older replies that omit the source list (HS2-D3SXNB). */
export const checkoutReplySchema = z.object({ ...checkoutFields, sources: z.optional(checkoutFields.sources) });

export type CheckoutSource = z.infer<typeof ticketSourceSchema>;
export type Checkout = z.infer<typeof checkoutReplySchema>;
export type CurrentCheckout = z.infer<typeof checkoutSchema>;

/** Validate declared fields while letting the caller retain the original wire object and its extra fields. */
export function isCheckoutReply(value: unknown): value is Checkout {
  return checkoutReplySchema.safeParse(value).success;
}
