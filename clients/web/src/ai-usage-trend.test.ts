import { describe, expect, it } from 'vitest';

import {
  AI_USAGE_SETTLE_MS,
  AI_USAGE_WINDOW_MS,
  type AiUsageBucket,
  type AiUsagePoint,
  aiUsageScale,
  type AiUsageSeries,
  aiUsageTrendPoints,
  aiUsageTrendPolyline,
  aiUsageTrendSamples,
} from './ai-usage-trend';
import { defined } from './test-defined';

const SECOND = 1_000;
const MINUTE = 60 * SECOND;
const BUCKET = 10 * SECOND;
// A minute boundary, so offsets below read as "seconds into the current minute".
const T0 = Date.UTC(2026, 11, 9, 10, 0, 0);
const fine = (buckets: AiUsageBucket[]): AiUsageSeries => ({ bucketMs: BUCKET, buckets });
const xOf = (t: number, nowMs: number) =>
  Math.round(((t - (nowMs - AI_USAGE_WINDOW_MS)) / AI_USAGE_WINDOW_MS) * 12000) / 100;

/**
 * What the server would push at `snapshotMs` for usage events `(atMs, tokens)`: fixed 10 s wall-clock buckets
 * from the last eight minutes, the partial bucket included, empty buckets left out.
 */
function snapshot(events: readonly (readonly [number, number])[], snapshotMs: number): AiUsageSeries {
  const first = Math.floor(snapshotMs / MINUTE) * MINUTE - 7 * MINUTE,
    byStart = new Map<number, number>();
  for (const [atMs, tokens] of events) {
    const start = Math.floor(atMs / BUCKET) * BUCKET;
    if (atMs <= snapshotMs && start >= first) byStart.set(start, (byStart.get(start) ?? 0) + tokens);
  }
  return fine([...byStart].sort(([a], [b]) => a - b).map(([startMs, tokens]) => ({ startMs, tokens })));
}

/** Bursty synthetic usage: a few model responses a minute, with quiet stretches. */
function burstyEvents(fromMs: number, toMs: number) {
  const events: [number, number][] = [];
  let seed = 7;
  const next = () => (seed = (seed * 48_271) % 2_147_483_647) / 2_147_483_647;
  for (let at = fromMs; at < toMs; at += 3 * SECOND + Math.floor(next() * 20 * SECOND))
    if (next() > 0.3) events.push([at, 200 + Math.floor(next() * 4_000)]);
  return events;
}

describe('AI usage trend geometry (HS2-RV6YTR, HS2-2W0XBE, HS2-G3FYYM)', () => {
  it('places a trailing-minute total at each complete boundary and never draws the partial bucket', () => {
    const now = T0 + 25 * SECOND;
    const series = fine([
      { startMs: T0 - 10 * SECOND, tokens: 60 },
      { startMs: T0 + 10 * SECOND, tokens: 30 },
      // The current bucket, still filling: not drawn.
      { startMs: T0 + 20 * SECOND, tokens: 999 },
    ]);
    const samples = aiUsageTrendSamples(series, now);
    // One boundary at or left of the window's edge, then every complete one: 37 boundaries in all. The
    // newest, T0 + 20 s, counts the buckets that end by then: 60 + 30.
    expect(samples[0]?.t).toBe(T0 - 340 * SECOND);
    expect(samples).toHaveLength(37);
    expect(samples.at(-1)).toEqual({ t: T0 + 20 * SECOND, value: 90 });
    expect(samples.find((sample) => sample.t === T0)?.value).toBe(60);
    expect(samples.find((sample) => sample.t === T0 - 10 * SECOND)?.value).toBe(0);
    const points = aiUsageTrendPoints(series, now);
    // The cut at the left edge, then 36 visible boundaries.
    expect(points).toHaveLength(37);
    expect(points[0]?.x).toBe(0);
    // The line ends at T0 + 20 s, 5 s short of the right edge; 90 of a 100 scale.
    expect(points.at(-1)).toEqual({ x: 118.33, y: 4.4 });
    // Once T0 + 20 s is two seconds old, the full bucket is drawn.
    const later = aiUsageTrendPoints(series, T0 + 30 * SECOND + AI_USAGE_SETTLE_MS);
    expect(later.at(-1)!.x).toBe(xOf(T0 + 30 * SECOND, T0 + 30 * SECOND + AI_USAGE_SETTLE_MS));
    expect(aiUsageTrendSamples(series, T0 + 32 * SECOND).at(-1)).toEqual({ t: T0 + 30 * SECOND, value: 1089 });
  });

  it('slides drawn history left unchanged over a sequence of renders', () => {
    const start = T0 + 7 * SECOND,
      events = burstyEvents(start - 10 * MINUTE, start + 6 * MINUTE),
      drawn = new Map<number, number>();
    let previous: { byTime: Map<number, AiUsagePoint>; scale: number } | undefined,
      sameScaleSteps = 0;
    // A render on every 2 s gauge tick for five minutes; the snapshot it draws arrived 700 ms earlier.
    for (let now = start; now <= start + 5 * MINUTE; now += 2 * SECOND) {
      const series = snapshot(events, now - 700),
        samples = aiUsageTrendSamples(series, now),
        points = aiUsageTrendPoints(series, now),
        scale = aiUsageScale(Math.max(...samples.map((sample) => sample.value)));
      // A boundary's value, once drawn, never changes; that includes the newest one at the right edge.
      for (const sample of samples) {
        if (drawn.has(sample.t)) expect(sample.value).toBe(drawn.get(sample.t));
        else drawn.set(sample.t, sample.value);
      }
      // The line spans the window: from the left edge to within a bucket and the settle time of now.
      expect(points[0]?.x).toBe(0);
      expect(points.at(-1)!.x).toBeGreaterThanOrEqual(xOf(now - BUCKET - AI_USAGE_SETTLE_MS, now));
      // The last points are the visible boundaries, in order; a cut point may lead them.
      const visible = samples.filter((sample) => sample.t >= now - AI_USAGE_WINDOW_MS),
        byTime = new Map(
          visible.map((sample, index) => [sample.t, defined(points[points.length - visible.length + index])]),
        );
      if (previous?.scale === scale) {
        sameScaleSteps += 1;
        // Every boundary drawn in both renders moved left by 2 s of a 360 s, 120-unit window, at the same height.
        for (const [t, point] of byTime) {
          const old = previous.byTime.get(t);
          if (!old) continue;
          expect(point.y).toBe(old.y);
          expect(Math.abs(old.x - point.x - 2 / 3)).toBeLessThan(0.011);
        }
      }
      previous = { byTime, scale };
    }
    // The stepped scale holds still for most renders.
    expect(sameScaleSteps).toBeGreaterThan(120);
  });

  it('keeps the right edge from dropping when a burst is followed by quiet', () => {
    // One burst of 3,000 tokens 30 s into the minute (the HS2-2W0XBE capture), then nothing.
    const events: [number, number][] = [[T0 + 30 * SECOND, 3_000]],
      ends: number[] = [];
    for (let now = T0 + 31 * SECOND; now <= T0 + 2 * MINUTE; now += SECOND)
      ends.push(aiUsageTrendSamples(snapshot(events, now), now).at(-1)!.value);
    // Zero until the burst's bucket completes, then the full minute's total for a minute, then a real decline
    // as the burst leaves the trailing minute. Nothing decays while the partial bucket fills, and nothing
    // drops at the minute boundary.
    const changes = ends.flatMap((value, index) => (index && value !== ends[index - 1] ? [[index, value]] : []));
    expect(changes).toEqual([
      [11, 3_000],
      [71, 0],
    ]);
  });

  it('keeps the left edge where it was when the server drops buckets older than its history', () => {
    const events = burstyEvents(T0 - 20 * MINUTE, T0 + MINUTE),
      now = T0 + 43 * SECOND,
      everything = fine(events.map(([atMs, tokens]) => ({ startMs: Math.floor(atMs / BUCKET) * BUCKET, tokens })));
    expect(aiUsageTrendPolyline(snapshot(events, now), now)).toBe(aiUsageTrendPolyline(everything, now));
  });

  it('draws whole minutes at their ends from an older server, and never the partial minute', () => {
    const series: AiUsageSeries = {
      bucketMs: MINUTE,
      buckets: [
        { startMs: T0 - 2 * MINUTE, tokens: 400 },
        { startMs: T0 - MINUTE, tokens: 200 },
        { startMs: T0, tokens: 5_000 },
      ],
    };
    const now = T0 + 30 * SECOND;
    expect(aiUsageTrendSamples(series, now).slice(-2)).toEqual([
      { t: T0 - MINUTE, value: 400 },
      { t: T0, value: 200 },
    ]);
    const points = aiUsageTrendPoints(series, now);
    // T0 is 30 s before now: 10 units short of the right edge. 400 sets a scale of 500.
    expect(points.at(-1)).toEqual({ x: 110, y: 16.4 });
    // A size that does not divide a minute is read as whole minutes.
    expect(aiUsageTrendPolyline({ ...series, bucketMs: 7_000 }, now)).toBe(aiUsageTrendPolyline(series, now));
    expect(aiUsageTrendPolyline({ ...series, bucketMs: 0 }, now)).toBe(aiUsageTrendPolyline(series, now));
  });

  it('sums buckets reported by several stores and counts missing ones as zero', () => {
    const one = fine([{ startMs: T0 - 3 * MINUTE, tokens: 400 }]),
      twice = fine([...one.buckets, ...one.buckets]);
    const samples = aiUsageTrendSamples(twice, T0);
    expect(samples.filter((sample) => sample.value > 0).map((sample) => sample.value)).toEqual(
      Array.from({ length: 6 }, () => 800),
    );
    expect(samples.filter((sample) => sample.value === 0)).toHaveLength(samples.length - 6);
  });

  it('rounds the scale up to a 1, 1.5, 2, 3, 5 or 7.5 step', () => {
    expect([0, -5, 1, 1.2, 99, 200, 201, 640, 7_600, 1_002_000].map(aiUsageScale)).toEqual([
      0, 0, 1, 1.5, 100, 200, 300, 750, 10_000, 1_500_000,
    ]);
  });

  it('is flat on the baseline with no tokens at all', () => {
    const points = aiUsageTrendPoints(fine([]), T0 + 12_345);
    expect(new Set(points.map((point) => point.y))).toEqual(new Set([26]));
    expect(points[0]?.x).toBe(0);
  });
});
