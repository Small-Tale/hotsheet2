// Chronological order for server timestamps (HS2-EH1Y35, HS2-QYCATJ).
//
// The server writes RFC 3339 text with trailing fraction zeros trimmed
// (`…14.39Z` for 390 ms), so text order disagrees with time order inside one
// second: `'Z'` sorts after a digit. This mirrors the server's
// `TimestampSortKey`: valid instants compare at nanosecond precision, and
// unparseable or missing values sort before every valid instant and compare to
// one another as text.

const RFC3339 = /^(\d{4}-\d{2}-\d{2})[Tt ](\d{2}:\d{2}:\d{2})(?:\.(\d+))?([Zz]|[+-]\d{2}:?\d{2})$/;

interface InstantKey {
  seconds: number;
  nanos: number;
}

function instantKey(raw: string): InstantKey | null {
  const match = RFC3339.exec(raw);
  if (!match) return null;
  const [, date, time, fraction = '', offset] = match;
  if (offset === undefined) return null;
  const zone = /^[Zz]$/.test(offset) ? 'Z' : offset.includes(':') ? offset : `${offset.slice(0, 3)}:${offset.slice(3)}`;
  const millis = Date.parse(`${date}T${time}${zone}`);
  if (Number.isNaN(millis)) return null;
  return { seconds: millis / 1000, nanos: Number(fraction.slice(0, 9).padEnd(9, '0')) };
}

/** Compare two server timestamps by instant; a negative result means `left` is earlier. */
export function compareTimestamps(left: string | null | undefined, right: string | null | undefined): number {
  const leftText = left ?? '';
  const rightText = right ?? '';
  const leftKey = instantKey(leftText);
  const rightKey = instantKey(rightText);
  if (!leftKey || !rightKey) {
    if (leftKey) return 1;
    if (rightKey) return -1;
    return leftText < rightText ? -1 : leftText > rightText ? 1 : 0;
  }
  return Math.sign(leftKey.seconds - rightKey.seconds) || Math.sign(leftKey.nanos - rightKey.nanos);
}

/** The later of two server timestamps by instant; ties keep `left`. */
export function laterTimestamp(left: string, right: string): string {
  return compareTimestamps(right, left) > 0 ? right : left;
}
