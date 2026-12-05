import type { Page } from '@playwright/test';

const JOBS_PATH = /\/checkouts\/([^/?]+)\/jobs(?:\?.*)?$/;

/**
 * Answer a mocked project's Jobs list (HS2-X6Q8ZJ) with an empty page, as a server with no Jobs does. Without it
 * the request falls through to the dev bridge, and every ticket list shows a Jobs error alert. Register it before
 * a spec's own Jobs routes: Playwright prefers the most recently registered match.
 */
export async function routeEmptyJobs(page: Page): Promise<void> {
  await page.route(JOBS_PATH, (route) => {
    const checkout = decodeURIComponent(JOBS_PATH.exec(new URL(route.request().url()).pathname)?.[1] ?? '');
    return route.fulfill({ json: { checkout_id: checkout, cursor: 0, epoch: 'mock-empty', jobs: [], unreadable: [] } });
  });
}
