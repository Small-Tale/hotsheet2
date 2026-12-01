import { performance } from 'node:perf_hooks';

import { test } from '@playwright/test';

type SidecarMilestone =
  | 'fixture-ready'
  | 'permission-requested'
  | 'permission-fulfilled'
  | 'poll-bootstrap-requested'
  | 'poll-bootstrap-fulfilled'
  | 'navigation-started'
  | 'navigation-finished'
  | 'project-ready'
  | 'ticket-open-requested'
  | 'ticket-open-finished'
  | 'conversation-open-requested'
  | 'conversation-open-finished'
  | 'sidecar-visible'
  | 'resize-finished'
  | 'flow-layer-confirmed'
  | 'foreground-check-started'
  | 'foreground-absent'
  | 'layout-checked';

// HS2-MPHBMC: keep only fixed labels and monotonic times from the mocked 390 px test.
// Remove the timing and trace capture in HS2-WP7PYX after diagnosing the timeout.
export const permissionSidecarTest = test.extend<{
  collectSidecarTiming: boolean;
  markSidecarTiming: (milestone: SidecarMilestone) => void;
}>({
  collectSidecarTiming: [false, { option: true }],
  markSidecarTiming: async ({ collectSidecarTiming, context }, use, testInfo) => {
    if (!collectSidecarTiming) {
      await use(() => {});
      return;
    }
    const configuredTrace = testInfo.project.use.trace;
    const traceMode = typeof configuredTrace === 'object' ? configuredTrace.mode : configuredTrace;
    const captureTrace = !traceMode || traceMode === 'off';
    // Playwright's built-in trace option is worker-scoped. A context trace keeps
    // recording confined to this one synthetic test without changing other workers.
    if (captureTrace) await context.tracing.start({ screenshots: true, snapshots: true, sources: false });
    const start = performance.now();
    const milestones: Partial<Record<SidecarMilestone, number>> = {};
    await use((milestone) => {
      milestones[milestone] ??= Math.round(performance.now() - start);
    });
    const failed = testInfo.status !== testInfo.expectedStatus;
    if (failed) {
      await testInfo.attach('hs2-mphbmc-sidecar-timing.json', {
        body: JSON.stringify({
          timeoutMs: testInfo.timeout,
          elapsedMs: Math.round(performance.now() - start),
          milestonesMs: milestones,
        }),
        contentType: 'application/json',
      });
    }
    if (captureTrace) {
      try {
        const path = failed ? testInfo.outputPath('trace.zip') : undefined;
        await context.tracing.stop({ path });
        if (path) await testInfo.attach('trace', { path, contentType: 'application/zip' });
      } catch {
        testInfo.annotations.push({ type: 'HS2-MPHBMC', description: 'Browser context trace unavailable at teardown' });
      }
    }
  },
});
