/**
 * HS2-RV6YTR: the sidebar AI usage graph on a continuous time axis. The window is the last six minutes,
 * ending at the gauges' tick, so the line slides left on every tick. Pure: the caller supplies the time.
 *
 * HS2-0VQ60V, HS2-2W0XBE, HS2-G3FYYM: drawn history never changes, it only slides left.
 * - The server buckets fresh tokens by fixed wall-clock boundaries (10 s; whole minutes from an older server).
 * - Each point sits on a bucket boundary and is the tokens of the 60 s that end there, a per-minute rate
 *   that depends only on complete, past buckets.
 * - Only complete buckets are drawn. A boundary is drawn once it is `AI_USAGE_SETTLE_MS` old, so a snapshot
 *   still on its way cannot lower it. The partial bucket is never drawn, so the right edge never drops.
 * - One boundary beyond the left edge is kept, and the line is cut along that fixed segment, so the left
 *   edge moves smoothly while old buckets are dropped.
 * - The scale is the largest drawn value rounded up to a step, so a small change in the peak does not
 *   rescale the line.
 */

const MINUTE_MS = 60_000;
/** The graph's span: the same six minutes the trend's accessible label names. */
export const AI_USAGE_WINDOW_MS = 6 * MINUTE_MS;
/** Each point counts the tokens of the minute that ends at it, so it reads in tokens per minute. */
export const AI_USAGE_TRAILING_MS = MINUTE_MS;
/** A boundary is drawn this long after it passes, once the snapshot with its last tokens has arrived. */
export const AI_USAGE_SETTLE_MS = 2_000;
/** Scale steps per decade: the line's peak always fills at least 60% of the plot's height. */
const SCALE_STEPS = [1, 1.5, 2, 3, 5, 7.5, 10];

const WIDTH = 120;
const HEIGHT = 28;
const INSET = 2;

/** One pushed bucket of tokens; `startMs` is its fixed wall-clock start. */
export interface AiUsageBucket {
  readonly startMs: number;
  readonly tokens: number;
}

/** Buckets of one size, as the server pushed them; empty buckets may be left out. */
export interface AiUsageSeries {
  readonly bucketMs: number;
  readonly buckets: readonly AiUsageBucket[];
}

export interface AiUsagePoint {
  readonly x: number;
  readonly y: number;
}

/** A drawn boundary's time and its tokens over the trailing minute. */
export interface AiUsageSample {
  readonly t: number;
  readonly value: number;
}

/** The bucket size the graph uses: the series' own when it divides a minute, otherwise whole minutes. */
function bucketSize(series: AiUsageSeries) {
  const size = series.bucketMs;
  return size > 0 && Number.isInteger(size) && AI_USAGE_TRAILING_MS % size === 0 ? size : MINUTE_MS;
}

/**
 * The complete boundaries that shape the line at `nowMs`, oldest first: the boundary at or left of the
 * window's left edge, then every later one up to the newest complete boundary. A missing bucket counts as
 * zero, and buckets reported by several stores add up.
 */
export function aiUsageTrendSamples(series: AiUsageSeries, nowMs: number): AiUsageSample[] {
  const size = bucketSize(series),
    perPoint = AI_USAGE_TRAILING_MS / size,
    tokensAt = new Map<number, number>();
  for (const bucket of series.buckets)
    tokensAt.set(bucket.startMs, (tokensAt.get(bucket.startMs) ?? 0) + Math.max(0, bucket.tokens));
  const first = Math.floor((nowMs - AI_USAGE_WINDOW_MS) / size) * size,
    last = Math.floor((nowMs - AI_USAGE_SETTLE_MS) / size) * size,
    samples: AiUsageSample[] = [];
  for (let t = first; t <= last; t += size) {
    let value = 0;
    for (let back = 1; back <= perPoint; back += 1) value += tokensAt.get(t - back * size) ?? 0;
    samples.push({ t, value });
  }
  return samples;
}

/** `value` rounded up to the next scale step (1, 1.5, 2, 3, 5 or 7.5 times a power of ten); 0 stays 0. */
export function aiUsageScale(value: number): number {
  if (!(value > 0)) return 0;
  const decade = 10 ** Math.floor(Math.log10(value));
  // Rounding noise must not push an exact step to the next one.
  return (SCALE_STEPS.find((step) => step * decade >= value * (1 - 1e-12)) ?? 10) * decade;
}

/**
 * The graph's points at `nowMs`. The segment that crosses the left edge is cut there; the line ends at the
 * newest complete boundary, at most one bucket and the settle time short of the right edge.
 */
export function aiUsageTrendPoints(series: AiUsageSeries, nowMs: number): AiUsagePoint[] {
  const windowStart = nowMs - AI_USAGE_WINDOW_MS,
    samples = aiUsageTrendSamples(series, nowMs),
    visible = samples.filter((sample) => sample.t >= windowStart),
    before = samples.find((sample) => sample.t < windowStart);
  if (before && visible[0]) {
    const share = (windowStart - before.t) / (visible[0].t - before.t);
    visible.unshift({ t: windowStart, value: before.value + (visible[0].value - before.value) * share });
  }
  // The boundary beyond the edge still shapes the cut segment, so it counts toward the scale.
  const scale = aiUsageScale(Math.max(0, ...samples.map((sample) => sample.value)));
  return visible.map((sample) => ({
    x: round(((sample.t - windowStart) / AI_USAGE_WINDOW_MS) * WIDTH),
    y: round(scale > 0 ? HEIGHT - INSET - (sample.value / scale) * (HEIGHT - 2 * INSET) : HEIGHT - INSET),
  }));
}

/** The points as an SVG `points` attribute. */
export function aiUsageTrendPolyline(series: AiUsageSeries, nowMs: number): string {
  return aiUsageTrendPoints(series, nowMs)
    .map((point) => `${point.x},${point.y}`)
    .join(' ');
}

function round(value: number) {
  return Math.round(value * 100) / 100;
}
