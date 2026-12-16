import { expect, test } from '@playwright/test';

import type { CollectionPassOptions, CollectionPassResult } from './collection-pass-harness';

// HS2-SXAJFJ: what the Workers columns and the Jobs list add to an app pass they take no part in,
// such as an AI turn's tool step (HS2-BWXC69), at realistic and large sizes. Real Chromium on the
// Vite dev build, the production components, and the 4x CPU throttle of the HS2-ZJERE6 profile.
// Opt-in, like the typing profile: HOTSHEET_TYPING_PROFILE=1.
test.skip(!process.env.HOTSHEET_TYPING_PROFILE, 'opt-in collection pass profile');

const cases: Array<[string, CollectionPassOptions]> = [
  ['empty view (baseline)', { kind: 'empty', passes: 60 }],
  ['workers 6 x 3 (realistic)', { kind: 'workers', workers: 6, ticketsPerWorker: 3, passes: 60 }],
  ['workers 12 x 10', { kind: 'workers', workers: 12, ticketsPerWorker: 10, passes: 60 }],
  // The coordinator's next plan holds at most 128 rows (MAX_PLAN), so about 128 planned tickets plus
  // one claim per worker is the largest the view gets.
  ['workers 16 x 9 (plan cap)', { kind: 'workers', workers: 16, ticketsPerWorker: 9, passes: 60 }],
  ['workers 20 x 20 (beyond the cap)', { kind: 'workers', workers: 20, ticketsPerWorker: 20, passes: 60 }],
  ['jobs 8 (realistic)', { kind: 'jobs', jobs: 8, passes: 60 }],
  ['jobs 64 (per-checkout cap)', { kind: 'jobs', jobs: 64, passes: 60 }],
];

const percentile = (values: number[], at: number) => {
  const sorted = [...values].sort((left, right) => left - right);
  return sorted[Math.min(sorted.length - 1, Math.floor(at * sorted.length))] ?? 0;
};

test('profiles the Workers columns and Jobs list per unrelated app pass', async ({ page }) => {
  test.setTimeout(300_000);
  await page.goto('/ux-demo');
  const throttle = Number(process.env.HOTSHEET_TYPING_THROTTLE ?? 4);
  if (throttle > 1)
    await (await page.context().newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: throttle });
  for (const [label, options] of cases) {
    const result = await page.evaluate(async (run) => {
      // The dev server serves the harness module itself; it is never part of the app bundle.
      const module = '/tests/collection-pass-harness.tsx';
      const harness = (await import(/* @vite-ignore */ module)) as {
        runCollectionPasses: (options: CollectionPassOptions) => CollectionPassResult;
      };
      // One warm-up run, so module and template caches are hot as in a running app.
      harness.runCollectionPasses({ ...run, passes: 5 });
      return harness.runCollectionPasses(run);
    }, options);
    expect(result.passesMs).toHaveLength(options.passes);
    console.log(
      `${label} (${throttle}x CPU): ${result.nodes} nodes, first render ${result.firstMs.toFixed(1)} ms, per pass p50 ${percentile(result.passesMs, 0.5).toFixed(2)} p90 ${percentile(result.passesMs, 0.9).toFixed(2)} max ${percentile(result.passesMs, 1).toFixed(2)} ms`,
    );
  }
});
