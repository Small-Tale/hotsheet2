import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

const execute = promisify(execFile);

/**
 * HS2-N3QBVG: App Settings › Features shows the machine's saved choices, including after the page
 * reloads (a rebuild) and when the settings read answers only after the page has rendered.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;

async function open(page: Page, server: Server, hold?: Promise<void>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url()),
      path = incoming.pathname.slice(apiPath.length);
    if (hold && path === '/feature-settings' && route.request().method() === 'GET') await hold;
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
}

async function showFeatures(page: Page) {
  await page.getByLabel('Settings View').click();
  await page.getByRole('navigation', { name: 'App Settings' }).getByRole('button', { name: 'Features' }).click();
  return page.locator('[data-settings-category="features"]');
}

test('HS2-N3QBVG Features shows saved choices on open, after a reload, and after a late read', async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 1100 });
  const server = await realTicketServer({
    features: 'defaults',
    // HS2-62GQ9X: save the machine choices before starting the server that will read them.
    seed: async ({ cli, env, root }) => {
      for (const setting of ['features.drive', 'features.ai-chat'])
        await execute(cli, ['settings', 'set', setting, 'on'], { cwd: root, env });
    },
  });
  try {
    let release!: () => void;
    const hold = new Promise<void>((resolve) => {
      release = resolve;
    });
    await open(page, server, hold);
    console.log('STEP', "await page.goto('/');");
    await page.goto('/');
    await openMockedProject(page);
    const features = await showFeatures(page);
    const drive = features.getByRole('switch', { name: 'Drive with AI' }),
      chat = features.locator('[data-feature-row="ai-chat"] input[role="switch"]');
    await expect(drive).toBeVisible();
    // The read answers after the page rendered with the registered defaults.
    release();
    await expect(drive).toBeChecked();
    await expect(chat).toBeChecked();
    // A reload while on the Features page (a rebuild reloads the client).
    await page.reload();
    const again = await showFeatures(page);
    await expect(again.getByRole('switch', { name: 'Drive with AI' })).toBeChecked();
    await expect(again.locator('[data-feature-row="ai-chat"] input[role="switch"]')).toBeChecked();
  } finally {
    // Stop proxying without waiting on route invocations: a poll the page cancels mid-proxy
    // leaves one Playwright never settles (HS2-4GR8VH).
    await server.stop(page);
  }
});

test('HS2-76HTJ0 Features toasts saves and keeps a refused switch at its confirmed value', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1100 });
  const server = await realTicketServer({ features: 'defaults' });
  try {
    await open(page, server);
    let refuse = true;
    await page.route(
      (url) => url.pathname.endsWith('/feature-settings'),
      async (route) => {
        if (refuse && route.request().method() === 'PUT') {
          refuse = false;
          await route.fulfill({ status: 403, json: { error: 'settings are read-only' } });
        } else {
          await route.fallback();
        }
      },
    );
    await page.goto('/');
    await openMockedProject(page);
    const features = await showFeatures(page);
    const drive = features.getByRole('switch', { name: 'Drive with AI' }),
      toast = page.locator('[data-app-toast]'),
      refusal = features.getByRole('alert');
    await expect(drive).not.toBeChecked();

    await page.setViewportSize({ width: 820, height: 900 });
    await drive.click();
    await expect(toast).toHaveText('Could not enable Drive with AI. settings are read-only');
    await expect(drive).not.toBeChecked();
    await expect(refusal).toHaveText('settings are read-only');
    await page.screenshot({
      path: test.info().outputPath('hs2-76htj0-features-refused-medium.png'),
      animations: 'disabled',
    });

    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
    await expect(toast).toHaveCount(0);
    await page.setViewportSize({ width: 390, height: 900 });
    await refusal.scrollIntoViewIfNeeded();
    await expect(refusal).toHaveText('settings are read-only');
    await page.screenshot({ path: test.info().outputPath('hs2-76htj0-features-refused-phone.png') });

    await page.setViewportSize({ width: 1440, height: 1100 });
    await drive.check();
    await expect(toast).toHaveText('Drive with AI enabled.');
    await expect(drive).toBeChecked();
    await expect(refusal).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath('hs2-76htj0-features-enabled-wide.png'),
      animations: 'disabled',
    });

    await features.getByRole('button', { name: 'Restore Defaults' }).click();
    await expect(toast).toHaveText('Feature defaults restored.');
    await expect(drive).not.toBeChecked();
  } finally {
    // Stop proxying without waiting on route invocations: a poll the page cancels mid-proxy
    // leaves one Playwright never settles (HS2-4GR8VH).
    await server.stop(page);
  }
});

for (const later of ['AI chat', 'Restore Defaults'] as const) {
  test(`HS2-76HTJ0 keeps a refused switch truthful after ${later} saves`, async ({ page }) => {
    const server = await realTicketServer({ features: 'defaults' });
    let release!: () => void;
    let observed!: () => void;
    const hold = new Promise<void>((resolve) => {
      release = resolve;
    });
    const firstWrite = new Promise<void>((resolve) => {
      observed = resolve;
    });
    try {
      await open(page, server);
      await page.route(
        (url) => url.pathname.endsWith('/feature-settings'),
        async (route) => {
          if (route.request().method() === 'PUT' && route.request().postDataJSON().drive === true) {
            observed();
            await hold;
            await route.fulfill({ status: 403, json: { error: 'Drive save refused' } });
          } else {
            await route.fallback();
          }
        },
      );
      await page.goto('/');
      await openMockedProject(page);
      const features = await showFeatures(page);
      const drive = features.getByRole('switch', { name: 'Drive with AI' });
      const chat = features.getByRole('switch', { name: 'AI chat' });
      const toast = page.locator('[data-app-toast]');
      await expect(drive).not.toBeChecked();
      await drive.check();
      await firstWrite;

      const expected = later === 'AI chat' ? 'AI chat enabled.' : 'Feature defaults restored.';
      if (later === 'AI chat') {
        await chat.check();
      } else {
        await features.getByRole('button', { name: 'Restore Defaults' }).click();
      }
      await expect(toast).toHaveText(expected);
      if (later === 'Restore Defaults') await expect(drive).not.toBeChecked();
      const refused = page.waitForResponse(
        (response) => response.url().endsWith('/feature-settings') && response.status() === 403,
        { timeout: 8_000 },
      );
      release();
      await refused;
      await expect(drive).not.toBeChecked();
      if (later === 'AI chat') await expect(chat).toBeChecked();
      await expect(toast).toHaveText(expected);
    } finally {
      release();
      await server.stop(page);
    }
  });
}
