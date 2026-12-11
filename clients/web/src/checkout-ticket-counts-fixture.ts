import type { CheckoutTicketCounts } from './checkout-ticket-counts-schema';

/** Stable counted-page values shared by tests that exercise the real Api decoder. */
export function checkoutTicketCountsFixture(overrides: Partial<CheckoutTicketCounts> = {}): CheckoutTicketCounts {
  return {
    total: 0,
    queued: 0,
    backlog: 0,
    archive: 0,
    open: 0,
    up_next: 0,
    active: 0,
    started: 0,
    completed_today: 0,
    ...overrides,
  };
}
