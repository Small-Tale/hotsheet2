/**
 * Due-date deadlines in a project time zone (HS2-SV5CM3), as `project_time_zone.rs`
 * `deadline_instant_ms` computes them: a `YYYY-MM-DD` date is due until the last millisecond
 * before the next day starts in the zone. An unknown zone reads as UTC, as on the server.
 */

const DATE = /^(\d{4})-(\d{2})-(\d{2})$/;

function zoneFormatter(zone: string): Intl.DateTimeFormat {
  const options: Intl.DateTimeFormatOptions = {
    hourCycle: 'h23',
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    second: 'numeric',
  };
  try {
    return new Intl.DateTimeFormat('en-US', { ...options, timeZone: zone });
  } catch {
    return new Intl.DateTimeFormat('en-US', { ...options, timeZone: 'UTC' });
  }
}

/** The zone's offset from UTC at an instant, in milliseconds (wall time minus UTC). */
function zoneOffsetMs(formatter: Intl.DateTimeFormat, at: number): number {
  const parts = Object.fromEntries(
    formatter.formatToParts(new Date(at)).map((part) => [part.type, Number(part.value)]),
  ) as Record<string, number>;
  const part = (type: Intl.DateTimeFormatPartTypes) => parts[type] ?? Number.NaN;
  const wall = Date.UTC(part('year'), part('month') - 1, part('day'), part('hour'), part('minute'), part('second'));
  return wall - Math.floor(at / 1000) * 1000;
}

/** The UTC instant at which a wall-clock midnight starts in the zone. */
function zonedMidnightMs(formatter: Intl.DateTimeFormat, year: number, month: number, day: number): number {
  const wall = Date.UTC(year, month - 1, day);
  // Two passes settle the offset across a transition, as wall time minus the offset at that instant.
  let at = wall - zoneOffsetMs(formatter, wall);
  at = wall - zoneOffsetMs(formatter, at);
  return at;
}

/**
 * The deadline instant of a due date in a zone, in Unix milliseconds: the end of that day there.
 * `undefined` for a value that is not a real `YYYY-MM-DD` date.
 */
export function dueDeadlineMs(dueOn: string, timeZone: string): number | undefined {
  const match = DATE.exec(dueOn.trim());
  if (!match) return undefined;
  const [year, month, day] = [Number(match[1]), Number(match[2]), Number(match[3])],
    date = new Date(Date.UTC(year, month - 1, day));
  if (date.getUTCFullYear() !== year || date.getUTCMonth() !== month - 1 || date.getUTCDate() !== day) return undefined;
  date.setUTCDate(date.getUTCDate() + 1);
  const formatter = zoneFormatter(timeZone);
  return zonedMidnightMs(formatter, date.getUTCFullYear(), date.getUTCMonth() + 1, date.getUTCDate()) - 1;
}
