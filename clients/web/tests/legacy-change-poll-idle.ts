import type { Page } from '@playwright/test';

/**
 * HS2-KDMHCQ: answer every mocked project's legacy change long poll with nothing, holding each poll
 * after its cursor as an idle server does (docs/40 §40.21). While the client still runs the legacy
 * stream beside the projects' channels, this keeps that stream off the dev bridge, whose 404 for a
 * mocked project reads as a lost session. The spec's change events come from its channels
 * (`project-channels-fixture.ts`); HS2-S17XGB deletes this with the legacy client.
 *
 * It lives apart from `change-stream-project-fixture.ts`, whose legacy socket route is a route hook of
 * the terminal and change-stream modules: importing that fixture would make the gate's exercise
 * index select all of providers.spec for any of them (scripts/gate-browser-exercise.mjs).
 */
export async function idleLegacyChangePoll(page: Page) {
  await page.route(
    (url) => url.pathname.startsWith('/__hotsheet/') && url.pathname.endsWith('/ws/poll'),
    async (route) => {
      const query = new URL(route.request().url()).searchParams;
      const since = query.get('since');
      if (since !== null) {
        const waitMs = Math.min(Number(query.get('timeout_ms') ?? 25_000) || 0, 25_000);
        await new Promise((resolve) => setTimeout(resolve, waitMs));
      }
      await route.fulfill({ json: { cursor: Number(since ?? 0), events: [], overflow: false } }).catch(() => undefined);
    },
  );
}
