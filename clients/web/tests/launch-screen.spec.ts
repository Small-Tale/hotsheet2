import { expect, type Page, type Route, test } from '@playwright/test';

import { proxyFetch } from './proxy-fetch';
import { waitForAppShell, waitForStartScreen } from './start-screen';

/**
 * HS2-EXADES: a fresh launch shows the launch screen from the document's first paint, through the
 * wait for the application bundle and the host's server, until the first mount replaces it.
 */

const launchScreen = (page: Page) => page.locator('[data-launch-screen]');
const launchProgress = (page: Page) => page.getByRole('progressbar', { name: 'Starting Hot Sheet' });

/**
 * Hold every request matching `pattern` until `release` is called. The route stays installed after
 * release and falls back for later requests. HS2-E1P5E4: unrouting a page's last route switches
 * Chromium's request interception off, and requests paused in that switch are never continued.
 * Released during the entry's first import burst, that left a few modules unanswered and the page on
 * the document launch phase.
 */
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
  await waitForStartScreen(page);
  await expect(launchScreen(page)).toHaveCount(0);
});

test('a remote browser sees the generic server phase until the pairing screen mounts', async ({ page }) => {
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
  // HS2-BMZV1D: a host without the start route (a remote device, an older host) leaves the page the
  // generic phase. The dev host now answers the route itself (HS2-EVNG66), so model its absence.
  await page.route('**/__hotsheet/server-start*', (route) => route.fulfill({ status: 404, body: '' }));
  // A fresh launch's host answers the session check only once its server has started.
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'starting');
  await expect(page.getByRole('status').getByText('Starting the Hot Sheet server…')).toBeVisible();
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '3');

  await session.release((route) =>
    route.fulfill({ status: 401, json: { error: 'Remote session required.', code: 'session_required' } }),
  );
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
});

test('the launch screen follows the server start phases and stops polling once the app mounts', async ({ page }) => {
  // HS2-BMZV1D: script the bridge's long poll; the second answer is a phase change while the screen is up.
  const polls: string[] = [];
  let next!: () => void;
  const changed = new Promise<void>((resolve) => (next = resolve));
  await page.route('**/__hotsheet/server-start*', async (route) => {
    const url = new URL(route.request().url());
    polls.push(url.search);
    if (!url.searchParams.has('after')) return route.fulfill({ json: { revision: 1, phase: 'starting' } });
    if (url.searchParams.get('after') === '1') {
      await changed;
      return route.fulfill({ json: { revision: 2, phase: 'connecting' } });
    }
    // Held like a real long poll until the page aborts it.
    await new Promise(() => {});
  });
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
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'starting');
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '3');
  next();
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'connecting');
  await expect(page.getByRole('status').getByText('Connecting to the Hot Sheet server…')).toBeVisible();
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '4');
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [step, width] of [1440, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect(launchScreen(page)).toBeInViewport();
      await page.screenshot({ path: `target/visual-captures/hs2-bmzv1d-connecting-${scheme}-${step}-${width}.png` });
    }
  }

  // The mount replaces the screen during the third, pending poll; nothing polls afterwards.
  await session.release((route) =>
    route.fulfill({ status: 401, json: { error: 'Remote session required.', code: 'session_required' } }),
  );
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
  expect(polls).toHaveLength(3);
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

test('HS2-ZE8NHK resumes real launch phases from the last revision after a transient failure', async ({ page }) => {
  await editDocument(page, (html) =>
    html.replace(
      /<meta name="hotsheet-browser-auth" content="local"\s*\/?>/,
      '<meta name="hotsheet-browser-auth" content="remote">',
    ),
  );
  const polls: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.pathname === '/__hotsheet/server-start') polls.push(url.search);
  });
  await page.route('**/__hotsheet/server-start*', (route) => {
    const after = new URL(route.request().url()).searchParams.get('after');
    if (after === null) return route.fulfill({ json: { revision: 3, phase: 'joining' } });
    if (after === '3') return route.fulfill({ json: { revision: 4, phase: 'connecting' } });
    return new Promise<void>(() => {});
  });
  const interrupted = await hold(page, '**/__hotsheet/server-start?after=3&wait_ms=*');
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await interrupted.requested;
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'joining');
  await interrupted.release((route) => route.fulfill({ status: 503, json: { error: 'temporarily unavailable' } }));
  await expect(launchScreen(page)).toHaveAttribute('data-launch-phase', 'connecting');
  const status = launchScreen(page).getByText('Connecting to the Hot Sheet server…');
  await expect(status).toBeVisible();
  await expect(launchProgress(page)).toHaveAttribute('aria-valuenow', '4');
  expect(polls.slice(0, 3)).toEqual(['?wait_ms=0', '?after=3&wait_ms=20000', '?after=3&wait_ms=20000']);

  for (const [step, width] of [1440, 820, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: 900 });
    await expect(status).toBeInViewport();
    await page.screenshot({ path: `target/visual-captures/hs2-ze8nhk-connecting-${step}-${width}.png` });
  }

  await session.release((route) =>
    route.fulfill({ status: 401, json: { error: 'Remote session required.', code: 'session_required' } }),
  );
  await expect(page.locator('[data-component="remote-auth-screen"]')).toBeVisible();
  await expect(launchScreen(page)).toHaveCount(0);
  expect(polls.at(-1)).toBe('?after=4&wait_ms=20000');
});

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
  // The start reached the server wait; the bridge names its real phase there (HS2-BMZV1D). The test
  // host's server is already up, so its own answer would be idle: script the waiting phase (HS2-EVNG66).
  await page.route('**/__hotsheet/server-start*', (route) => {
    const after = new URL(route.request().url()).searchParams.get('after');
    // Held like a real long poll after the first answer, until the page aborts it.
    return after === null ? route.fulfill({ json: { revision: 1, phase: 'starting' } }) : new Promise<void>(() => {});
  });
  const session = await hold(page, '**/__hotsheet/remote-auth/me');
  await page.goto('/');
  await session.requested;
  await expect(launchScreen(page)).toHaveAttribute(
    'data-launch-phase',
    /^(?:server|finding|starting|joining|connecting)$/u,
  );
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

test('HS2-R6WQ64 a start screen wait names the entry module whose load was aborted', async ({ page }) => {
  // A host network change aborts the entry load the same way, with net::ERR_NETWORK_CHANGED, which
  // Playwright cannot synthesize; any aborted load reaches the console as "Failed to load resource".
  await page.route('**/src/main.tsx*', (route) => route.abort('connectionfailed'));
  await page.goto('/');
  await expect(page.getByRole('alert')).toHaveAttribute('data-launch-phase', 'failed');
  const failure = await waitForStartScreen(page, 500).then(
    () => undefined,
    (error: unknown) => error,
  );
  expect(failure).toBeInstanceOf(Error);
  const message = (failure as Error).message;
  expect(message).toContain('launch phase: failed');
  expect(message).toContain('launch failure: Could not load /src/main.tsx');
  expect(message).toMatch(/ {2}- error: Failed to load resource: net::ERR_\w+ @ \/src\/main\.tsx/u);
  expect(message).not.toContain('host network change');
});

test('HS2-TV2DBE an app shell wait names the boot failure that kept the shell away', async ({ page }) => {
  // The windows-arm64 Workspace Grid attempt failed this way: a module load in the entry graph failed,
  // and a bare app-shell wait recorded only the fallback text.
  await page.route('**/src/main.tsx*', (route) => route.abort('connectionfailed'));
  await page.goto('/');
  await expect(page.getByRole('alert')).toHaveAttribute('data-launch-phase', 'failed');
  const failure = await waitForAppShell(page, 500).then(
    () => undefined,
    (error: unknown) => error,
  );
  expect(failure).toBeInstanceOf(Error);
  const message = (failure as Error).message;
  expect(message).toContain('The app shell did not appear within 500 ms (HS2-C10P75)');
  expect(message).toContain('launch failure: Could not load /src/main.tsx');
  expect(message).toMatch(/ {2}- error: Failed to load resource: net::ERR_\w+ @ \/src\/main\.tsx/u);
});
