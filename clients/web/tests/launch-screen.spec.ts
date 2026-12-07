import { expect, type Page, type Route, test } from '@playwright/test';

import { proxyFetch } from './proxy-fetch';
import { waitForStartScreen } from './start-screen';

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

/** Serve the application document through `edit`, as the remote-phase test above stamps its mode. */
async function editDocument(page: Page, edit: (html: string) => string) {
  await page.route(
    (url) => url.pathname === '/',
    async (route) => {
      const response = await proxyFetch(route);
      await route.fulfill({ response, body: edit(await response.text()) });
    },
  );
}

const bootFailure = (page: Page) => page.locator('[data-boot-failure]');

test('HS2-C10P75 an entry module that cannot load turns the launch screen into a failure with Reload', async ({
  page,
}) => {
  await page.route('**/src/main.tsx*', (route) => route.fulfill({ status: 500, body: 'synthetic failure' }));
  await page.goto('/');
  const failure = page.getByRole('alert');
  await expect(failure).toHaveAttribute('data-launch-phase', 'failed');
  await expect(failure.getByText('Hot Sheet could not load. Choose Reload to try again.')).toBeVisible();
  await expect(failure.getByText('Could not load /src/main.tsx')).toBeVisible();
  await expect(launchProgress(page)).toBeHidden();

  // Reload is the recovery: once the entry loads again, the application starts.
  await page.unroute('**/src/main.tsx*');
  await failure.getByRole('button', { name: 'Reload' }).click();
  await expect(page.getByRole('button', { name: 'Open Project' })).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
});

test('HS2-C10P75 a start that rejects shows the boot failure screen with its cause and Reload', async ({ page }) => {
  // Without the host's browser mode stamp the start cannot continue (HS2-7DBJMS).
  await editDocument(page, (html) => html.replace(/<meta name="hotsheet-browser-auth"[^>]*>/, ''));
  const logged = page.waitForEvent('console', (message) => message.text().includes('HS2-C10P75'));
  await page.goto('/');
  await expect(bootFailure(page).getByText('Hot Sheet Could Not Start')).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
  expect((await logged).type()).toBe('error');
  await bootFailure(page).getByText('Technical Details').click();
  await expect(bootFailure(page).getByText('Error: Could not determine browser authentication mode.')).toBeVisible();

  await page.unrouteAll();
  await bootFailure(page).getByRole('button', { name: 'Reload' }).click();
  await expect(page.getByRole('button', { name: 'Open Project' })).toBeVisible();
  await expect(bootFailure(page)).toHaveCount(0);
});

test('HS2-C10P75 an early rejection shows the failure screen until the first mount replaces it', async ({ page }) => {
  await editDocument(page, (html) =>
    html.replace(
      /<meta name="hotsheet-browser-auth" content="local"\s*\/?>/,
      '<meta name="hotsheet-browser-auth" content="remote">',
    ),
  );
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'server');
  await page.evaluate(() => {
    void Promise.reject(new Error('Synthetic early rejection'));
  });
  await expect(bootFailure(page).getByText('Hot Sheet Could Not Start')).toBeVisible();

  // The start was not stopped: the pairing screen's mount replaces the failure screen.
  await session.release((route) =>
    route.fulfill({ status: 401, json: { error: 'Remote session required.', code: 'session_required' } }),
  );
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible();
  await expect(bootFailure(page)).toHaveCount(0);
});

test('HS2-C10P75 a start screen wait names the stalled entry module', async ({ page }) => {
  const bundle = await hold(page, '**/src/main.tsx*');
  await page.goto('/', { waitUntil: 'commit' });
  await bundle.requested;
  const failure = await waitForStartScreen(page, 500).then(
    () => undefined,
    (error: unknown) => error,
  );
  expect(failure).toBeInstanceOf(Error);
  const message = (failure as Error).message;
  expect(message).toContain('did not appear within 500 ms (HS2-C10P75)');
  expect(message).toContain('launch phase: document');
  expect(message).toMatch(/unfinished requests: [1-9]\d* of the last/);
  expect(message).toContain('  - GET /src/main.tsx');
  await bundle.release((route) => route.continue());
  await waitForStartScreen(page);
});
