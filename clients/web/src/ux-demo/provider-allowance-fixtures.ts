import {
  type AllowanceWindow,
  type ProviderAccountUsage,
  type ProviderUsageSnapshot,
  UNNAMED_WINDOW,
} from '../provider-allowances';

/**
 * HS2-DWH09K: synthetic provider allowance snapshots for the demo and tests, in the server's shape.
 * Times are relative to `now` so labels read the same on any day.
 */
const HOUR = 60 * 60 * 1000;

const window = (
  now: number,
  percent: number | null,
  minutes: number | null,
  resetsInHours: number | null,
  availability: AllowanceWindow['availability'] = 'available',
  observedHoursAgo = 0,
): AllowanceWindow => ({
  availability,
  percent_remaining: percent,
  duration_minutes: minutes,
  resets_at_ms: resetsInHours === null ? null : now + resetsInHours * HOUR,
  observed_at_ms: now - observedHoursAgo * HOUR,
});

const account = (
  provider: string,
  accountName: string,
  windows: Record<string, AllowanceWindow>,
  availability: ProviderAccountUsage['availability'] = 'available',
  credits: ProviderAccountUsage['subscription']['buckets'][string]['credits'] = null,
): ProviderAccountUsage => ({
  provider,
  account: accountName,
  availability,
  subscription: { buckets: Object.keys(windows).length || credits ? { [provider]: { windows, credits } } : {} },
});

/**
 * Claude Code and Codex with 5-hour and weekly windows, one under 25% and one exhausted, and
 * Antigravity's credits (a fractional balance that reads as an integer, HS2-QFJDCA) with a window it
 * names `weekly` without a duration (HS2-3JR4KA), and
 * Opencode, which does not support usage reading (HS2-1QZ8BK).
 */
export function normalAllowances(now: number): ProviderUsageSnapshot {
  return {
    host_id: 'demo-host',
    as_of_ms: now,
    accounts: [
      account('claude', 'default', {
        primary: window(now, 62, 300, 2),
        secondary: window(now, 88, 10_080, 72),
      }),
      account('codex', 'default', {
        primary: window(now, 18, 300, 3),
        secondary: window(now, 0, 10_080, 48),
      }),
      account('antigravity', 'default', { weekly: window(now, 100, null, 8 * 24) }, 'available', {
        has_credits: true,
        unlimited: false,
        balance: { amount: '3785.3323310000', observed_at_ms: now },
        observed_at_ms: now,
      }),
      account('opencode', 'default', {}, 'unsupported'),
    ],
  };
}

/**
 * Two accounts of one provider (full and stale), an unavailable one, one that reports nothing, an
 * Antigravity bucket that reports no window (the server's `reported` key, HS2-BQCQ7V), and two
 * providers that do not support usage reading (HS2-1QZ8BK's footer).
 */
export function edgeAllowances(now: number): ProviderUsageSnapshot {
  return {
    host_id: 'demo-host',
    as_of_ms: now,
    accounts: [
      account('claude', 'work', { primary: window(now, 100, 300, 4) }),
      account('claude', 'personal', { primary: window(now, 41, 300, 1, 'stale', 1) }),
      account('codex', 'default', {}, 'unavailable'),
      account('gemini', 'default', {}),
      account('antigravity', 'default', { [UNNAMED_WINDOW]: window(now, 30, null, 8 * 24) }),
      account('claude', 'default', {}, 'unsupported'),
      account('opencode', 'default', {}, 'unsupported'),
    ],
  };
}

/**
 * HS2-6Q98HJ: Claude Code's session-scoped reading in the server's shape: the newest bound session's
 * status-line windows (bucket `claude_code`, windows `five_hour` of 300 minutes and `seven_day` of 10080
 * minutes, as `crates/hotsheet-ai-drive/src/claude_status_line.rs` builds them), beside Codex's account
 * reading. With `reported` false, no bound session has reported, so the reading is unavailable.
 */
export function sessionAllowances(now: number, reported = true): ProviderUsageSnapshot {
  const claude: ProviderAccountUsage = {
    provider: 'claude',
    account: 'session',
    availability: reported ? 'available' : 'unavailable',
    subscription: {
      buckets: reported
        ? {
            claude_code: {
              windows: { five_hour: window(now, 73, 300, 2), seven_day: window(now, 21, 10_080, 96) },
              credits: null,
            },
          }
        : {},
    },
    scope: 'session',
  };
  return {
    host_id: 'demo-host',
    as_of_ms: now,
    accounts: [
      claude,
      account('codex', 'default', {
        primary: window(now, 54, 300, 3),
        secondary: window(now, 80, 10_080, 48),
      }),
    ],
  };
}

/** HS2-62M866: independent named native profiles, a passive session, and an unavailable binding. */
export function namedProfileAllowances(now: number): ProviderUsageSnapshot {
  const snapshot = sessionAllowances(now);
  return {
    ...snapshot,
    accounts: [
      ...snapshot.accounts.slice(0, 1),
      {
        provider: 'claude',
        account: 'session',
        availability: 'available',
        subscription: { buckets: { claude_code: { windows: { five_hour: window(now, 56, 300, 4) }, credits: null } } },
      },
      ...snapshot.accounts.slice(1),
      account('codex', 'personal', {}, 'unavailable'),
      account('codex', 'work', { primary: window(now, 34, 300, 2) }),
    ],
  };
}
