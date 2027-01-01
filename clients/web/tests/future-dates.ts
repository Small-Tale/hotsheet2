/**
 * Calendar dates that stay ahead of the real clock (HS2-Q8GEG2, after HS2-S0MX91). Specs that
 * drive a real server's schedule preview or validation cannot fake its clock, so they build their
 * dates from next January 1 instead of writing a literal the real date will pass.
 */

/** The year after the real clock's current year. */
export function nextYear(now = new Date()): number {
  return now.getFullYear() + 1;
}

/** `YYYY-MM-DD` for a 1-based month. */
export function isoDay(year: number, month: number, date: number): string {
  return new Date(Date.UTC(year, month - 1, date)).toISOString().slice(0, 10);
}

/** The day `days` after an ISO date, as an ISO date. */
export function addDays(iso: string, days: number): string {
  const at = new Date(`${iso}T00:00:00Z`);
  at.setUTCDate(at.getUTCDate() + days);
  return at.toISOString().slice(0, 10);
}

/** The first ISO date on or after January 1 of `year` that falls on `weekday` (0 is Sunday). */
export function firstWeekdayOfYear(year: number, weekday: number): string {
  const first = new Date(Date.UTC(year, 0, 1)).getUTCDay();
  return isoDay(year, 1, 1 + ((weekday - first + 7) % 7));
}

/** A schedule preview's run label for an ISO date, such as `Mon, Mar 1, 2027`. */
export function scheduleDayLabel(iso: string): string {
  return new Date(`${iso}T00:00:00Z`).toLocaleDateString('en-US', {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
    timeZone: 'UTC',
  });
}
