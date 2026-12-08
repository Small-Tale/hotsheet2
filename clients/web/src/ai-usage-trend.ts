/**
 * HS2-RV6YTR: the sidebar AI usage graph on a continuous time axis. The window is the last six minutes,
 * ending at the render's own time to the millisecond, so the line slides left on every host gauge tick
 * instead of jumping a whole bucket at each minute boundary. Pure: the caller supplies the time.
 */

const MINUTE_MS = 60_000;
/** The graph's span: the same six minutes the trend's accessible label names. */
export const AI_USAGE_WINDOW_MS = 6 * MINUTE_MS;
/**
 * The current minute's rate counts at least this much elapsed time, so a few tokens in the minute's first
 * second do not read as a spike at the right edge.
 */
export const AI_USAGE_RATE_FLOOR_MS = 15_000;

const WIDTH = 120;
const HEIGHT = 28;
const INSET = 2;

/** One pushed minute of tokens; `startMs` is the minute's start. */
export interface AiUsageMinute {
  readonly startMs: number;
  readonly tokens: number;
}

export interface AiUsagePoint {
  readonly x: number;
  readonly y: number;
}

/**
 * The graph's points for `minutes` at `nowMs`. Each whole minute sits at its start time, a missing minute
 * counts as zero, and the current, partial minute is drawn up to now as a per-minute rate (tokens so far ÷
 * elapsed time). The segment that crosses the left edge is cut there, so the oldest minute slides out
 * smoothly. The scale is the largest value that still shapes the visible line.
 */
export function aiUsageTrendPoints(minutes: readonly AiUsageMinute[], nowMs: number): AiUsagePoint[] {
  const current = Math.floor(nowMs / MINUTE_MS) * MINUTE_MS,
    windowStart = nowMs - AI_USAGE_WINDOW_MS,
    // The minute whose start is at or left of the window's edge anchors the line there.
    first = Math.floor(windowStart / MINUTE_MS) * MINUTE_MS,
    tokensAt = new Map<number, number>();
  for (const minute of minutes)
    tokensAt.set(minute.startMs, (tokensAt.get(minute.startMs) ?? 0) + Math.max(0, minute.tokens));
  const samples: { t: number; value: number }[] = [];
  for (let start = first; start < current; start += MINUTE_MS)
    samples.push({ t: start, value: tokensAt.get(start) ?? 0 });
  const elapsed = Math.max(nowMs - current, AI_USAGE_RATE_FLOOR_MS),
    rate = ((tokensAt.get(current) ?? 0) / elapsed) * MINUTE_MS;
  samples.push({ t: current, value: rate }, { t: nowMs, value: rate });

  // Cut the first segment at the window's left edge.
  const visible = samples.filter((sample) => sample.t >= windowStart);
  // `visible` always holds the sample at now, so it has a first entry.
  const before = samples.filter((sample) => sample.t < windowStart).at(-1),
    after = visible[0];
  if (before && after.t > windowStart) {
    const share = (windowStart - before.t) / (after.t - before.t);
    visible.unshift({ t: windowStart, value: before.value + (after.value - before.value) * share });
  }
  const max = Math.max(0, ...visible.map((sample) => sample.value));
  return visible.map((sample) => ({
    x: round(((sample.t - windowStart) / AI_USAGE_WINDOW_MS) * WIDTH),
    y: round(max > 0 ? HEIGHT - INSET - (sample.value / max) * (HEIGHT - 2 * INSET) : HEIGHT - INSET),
  }));
}

/** The points as an SVG `points` attribute. */
export function aiUsageTrendPolyline(minutes: readonly AiUsageMinute[], nowMs: number): string {
  return aiUsageTrendPoints(minutes, nowMs)
    .map((point) => `${point.x},${point.y}`)
    .join(' ');
}

function round(value: number) {
  return Math.round(value * 100) / 100;
}
