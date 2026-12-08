import { describe, expect, it } from 'vitest';

import { AI_USAGE_RATE_FLOOR_MS, aiUsageTrendPoints, aiUsageTrendPolyline } from './ai-usage-trend';

const MINUTE = 60_000;
// A minute boundary, so offsets below read as "seconds into the current minute".
const T0 = Date.UTC(2026, 11, 9, 10, 0, 0);
const minutes = (values: readonly number[], lastStart = T0) =>
  values.map((tokens, index) => ({ startMs: lastStart - (values.length - 1 - index) * MINUTE, tokens }));

describe('AI usage trend geometry (HS2-RV6YTR)', () => {
  it('places each whole minute at its start and ends at now with the partial minute as a rate', () => {
    // Six whole minutes before T0, and 300 tokens 30 s into the current minute: a 600 tok/min rate.
    const data = [...minutes([100, 200, 300, 400, 500, 600], T0 - MINUTE), { startMs: T0, tokens: 300 }];
    const points = aiUsageTrendPoints(data, T0 + 30_000);
    // The window starts at T0 - 5.5 min: the T0 - 6 min bucket is cut at the left edge.
    expect(points[0].x).toBe(0);
    expect(points.at(-1)!.x).toBe(120);
    // The current minute starts 30 s before the end of a 360 s, 120-unit window.
    expect(points.at(-2)!.x).toBe(110);
    // Its rate (600) is the maximum, so it sits at the top inset, flat to now.
    expect(points.at(-1)!.y).toBe(2);
    expect(points.at(-2)!.y).toBe(2);
  });

  it('moves every point left in proportion to a sub-second step', () => {
    const data = minutes([100, 200, 300, 400, 500, 600, 700]);
    const at = (offset: number) => aiUsageTrendPoints(data, T0 + 20_000 + offset);
    const before = at(0),
      later = at(600);
    // 600 ms of a 360 s window over 120 units: 0.2 units left, for every whole-minute point.
    const starts = (points: ReturnType<typeof at>) => points.slice(1, -2).map((point) => point.x);
    starts(before).forEach((x, index) => {
      expect(Math.round((x - starts(later)[index]) * 100) / 100).toBe(0.2);
    });
    expect(aiUsageTrendPolyline(data, T0 + 20_000)).not.toBe(aiUsageTrendPolyline(data, T0 + 20_600));
  });

  it('slides across a minute boundary without a jump', () => {
    // The minute that ends at T0 + 1 min is complete just after the boundary.
    const data = [...minutes([100, 200, 300, 400, 500, 600]), { startMs: T0 + MINUTE, tokens: 0 }];
    const justBefore = aiUsageTrendPoints(data.slice(0, -1), T0 + MINUTE - 1),
      justAfter = aiUsageTrendPoints(data, T0 + MINUTE + 1);
    const xs = (points: ReturnType<typeof aiUsageTrendPoints>, start: number) =>
      points.find((point) => Math.abs(point.x - start) < 1);
    // The T0 minute's start sits at the same place either side of the boundary (to within the 2 ms step).
    const startOfT0 = ((T0 - (T0 + MINUTE - 6 * MINUTE)) / (6 * MINUTE)) * 120;
    expect(xs(justBefore, startOfT0)).toBeDefined();
    expect(xs(justAfter, startOfT0)).toBeDefined();
    // The oldest minute leaves through the left edge, which stays anchored at x = 0.
    expect(justBefore[0].x).toBe(0);
    expect(justAfter[0].x).toBe(0);
    expect(justAfter.at(-1)!.x).toBe(120);
  });

  it('counts missing minutes as zero and sums minutes reported by several stores', () => {
    const points = aiUsageTrendPoints(
      [
        { startMs: T0 - 3 * MINUTE, tokens: 400 },
        { startMs: T0 - 3 * MINUTE, tokens: 400 },
      ],
      T0,
    );
    // At T0 exactly the window starts on a minute: six whole minutes, then the empty current minute.
    expect(points.map((point) => point.x)).toEqual([0, 20, 40, 60, 80, 100, 120, 120]);
    const bottom = 26;
    expect(points.map((point) => point.y)).toEqual([bottom, bottom, bottom, 2, bottom, bottom, bottom, bottom]);
  });

  it('draws the partial minute as a rate with a floor on its elapsed time', () => {
    const data = [{ startMs: T0, tokens: 50 }];
    // Two seconds in, 50 tokens read as 50 per 15 s (200 tok/min), not 1,500 tok/min.
    const early = aiUsageTrendPoints([...data, { startMs: T0 - MINUTE, tokens: 400 }], T0 + 2_000);
    expect(AI_USAGE_RATE_FLOOR_MS).toBe(15_000);
    // The 400-token minute is the maximum (top); the rate of 200 sits halfway down the plot.
    expect(early.at(-1)!.y).toBe(14);
  });

  it('is flat on the baseline with no tokens at all', () => {
    const points = aiUsageTrendPoints([], T0 + 12_345);
    expect(new Set(points.map((point) => point.y))).toEqual(new Set([26]));
    expect(points[0].x).toBe(0);
    expect(points.at(-1)!.x).toBe(120);
  });
});
