import { describe, expect, it } from 'vitest';

import {
  allowanceProviders,
  allowanceSummary,
  allowanceTime,
  allowanceTone,
  creditAmount,
  parseProviderUsageSnapshot,
  providerName,
  UNNAMED_WINDOW,
  unsupportedFooter,
  unsupportedProviders,
  windowDuration,
  windowLabel,
  windowName,
} from './provider-allowances';
import { defined } from './test-defined';
import { edgeAllowances, normalAllowances, sessionAllowances } from './ux-demo/provider-allowance-fixtures';

// A fixed local noon, so same-day reset times and weekdays are stable.
const NOW = new Date(2026, 11, 8, 12, 0, 0).getTime();
const HOUR = 60 * 60 * 1000;

describe('provider allowances (HS2-DWH09K)', () => {
  it('parses the server snapshot and rejects malformed shapes', () => {
    const snapshot = normalAllowances(NOW);
    expect(parseProviderUsageSnapshot(JSON.parse(JSON.stringify(snapshot)))).toEqual(snapshot);
    expect(parseProviderUsageSnapshot({ host_id: null, as_of_ms: 1, accounts: [] })).toEqual({
      host_id: null,
      as_of_ms: 1,
      accounts: [],
    });
    const bad = (mutate: (value: Record<string, unknown>) => void) => {
      const value = JSON.parse(JSON.stringify(snapshot)) as Record<string, unknown>;
      mutate(value);
      return () => parseProviderUsageSnapshot(value);
    };
    const first = (value: Record<string, unknown>) => (value.accounts as Record<string, unknown>[])[0];
    const firstWindow = (value: Record<string, unknown>) =>
      defined(
        (
          defined(first(value)).subscription as {
            buckets: Record<string, { windows: Record<string, Record<string, unknown>> }>;
          }
        ).buckets.claude,
      ).windows.primary;
    for (const broken of [
      bad((value) => (value.accounts = {})),
      bad((value) => (value.as_of_ms = -1)),
      bad((value) => (value.host_id = 3)),
      bad((value) => (defined(first(value)).availability = 'gone')),
      bad((value) => (defined(first(value)).provider = 1)),
      bad((value) => (defined(firstWindow(value)).percent_remaining = '62')),
      bad((value) => (defined(firstWindow(value)).observed_at_ms = 1.5)),
      bad(
        (value) =>
          (defined((value.accounts as Record<string, unknown>[])[2]).subscription = {
            buckets: { x: { windows: {}, credits: { has_credits: 'yes' } } },
          }),
      ),
    ])
      expect(broken).toThrow();
    expect(() => parseProviderUsageSnapshot(null)).toThrow();
  });

  it('names windows, providers, times and tones', () => {
    expect([300, 10_080, 1_440, 2_880, 60, 90, 0, null].map(windowDuration)).toEqual([
      '5h',
      'Weekly',
      'Daily',
      '2d',
      '1h',
      '90m',
      undefined,
      undefined,
    ]);
    expect(['claude', 'codex', 'antigravity', 'gemini', 'grok', ''].map(providerName)).toEqual([
      'Claude Code',
      'Codex',
      'Antigravity',
      'Gemini CLI',
      'Grok',
      'AI provider',
    ]);
    expect(allowanceTime(NOW + 2 * HOUR, NOW, 'en-US')).toBe('2:00\u00a0PM');
    expect(allowanceTime(NOW + 48 * HOUR, NOW, 'en-US')).toBe('Thu');
    expect(allowanceTime(NOW + 10 * 24 * HOUR, NOW, 'en-US')).toBe('Dec 18');
    expect([100, 25, 24, 1, 0].map(allowanceTone)).toEqual(['brand', 'brand', 'warning', 'warning', 'danger']);
  });

  it('reads every window shortest first, with resets, limits, and credits', () => {
    expect(allowanceProviders(normalAllowances(NOW), NOW, 'en-US')).toEqual([
      {
        key: '["claude","default"]',
        name: 'Claude Code',
        windows: [
          {
            key: 'claude/primary',
            label: '5h · resets 2:00\u00a0PM',
            name: '5h',
            when: 'Resets 2:00\u00a0PM',
            percent: 62,
            valueText: '62% left',
            tone: 'brand',
            stale: false,
          },
          {
            key: 'claude/secondary',
            label: 'Weekly · resets Fri',
            name: 'Weekly',
            when: 'Resets Fri',
            percent: 88,
            valueText: '88% left',
            tone: 'brand',
            stale: false,
          },
        ],
      },
      {
        key: '["codex","default"]',
        name: 'Codex',
        windows: [
          {
            key: 'codex/primary',
            label: '5h · resets 3:00\u00a0PM',
            name: '5h',
            when: 'Resets 3:00\u00a0PM',
            percent: 18,
            valueText: '18% left',
            tone: 'warning',
            stale: false,
          },
          {
            key: 'codex/secondary',
            label: 'Weekly · limit until Thu',
            name: 'Weekly',
            when: 'Limit until Thu',
            percent: 0,
            valueText: '0% left',
            tone: 'danger',
            stale: false,
          },
        ],
      },
      {
        key: '["antigravity","default"]',
        name: 'Antigravity',
        windows: [
          {
            key: 'antigravity/weekly',
            label: 'Weekly · resets Dec 16',
            name: 'Weekly',
            when: 'Resets Dec 16',
            percent: 100,
            valueText: '100% left',
            tone: 'brand',
            stale: false,
          },
        ],
        detail: '3785 credits',
      },
    ]);
  });

  it('capitalizes "Weekly" the same for every provider (HS2-3JR4KA)', () => {
    // Every provider's weekly window, whether it gave a duration or only named the period.
    const weekly = (provider: string, minutes: number | null, windowId: string) => ({
      provider,
      account: 'default',
      availability: 'available' as const,
      subscription: {
        buckets: {
          [provider]: {
            windows: {
              [windowId]: {
                availability: 'available' as const,
                percent_remaining: 50,
                duration_minutes: minutes,
                resets_at_ms: NOW + 48 * HOUR,
                observed_at_ms: NOW,
              },
            },
            credits: null,
          },
        },
      },
    });
    const rows = allowanceProviders(
      {
        host_id: null,
        as_of_ms: NOW,
        accounts: [
          weekly('claude', 10_080, 'secondary'),
          weekly('codex', 10_080, 'secondary'),
          weekly('antigravity', null, 'weekly'),
          weekly('gemini', null, 'WEEKLY'),
          weekly('grok', null, 'Weekly'),
        ],
      },
      NOW,
      'en-US',
    );
    expect(rows.map((row) => [row.name, row.windows.map((window) => window.label)])).toEqual([
      ['Claude Code', ['Weekly · resets Thu']],
      ['Codex', ['Weekly · resets Thu']],
      ['Antigravity', ['Weekly · resets Thu']],
      ['Gemini CLI', ['Weekly · resets Thu']],
      ['Grok', ['Weekly · resets Thu']],
    ]);
    // The other named periods read like their durations; other provider ids keep their spelling.
    expect(
      [
        [undefined, null, 'daily', undefined],
        [undefined, 1_440, 'x', undefined],
        [undefined, null, 'hourly', 'resets 2:00 PM'],
        [undefined, null, 'monthly', undefined],
        ['a-weekly', null, 'weekly', undefined],
        [undefined, null, 'reported', undefined],
        [undefined, null, 'constructor', undefined],
      ].map(([bucket, minutes, windowId, when]) =>
        windowLabel(
          bucket as string | undefined,
          minutes as number | null,
          windowId as string,
          when as string | undefined,
        ),
      ),
    ).toEqual([
      'Daily',
      'Daily',
      'Hourly · resets 2:00 PM',
      'Monthly',
      'a-weekly · Weekly',
      'Allowance',
      'constructor',
    ]);
  });

  it("names Antigravity's unnamed window by its reset, never by the server's `reported` key (HS2-BQCQ7V)", () => {
    // The server stores a bucket that reports no window under `reported`; that key is not a name.
    expect(UNNAMED_WINDOW).toBe('reported');
    expect(
      [
        [undefined, null, UNNAMED_WINDOW, 'resets Dec 16'],
        [undefined, null, UNNAMED_WINDOW, 'limit until Thu'],
        [undefined, null, UNNAMED_WINDOW, 'as of 1:05 PM'],
        [undefined, null, UNNAMED_WINDOW, undefined],
        // A shown bucket id leads and keeps its spelling; the reset clause follows as it does elsewhere.
        ['a-pro', null, UNNAMED_WINDOW, 'resets Dec 16'],
        ['A-Pro', null, UNNAMED_WINDOW, undefined],
        // A duration still names the window; other ids, in any case, are provider data.
        [undefined, 10_080, UNNAMED_WINDOW, 'resets Dec 16'],
        [undefined, null, 'Reported', 'resets Dec 16'],
        [undefined, null, 'reported-pro', undefined],
      ].map(([bucket, minutes, windowId, when]) =>
        windowLabel(
          bucket as string | undefined,
          minutes as number | null,
          windowId as string,
          when as string | undefined,
        ),
      ),
    ).toEqual([
      'Resets Dec 16',
      'Limit until Thu',
      'As of 1:05 PM',
      'Allowance',
      'a-pro · resets Dec 16',
      'A-Pro',
      'Weekly · resets Dec 16',
      'Reported · resets Dec 16',
      'reported-pro',
    ]);
    // Through the snapshot: one bucket hides its id, so the bar reads only its reset.
    const [row] = allowanceProviders(
      {
        host_id: null,
        as_of_ms: NOW,
        accounts: edgeAllowances(NOW).accounts.filter((account) => account.provider === 'antigravity'),
      },
      NOW,
      'en-US',
    );
    expect(row).toMatchObject({ name: 'Antigravity', windows: [{ key: 'antigravity/reported', percent: 30 }] });
    expect(row?.windows.map((window) => window.label)).toEqual(['Resets Dec 16']);
  });

  it('shows a credit balance as an integer, scaled with K, M, B and T past 5 digits (HS2-QFJDCA)', () => {
    const cases: [string, string][] = [
      ['3785.3323310000', '3785'],
      ['12.40', '12'],
      ['12.5', '13'],
      ['0', '0'],
      ['0.4', '0'],
      ['-0.4', '0'],
      ['99999', '99999'],
      ['99999.4', '99999'],
      // The integer, not the string, decides: rounding up to 6 digits scales.
      ['99999.6', '100K'],
      ['100000', '100K'],
      ['123456', '123K'],
      ['123456.789', '123K'],
      ['999499', '999K'],
      // A rounded 1000 of one suffix reads as the next.
      ['999999', '1M'],
      ['1234567', '1M'],
      ['987654321', '988M'],
      ['1234567890', '1B'],
      ['1234567890123', '1T'],
      ['999999999999999', '1000T'],
      ['1234567890123456', '1235T'],
      ['-3785.6', '-3786'],
      ['-123456', '-123K'],
      ['+42', '42'],
      [' 42 ', '42'],
      ['.5', '1'],
      ['1e6', '1M'],
      ['', ''],
      ['n/a', 'n/a'],
      ['12 USD', '12 USD'],
      ['Infinity', 'Infinity'],
      ['1e400', '1e400'],
    ];
    for (const [amount, text] of cases) expect([amount, creditAmount(amount)]).toEqual([amount, text]);
    const snapshot = normalAllowances(NOW);
    defined(defined(snapshot.accounts[2]).subscription.buckets.antigravity).credits!.balance!.amount = '123456.5';
    expect(allowanceProviders(snapshot, NOW, 'en-US')[2]?.detail).toBe('123K credits');
  });

  it('splits each window into a name and a sentence-style reset for the row under its bar (HS2-Q41CVA)', () => {
    const rows = [
      ...allowanceProviders(normalAllowances(NOW), NOW, 'en-US'),
      ...allowanceProviders(edgeAllowances(NOW), NOW, 'en-US'),
    ];
    expect(rows.flatMap((row) => row.windows.map((window) => [window.key, window.name, window.when]))).toEqual([
      ['claude/primary', '5h', 'Resets 2:00\u00a0PM'],
      ['claude/secondary', 'Weekly', 'Resets Fri'],
      ['codex/primary', '5h', 'Resets 3:00\u00a0PM'],
      ['codex/secondary', 'Weekly', 'Limit until Thu'],
      ['antigravity/weekly', 'Weekly', 'Resets Dec 16'],
      ['claude/primary', '5h', 'Resets 4:00\u00a0PM'],
      ['claude/primary', '5h', 'As of 11:00\u00a0AM'],
      // An unnamed window shows only its reset (HS2-BQCQ7V).
      ['antigravity/reported', undefined, 'Resets Dec 16'],
    ]);
    // Several buckets: the bucket id leads the name in its own spelling; no reset leaves `when` unset.
    const at = { observed_at_ms: NOW };
    const window = (percent: number, minutes: number | null, resets: number | null) => ({
      availability: 'available' as const,
      percent_remaining: percent,
      duration_minutes: minutes,
      resets_at_ms: resets,
      ...at,
    });
    const [view] = allowanceProviders(
      {
        host_id: null,
        as_of_ms: NOW,
        accounts: [
          {
            provider: 'antigravity',
            account: 'default',
            availability: 'available',
            subscription: {
              buckets: {
                'a-pro': { windows: { [UNNAMED_WINDOW]: window(40, null, null) }, credits: null },
                'b-flash': { windows: { primary: window(70, 300, NOW + HOUR) }, credits: null },
              },
            },
          },
        ],
      },
      NOW,
      'en-US',
    );
    expect(view?.windows.map((window) => [window.label, window.name, window.when])).toEqual([
      ['b-flash · 5h · resets 1:00\u00a0PM', 'b-flash · 5h', 'Resets 1:00\u00a0PM'],
      ['a-pro', 'a-pro', undefined],
    ]);
    expect(windowName(undefined, null, UNNAMED_WINDOW)).toBeUndefined();
    expect(windowName(undefined, null, 'WEEKLY')).toBe('Weekly');
  });

  it('keeps accounts apart and says why a reading has no percent', () => {
    const rows = allowanceProviders(edgeAllowances(NOW), NOW, 'en-US');
    expect(rows.map((row) => [row.name, row.detail, row.windows.map((window) => window.label)])).toEqual([
      ['Claude Code · work', undefined, ['5h · resets 4:00\u00a0PM']],
      ['Claude Code · personal', undefined, ['5h · as of 11:00\u00a0AM']],
      ['Codex', 'Unavailable', []],
      ['Gemini CLI', 'Not reported', []],
      ['Antigravity', undefined, ['Resets Dec 16']],
    ]);
    expect(rows[0]?.windows[0]).toMatchObject({ percent: 100, tone: 'brand' });
    // A stale reading keeps its bar; only the label says when it was read.
    expect(rows[1]?.windows[0]).toMatchObject({ percent: 41, tone: 'brand', stale: true });
  });

  it('names unsupported providers once, in one footer, instead of a row each (HS2-1QZ8BK)', () => {
    const edge = edgeAllowances(NOW);
    expect(allowanceProviders(edge, NOW, 'en-US').map((row) => row.name)).not.toContain('Opencode');
    expect(allowanceProviders(edge, NOW, 'en-US').some((row) => row.detail === 'Not supported')).toBe(false);
    expect(unsupportedProviders(edge)).toEqual(['Claude Code', 'Opencode']);
    expect(unsupportedProviders(normalAllowances(NOW))).toEqual(['Opencode']);
    expect(allowanceSummary(edge, NOW, 'en-US')).toEqual({
      providers: allowanceProviders(edge, NOW, 'en-US'),
      unsupported: ['Claude Code', 'Opencode'],
    });
    // An account per provider, a named account, and a repeated provider.
    const unsupported = (provider: string, account = 'default') => ({
      provider,
      account,
      availability: 'unsupported' as const,
      subscription: { buckets: {} },
    });
    expect(
      unsupportedProviders({
        host_id: null,
        as_of_ms: NOW,
        accounts: [
          unsupported('opencode'),
          unsupported('claude'),
          unsupported('opencode'),
          unsupported('grok', 'work'),
        ],
      }),
    ).toEqual(['Opencode', 'Claude Code', 'Grok · work']);
    expect(unsupportedProviders({ host_id: null, as_of_ms: NOW, accounts: [] })).toEqual([]);
    // Natural joining for one, two, and three or more; no footer for none.
    expect(unsupportedFooter(['Opencode'])).toBe('Not supported: Opencode');
    expect(unsupportedFooter(['Claude Code', 'Opencode'])).toBe('Not supported: Claude Code and Opencode');
    expect(unsupportedFooter(['Claude Code', 'Opencode', 'Grok'])).toBe(
      'Not supported: Claude Code, Opencode, and Grok',
    );
    expect(unsupportedFooter([])).toBeUndefined();
    expect(unsupportedFooter(undefined)).toBeUndefined();
  });

  it('handles unsupported accounts, null and unavailable windows, several buckets, and credit states', () => {
    const at = { observed_at_ms: NOW };
    const rows = allowanceProviders(
      {
        host_id: null,
        as_of_ms: NOW,
        accounts: [
          { provider: 'codex', account: 'default', availability: 'unsupported', subscription: { buckets: {} } },
          {
            provider: 'codex',
            account: 'team',
            availability: 'available',
            subscription: {
              buckets: {
                codex: {
                  windows: {
                    a: {
                      availability: 'available',
                      percent_remaining: 12.6,
                      duration_minutes: null,
                      resets_at_ms: null,
                      ...at,
                    },
                    b: {
                      availability: 'available',
                      percent_remaining: null,
                      duration_minutes: 300,
                      resets_at_ms: null,
                      ...at,
                    },
                    c: {
                      availability: 'unsupported',
                      percent_remaining: 5,
                      duration_minutes: 300,
                      resets_at_ms: null,
                      ...at,
                    },
                  },
                  credits: { has_credits: true, unlimited: true, balance: null, ...at },
                },
                codex_other: {
                  windows: {
                    d: {
                      availability: 'available',
                      percent_remaining: 140,
                      duration_minutes: 300,
                      resets_at_ms: null,
                      ...at,
                    },
                  },
                  credits: null,
                },
              },
            },
          },
          {
            provider: 'x',
            account: 'default',
            availability: 'available',
            subscription: {
              buckets: { x: { windows: {}, credits: { has_credits: false, unlimited: false, balance: null, ...at } } },
            },
          },
          {
            provider: 'y',
            account: 'default',
            availability: 'available',
            subscription: {
              buckets: { y: { windows: {}, credits: { has_credits: true, unlimited: false, balance: null, ...at } } },
            },
          },
        ],
      },
      NOW,
      'en-US',
    );
    expect(
      rows.map((row) => [row.name, row.detail, row.windows.map((window) => [window.label, window.percent])]),
    ).toEqual([
      [
        'Codex · team',
        'Unlimited credits',
        [
          ['codex_other · 5h', 100],
          ['codex · a', 13],
        ],
      ],
      ['X', 'No credits', []],
      ['Y', 'Not reported', []],
    ]);
  });
});

describe('Claude Code session allowances on Host Stats (HS2-6Q98HJ)', () => {
  it('parses the session scope and rejects an unknown one', () => {
    const snapshot = sessionAllowances(NOW);
    expect(parseProviderUsageSnapshot(JSON.parse(JSON.stringify(snapshot)))).toEqual(snapshot);
    const scoped = JSON.parse(JSON.stringify(snapshot)) as { accounts: Record<string, unknown>[] };
    defined(scoped.accounts[0]).scope = 'account';
    expect(parseProviderUsageSnapshot(scoped).accounts[0]?.scope).toBe('account');
    defined(scoped.accounts[0]).scope = 'everyone';
    expect(() => parseProviderUsageSnapshot(scoped)).toThrow();
  });

  it('names the newest session reading apart from any account and reads its windows with resets', () => {
    const rows = allowanceProviders(sessionAllowances(NOW), NOW, 'en-US');
    expect(rows.map((row) => [row.key, row.name, row.detail])).toEqual([
      ['["claude","session","session"]', 'Claude Code · latest session', undefined],
      ['["codex","default"]', 'Codex', undefined],
    ]);
    expect(rows[0]?.windows.map((window) => [window.key, window.name, window.when, window.valueText])).toEqual([
      ['claude_code/five_hour', '5h', 'Resets 2:00 PM', '73% left'],
      ['claude_code/seven_day', 'Weekly', 'Resets Sat', '21% left'],
    ]);
    expect(rows[0]?.windows[1]?.tone).toBe('warning');
    expect(unsupportedProviders(sessionAllowances(NOW))).toEqual([]);
  });

  it('HS2-62M866 distinguishes a literal session alias from the passive latest-session row', () => {
    const snapshot = sessionAllowances(NOW);
    const named = { ...defined(snapshot.accounts[0]), account: 'session', scope: 'account' as const };
    const rows = allowanceProviders({ ...snapshot, accounts: [defined(snapshot.accounts[0]), named] }, NOW);
    expect(rows.map((row) => [row.key, row.name])).toEqual([
      ['["claude","session","session"]', 'Claude Code · latest session'],
      ['["claude","session"]', 'Claude Code · session'],
    ]);
  });

  it('reads "Not reported" while no bound session has reported, never zero or unavailable', () => {
    const [claude] = allowanceProviders(sessionAllowances(NOW, false), NOW, 'en-US');
    expect(claude).toEqual({
      key: '["claude","session","session"]',
      name: 'Claude Code · latest session',
      windows: [],
      detail: 'Not reported',
    });
    // An unavailable account reading still says so.
    const codex = { ...defined(sessionAllowances(NOW).accounts[1]), availability: 'unavailable' as const };
    expect(allowanceProviders({ host_id: null, as_of_ms: NOW, accounts: [codex] }, NOW)[0]?.detail).toBe('Unavailable');
  });
});
