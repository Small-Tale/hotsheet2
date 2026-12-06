import { expect, type Page, type Route, test } from '@playwright/test';

import { proxyFetch } from './proxy-fetch';

/**
 * HS2-EXADES: a fresh launch shows the launch screen from the document's first paint, through the
 * wait for the application bundle and the host's server, until the first mount replaces it.
 */

const launchScreen = (page: Page) => page.locator('[data-launch-screen]');
const launchProgress = (page: Page) => page.getByRole('progressbar', { name: 'Starting Hot Sheet' });

/** Hold every request matching `pattern` until `release` is called. */
async function hold(page: Page, pattern: string) {
  const held: Route[] = [];
  let seen!: () => void;
  const requested = new Promise<void>((resolve) => (seen = resolve));
  let released = false;
  await page.route(pattern, async (route) => {
    if (released) return route.fallback();
    held.push(route);
    seen();
  });
  return {
    requested,
    release: async (answer: (route: Route) => Promise<void>) => {
      released = true;
      for (const route of held.splice(0)) await answer(route);
      await page.unroute(pattern);
    },
  };
}

test('the document paints the launch screen while the application bundle loads', async ({ page }) => {
  const bundle = await hold(page, '**/src/main.tsx*');
  await page.goto('/', { waitUntil: 'commit' });
  await bundle.requested;
  await expect(launchScreen(page)).toBeVisible();
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'document');
  await expect(page.getByRole('status').getByText('Loading Hot Sheet…')).toBeVisible();
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '1');
  await expect(page.locator('.launch-screen-icon')).toBeVisible();

  await bundle.release((route) => route.continue());
  // The application's first mount replaces the launch screen.
  await expect(page.getByRole('button', { name: 'Open Project' })).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
});

test('a remote browser sees the server phase until the pairing screen mounts', async ({ page }) => {
  // The serving host stamps the browser mode into the document (HS2-7DBJMS); serve it as remote.
  await page.route(
    (url) => url.pathname === '/',
    async (route) => {
      const response = await proxyFetch(route);
      const html = (await response.text()).replace(
        /<meta name="hotsheet-browser-auth" content="local"\s*\/?>/,
        '<meta name="hotsheet-browser-auth" content="remote">',
      );
      await route.fulfill({ response, body: html });
    },
  );
  // A fresh launch's host answers the session check only once its server has started.
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'server');
  await expect(page.getByRole('status').getByText('Starting the Hot Sheet server…')).toBeVisible();
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '2');

  await session.release((route) =>
    route.fulfill({ status: 401, json: { error: 'Remote session required.', code: 'session_required' } }),
  );
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
});
