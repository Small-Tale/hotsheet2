import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

/**
 * HS2-DWH09K: the host's AI provider allowances (`GET /host-health/provider-usage`, HS2-81BSTR) and
 * how the Host Stats page reads them. The server keeps the snapshot; `provider_usage` change events
 * say it changed, so the client reads it once and then only on those events or a stream resync.
 */

export type UsageAvailability = 'available' | 'stale' | 'unavailable' | 'unsupported';

export interface AllowanceWindow {
  availability: UsageAvailability;
  percent_remaining: number | null;
  duration_minutes: number | null;
  resets_at_ms: number | null;
  observed_at_ms: number;
}

export interface AllowanceCredits {
  has_credits: boolean;
  unlimited: boolean;
  balance: { amount: string; observed_at_ms: number } | null;
  observed_at_ms: number;
}

export interface AllowanceBucket {
  windows: Record<string, AllowanceWindow>;
  credits: AllowanceCredits | null;
}

/**
 * HS2-6Q98HJ: what a reading covers. The server omits it for an account reading; `session` is the
 * newest bound provider session's windows (Claude Code's status line), never an account-wide reading.
 */
export type UsageScope = 'account' | 'session';

export interface ProviderAccountUsage {
  provider: string;
  account: string;
  availability: UsageAvailability;
  subscription: { buckets: Record<string, AllowanceBucket> };
  scope?: UsageScope;
}

export interface ProviderUsageSnapshot {
  host_id: string | null;
  as_of_ms: number;
  accounts: ProviderAccountUsage[];
}

const AVAILABILITY: readonly string[] = ['available', 'stale', 'unavailable', 'unsupported'];
const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const nullableNumber = (value: unknown) => value === null || (typeof value === 'number' && Number.isFinite(value));
const timestamp = (value: unknown) => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;

function isWindow(value: unknown): value is AllowanceWindow {
  return (
    isRecord(value) &&
    AVAILABILITY.includes(value.availability as string) &&
    nullableNumber(value.percent_remaining) &&
    nullableNumber(value.duration_minutes) &&
    nullableNumber(value.resets_at_ms) &&
    timestamp(value.observed_at_ms)
  );
}

function isCredits(value: unknown): value is AllowanceCredits | null {
  if (value === null || value === undefined) return true;
  if (!isRecord(value) || typeof value.has_credits !== 'boolean' || typeof value.unlimited !== 'boolean') return false;
  const balance = value.balance;
  return (
    (balance === null ||
      balance === undefined ||
      (isRecord(balance) && typeof balance.amount === 'string' && timestamp(balance.observed_at_ms))) &&
    timestamp(value.observed_at_ms)
  );
}

function isAccount(value: unknown): value is ProviderAccountUsage {
  if (!isRecord(value) || typeof value.provider !== 'string' || typeof value.account !== 'string') return false;
  if (!AVAILABILITY.includes(value.availability as string) || !isRecord(value.subscription)) return false;
  if (!(value.scope === undefined || value.scope === 'account' || value.scope === 'session')) return false;
  const buckets = value.subscription.buckets;
  return (
    isRecord(buckets) &&
    Object.values(buckets).every(
      (bucket) =>
        isRecord(bucket) &&
        isRecord(bucket.windows) &&
        Object.values(bucket.windows).every(isWindow) &&
        isCredits(bucket.credits),
    )
  );
}

/** `GET /host-health/provider-usage`: checks every field the readout reads. */
export const parseProviderUsageSnapshot: ResponseParser<ProviderUsageSnapshot> = (value) => {
  if (
    !isRecord(value) ||
    !(value.host_id === null || value.host_id === undefined || typeof value.host_id === 'string') ||
    !timestamp(value.as_of_ms) ||
    !Array.isArray(value.accounts) ||
    !value.accounts.every(isAccount)
  )
    throw new ServerResponseShapeError('provider usage');
  return value as unknown as ProviderUsageSnapshot;
};

/** Brand while there is room, warning under a quarter left, danger when exhausted (design v1). */
export type AllowanceTone = 'brand' | 'warning' | 'danger';

export interface AllowanceWindowView {
  key: string;
  /**
   * The bar's accessible name: "5h · resets 3:40 PM", "Weekly · limit until Thu", "5h · as of 1:05 PM",
   * or "Resets Dec 16".
   */
  label: string;
  /** HS2-Q41CVA: the window's name under its bar ("5h", "Weekly", "a-pro · 5h"); none for an unnamed window. */
  name?: string;
  /** HS2-Q41CVA: the reset clause under the bar's end, sentence style: "Resets Dec 16", "Limit until Thu". */
  when?: string;
  percent: number;
  /** The accessible and visible value: "62% left". */
  valueText: string;
  tone: AllowanceTone;
  stale: boolean;
}

export interface AllowanceProviderView {
  key: string;
  /** The provider, and the account when it is not the default one: "Codex", "Codex · work". */
  name: string;
  windows: AllowanceWindowView[];
  /** A reading without a percent: "Unavailable", "Not reported", or a credit balance. */
  detail?: string;
}

const PROVIDER_NAMES: Readonly<Record<string, string>> = {
  claude: 'Claude Code',
  'claude-code': 'Claude Code',
  codex: 'Codex',
  antigravity: 'Antigravity',
  gemini: 'Gemini CLI',
};

export function providerName(provider: string): string {
  return PROVIDER_NAMES[provider] ?? (provider ? provider.charAt(0).toUpperCase() + provider.slice(1) : 'AI provider');
}

/** Window periods a provider may name instead of giving a duration (Antigravity sends `weekly`). */
const PERIOD_NAMES: ReadonlyMap<string, string> = new Map([
  ['hourly', 'Hourly'],
  ['daily', 'Daily'],
  ['weekly', 'Weekly'],
  ['monthly', 'Monthly'],
]);

/** A window's length in words: 300 minutes is "5 hours", 10080 "Weekly". */
export function windowDuration(minutes: number | null): string | undefined {
  if (!minutes || minutes <= 0) return undefined;
  if (minutes === 7 * 24 * 60) return 'Weekly';
  if (minutes === 24 * 60) return 'Daily';
  // Compact, so a window's label and its reset fit the sidebar on one line (HS2-DWH09K).
  if (minutes % (24 * 60) === 0) return `${minutes / (24 * 60)}d`;
  if (minutes % 60 === 0) return `${minutes / 60}h`;
  return `${minutes}m`;
}

/**
 * HS2-BQCQ7V: the window id the server gives an Antigravity bucket that reports no window
 * (`antigravity_allowance` in `crates/hotsheet-aitools/src/provider_usage.rs`). It is a key, not a
 * name: such a window has no period to name, so its label names only what is known.
 */
export const UNNAMED_WINDOW = 'reported';

/**
 * HS2-3JR4KA: every provider's window label, built one way, so "Weekly" reads the same whether the
 * provider gave a duration (Codex, Claude Code) or only named the period (Antigravity's `weekly`).
 * Other provider ids, such as a bucket or an unknown window, keep their own spelling.
 *
 * HS2-BQCQ7V: a window without a duration or a name reads as its reset ("Resets Dec 16"), after its
 * bucket id when one is shown, and "Allowance" when nothing else is known. Only the app's own reset
 * clause is sentence-cased when it leads; provider ids never are.
 */
export function windowLabel(
  bucket: string | undefined,
  minutes: number | null,
  windowId: string,
  when: string | undefined,
): string {
  const name = windowName(bucket, minutes, windowId);
  if (name) return [name, when].filter(Boolean).join(' · ');
  return when ? sentenceStart(when) : 'Allowance';
}

/**
 * HS2-Q41CVA: the name shown under a window's bar: its bucket id when shown, then its duration or period
 * ("a-pro · 5h", "Weekly"); undefined for a window with neither (HS2-BQCQ7V).
 */
export function windowName(bucket: string | undefined, minutes: number | null, windowId: string): string | undefined {
  const name =
    windowDuration(minutes) ??
    PERIOD_NAMES.get(windowId.toLowerCase()) ??
    (windowId === UNNAMED_WINDOW ? undefined : windowId);
  return [bucket, name].filter(Boolean).join(' · ') || undefined;
}

/** The app's own clause, sentence style when it stands alone: "resets Dec 16" reads "Resets Dec 16". */
const sentenceStart = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** A clock time today, else the weekday within a week, else the date. */
export function allowanceTime(ms: number, now: number, locale?: string): string {
  const at = new Date(ms),
    today = new Date(now);
  if (at.toDateString() === today.toDateString())
    // A no-break space keeps a clock time and its day period together when the label wraps.
    return at.toLocaleTimeString(locale, { hour: 'numeric', minute: '2-digit' }).replace(/\s/gu, '\u00a0');
  if (Math.abs(ms - now) < 6 * 24 * 60 * 60 * 1000) return at.toLocaleDateString(locale, { weekday: 'short' });
  return at.toLocaleDateString(locale, { month: 'short', day: 'numeric' });
}

export function allowanceTone(percent: number): AllowanceTone {
  return percent <= 0 ? 'danger' : percent < 25 ? 'warning' : 'brand';
}

function windowView(
  bucketId: string,
  windowId: string,
  window: AllowanceWindow,
  showBucket: boolean,
  now: number,
  locale?: string,
): AllowanceWindowView | undefined {
  if (window.percent_remaining === null) return undefined;
  if (window.availability === 'unavailable' || window.availability === 'unsupported') return undefined;
  const percent = Math.max(0, Math.min(100, Math.round(window.percent_remaining)));
  const stale = window.availability === 'stale';
  const when = stale
    ? `as of ${allowanceTime(window.observed_at_ms, now, locale)}`
    : window.resets_at_ms === null
      ? undefined
      : `${percent === 0 ? 'limit until' : 'resets'} ${allowanceTime(window.resets_at_ms, now, locale)}`;
  const bucket = showBucket ? bucketId : undefined;
  const name = windowName(bucket, window.duration_minutes, windowId);
  return {
    key: `${bucketId}/${windowId}`,
    label: windowLabel(bucket, window.duration_minutes, windowId, when),
    ...(name ? { name } : {}),
    ...(when ? { when: sentenceStart(when) } : {}),
    percent,
    valueText: `${percent}% left`,
    tone: stale ? 'brand' : allowanceTone(percent),
    stale,
  };
}

const CREDIT_SUFFIXES = ['K', 'M', 'B', 'T'] as const;

/**
 * HS2-QFJDCA: a credit balance as an integer ("3785.3323310000" reads "3785"). An integer of more than 5
 * digits is scaled by the largest of K, M, B and T that leaves at least 1 in front ("123456" reads "123K",
 * "1234567" "1M"), and a value that rounds up to 1000 of one suffix reads as the next ("999999" reads
 * "1M"). A string that is not a decimal number is shown as the server sent it.
 */
export function creditAmount(amount: string): string {
  const trimmed = amount.trim();
  if (!/^[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?$/iu.test(trimmed)) return amount;
  const value = Number(trimmed);
  if (!Number.isFinite(value)) return amount;
  const sign = value < 0 ? '-' : '';
  const whole = Math.round(Math.abs(value));
  if (whole === 0) return '0';
  if (whole < 100_000) return `${sign}${whole}`;
  let unit = Math.min(CREDIT_SUFFIXES.length - 1, Math.floor(Math.log10(whole) / 3) - 1);
  let scaled = Math.round(whole / 1000 ** (unit + 1));
  if (scaled >= 1000 && unit < CREDIT_SUFFIXES.length - 1) {
    unit += 1;
    scaled = Math.round(whole / 1000 ** (unit + 1));
  }
  return `${sign}${scaled}${CREDIT_SUFFIXES[unit]}`;
}

function creditsDetail(credits: AllowanceCredits | null): string | undefined {
  if (!credits) return undefined;
  if (credits.unlimited) return 'Unlimited credits';
  if (credits.balance) return `${creditAmount(credits.balance.amount)} credits`;
  return credits.has_credits ? undefined : 'No credits';
}

/** HS2-6Q98HJ: the name of a session-scoped reading, which no verified binding ties to an account. */
export const SESSION_READING_NAME = 'latest session';

const accountName = (account: ProviderAccountUsage) =>
  account.scope === 'session'
    ? `${providerName(account.provider)} · ${SESSION_READING_NAME}`
    : account.account && account.account !== 'default'
      ? `${providerName(account.provider)} · ${account.account}`
      : providerName(account.provider);

/**
 * Every account of the snapshot as provider rows, each window shortest first. An account without a
 * window percent says why: unavailable, a credit balance, or "Not reported". An account whose provider
 * does not support usage reading has no row; the footer names it (HS2-1QZ8BK). A session-scoped reading
 * that no bound session has reported reads "Not reported", never zero (HS2-6Q98HJ).
 */
export function allowanceProviders(
  snapshot: ProviderUsageSnapshot,
  now: number,
  locale?: string,
): AllowanceProviderView[] {
  return snapshot.accounts
    .filter((account) => account.availability !== 'unsupported')
    .map((account) => {
      const name = accountName(account);
      // A registered alias can literally be "session". The passive latest-session row
      // must keep its own identity even beside that account (HS2-62M866).
      const key = JSON.stringify(
        account.scope === 'session'
          ? [account.provider, account.account, 'session']
          : [account.provider, account.account],
      );
      if (account.availability === 'unavailable')
        return { key, name, windows: [], detail: account.scope === 'session' ? 'Not reported' : 'Unavailable' };
      const buckets = Object.entries(account.subscription.buckets);
      const showBucket = buckets.length > 1;
      const windows = buckets
        .flatMap(([bucketId, bucket]) =>
          Object.entries(bucket.windows).map(([windowId, window]) => ({
            view: windowView(bucketId, windowId, window, showBucket, now, locale),
            minutes: window.duration_minutes ?? Number.MAX_SAFE_INTEGER,
          })),
        )
        .filter((entry): entry is { view: AllowanceWindowView; minutes: number } => entry.view !== undefined)
        .sort((a, b) => a.minutes - b.minutes)
        .map(({ view }) => view);
      const credits = buckets.map(([, bucket]) => creditsDetail(bucket.credits)).find(Boolean);
      return windows.length > 0
        ? { key, name, windows, ...(credits ? { detail: credits } : {}) }
        : { key, name, windows, detail: credits ?? 'Not reported' };
    });
}

/** HS2-1QZ8BK: the accounts whose provider does not support usage reading, by name, each once. */
export function unsupportedProviders(snapshot: ProviderUsageSnapshot): string[] {
  return [...new Set(snapshot.accounts.filter((account) => account.availability === 'unsupported').map(accountName))];
}

const NAME_LIST = new Intl.ListFormat('en', { style: 'long', type: 'conjunction' });

/** HS2-1QZ8BK: one footer for every unsupported provider, "Not supported: Claude Code and Opencode". */
export function unsupportedFooter(names: readonly string[] | undefined): string | undefined {
  return names && names.length > 0 ? `Not supported: ${NAME_LIST.format(names)}` : undefined;
}

/** The AI Allowances readout's rows and its unsupported providers, read at `now`. */
export function allowanceSummary(
  snapshot: ProviderUsageSnapshot,
  now: number,
  locale?: string,
): { providers: AllowanceProviderView[]; unsupported: string[] } {
  return { providers: allowanceProviders(snapshot, now, locale), unsupported: unsupportedProviders(snapshot) };
}
