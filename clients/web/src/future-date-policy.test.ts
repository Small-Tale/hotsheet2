import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-Q8GEG2 policy: a browser test that drives a real server's schedules writes no literal date
 * the real clock will reach soon. The server's preview and validation read the real clock, which a
 * browser clock cannot move, so such a literal turns red on the day it passes (HS2-S0MX91). Build
 * the dates from `tests/future-dates.ts` instead. A past literal stays past and a far-future one
 * (2099) stays ahead, so only dates from today through the next ten years are refused.
 */
const WEB = resolve(__dirname, '..');
/** Top-level `test(…)` blocks, each up to the next one. */
const TEST_START = /^test(?:\.\w+)?\(/gmu;
/** A block drives a real server's schedule when it starts one and names a schedule surface. */
const REAL_SERVER = /\brealTicketServer\(/u;
const SCHEDULE = /recurrence|command-schedules|Schedule Command|Manage Schedule|Next Run|Ends On|Triggers…/u;
const ISO_DATE = /\b(20\d\d)-(\d\d)-(\d\d)\b/gu;
const MONTHS = 'Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec';
const LABEL_DATE = new RegExp(String.raw`\b(${MONTHS}) (\d{1,2}), (20\d\d)\b`, 'gu');
/** The schedule fields' fixed example copy, which a test asserts verbatim; it is not a run date. */
const EXAMPLE_COPY = [
  'Dates or ranges, separated by commas: 2027-01-05, 2027-02-01 - 2027-02-14.',
  'Optional dates or ranges: 2027-01-05, 2027-02-01 - 2027-02-14.',
];
const WINDOW_YEARS = 10;

function specFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return specFiles(path);
    return entry.name.endsWith('.spec.ts') ? [relative(WEB, path).split('\\').join('/')] : [];
  });
}

function testBlocks(source: string): string[] {
  const starts = [...source.matchAll(TEST_START)].map((match) => match.index);
  return starts.map((start, index) => source.slice(start, starts[index + 1] ?? source.length));
}

/** Literal dates in `text` that fall from `now`'s day through the next ten years. */
function nearFutureDates(text: string, now: Date): string[] {
  const today = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate()),
    horizon = Date.UTC(now.getUTCFullYear() + WINDOW_YEARS, now.getUTCMonth(), now.getUTCDate()),
    near = (at: number) => at >= today && at < horizon;
  const iso = [...text.matchAll(ISO_DATE)]
    .filter(([, year, month, day]) => near(Date.UTC(Number(year), Number(month) - 1, Number(day))))
    .map(([literal]) => literal);
  const labels = [...text.matchAll(LABEL_DATE)]
    .filter(([, month, day, year]) => near(Date.UTC(Number(year), MONTHS.split('|').indexOf(month!), Number(day))))
    .map(([literal]) => literal);
  return [...new Set([...iso, ...labels])];
}

function withoutExampleCopy(block: string): string {
  return EXAMPLE_COPY.reduce((text, copy) => text.split(copy).join(''), block);
}

describe('HS2-Q8GEG2 near-future literal dates in real-server schedule specs', () => {
  it('finds a near-future date and ignores past and far-future ones', () => {
    const now = new Date(Date.UTC(2027, 0, 1));
    expect(nearFutureDates("fill('2027-01-04'); fill('2026-12-25'); fill('2099-06-30')", now)).toEqual(['2027-01-04']);
    expect(nearFutureDates('/^Next Run: Mon, Mar 1, 2027/ and Fri, Dec 4, 2026', now)).toEqual(['Mar 1, 2027']);
    expect(nearFutureDates('2036-12-31 2037-01-01', now)).toEqual(['2036-12-31']);
  });

  it('writes no literal date ahead of the real clock in a real-server schedule test', () => {
    const now = new Date();
    const found = specFiles(join(WEB, 'tests')).flatMap((file) =>
      testBlocks(readFileSync(join(WEB, file), 'utf8'))
        .filter((block) => REAL_SERVER.test(block) && SCHEDULE.test(block))
        .flatMap((block) => {
          const title = /^test(?:\.\w+)?\(\s*['`"]([^'`"]*)/u.exec(block)?.[1] ?? '';
          return nearFutureDates(withoutExampleCopy(block), now).map((date) => `${file}: ${title}: ${date}`);
        }),
    );
    expect(found).toEqual([]);
  });

  it('keeps each exempt example as the schedule fields still write it', () => {
    const fields = readFileSync(join(WEB, 'src/components/schedule-recurrence-fields.tsx'), 'utf8');
    expect(EXAMPLE_COPY.filter((copy) => !fields.includes(copy))).toEqual([]);
  });
});
