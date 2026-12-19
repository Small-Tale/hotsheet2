import { expect, type Route, test } from '@playwright/test';

import { proxyProjectRequest } from '../src/project-bridge';
import type { DesktopRemoteServer } from '../src/remote-projects/client';
import type { CredentialAccessUpdate } from '../src/remote-projects/credential-access';
import { remoteProjectId } from '../src/remote-projects/identity';
import { defined } from '../src/test-defined';
import { routeProjectChangeSocket } from './real-ticket-server';
import { pairedStartupFixture } from './remote-startup-fixture';
import { waitForSettledMotion } from './settled-motion';

test('HS2-286111 names either Mac during restored startup and clears the Keychain status on open', async ({
  browserName,
  page,
}) => {
  test.setTimeout(120_000);
  const fixture = await pairedStartupFixture(1);
  const checkout = defined(fixture.checkouts[0]);
  const projectId = remoteProjectId(fixture.binding, checkout);
  const opens: Route[] = [];
  const statusReads: Route[] = [];
  const next = async (requests: Route[]) => {
    await expect.poll(() => requests.length).toBeGreaterThan(0);
    const request = requests.shift();
    if (!request) throw new Error('The expected startup request did not arrive.');
    return request;
  };
  const report = async (update: CredentialAccessUpdate) => {
    await (await next(statusReads)).fulfill({ json: update });
  };

  try {
    const servers = (await fixture.list()) as DesktopRemoteServer[];
    await page.route('**/__hotsheet/remotes', (route) =>
      route.fulfill({ json: servers.map((server) => ({ ...server, origin: 'https://studio.example.test' })) }),
    );
    await page.route('**/__hotsheet/remotes/selected-projects', (route) =>
      route.fulfill({ json: [{ binding_id: fixture.binding, checkout_id: checkout }] }),
    );
    await page.route(`**/__hotsheet/remotes/${fixture.binding}/checkouts`, async (route) => {
      await route.fulfill({ json: await fixture.registry() });
    });
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/projects\/[^/]+\/open$/, (route) => {
      opens.push(route);
    });
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/projects\/[^/]+\/credential-access(?:\?|$)/, (route) => {
      statusReads.push(route);
    });
    await page.route('**/__hotsheet/project-api/**', async (route) => {
      const request = route.request(),
        url = new URL(request.url()),
        parts = url.pathname.split('/'),
        path = `/${parts.slice(4).join('/')}${url.search}`;
      const response = await proxyProjectRequest(
        decodeURIComponent(defined(parts[3])),
        path,
        new Request(url, {
          method: request.method(),
          headers: request.headers(),
          ...(request.postData() ? { body: request.postData() } : {}),
        }),
      );
      await route.fulfill({
        status: response.status,
        headers: Object.fromEntries(response.headers),
        body: Buffer.from(await response.arrayBuffer()),
      });
    });
    await routeProjectChangeSocket(page, { ...fixture.peer, checkoutId: checkout }, encodeURIComponent(projectId));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    const placeholder = page.locator('[data-remote-project-placeholder]');
    await expect(placeholder.getByText('Connecting to the remote server…')).toBeVisible();
    const open = await next(opens);

    await report({ host: 'local', snapshot: { phase: 'waiting', revision: 1 } });
    await expect(placeholder.getByText('Check this Mac for a Keychain approval request.')).toBeVisible();
    await report({ host: 'peer', snapshot: { phase: 'waiting', revision: 7 } });
    await report({ host: 'local', snapshot: { phase: 'idle', revision: 2 } });
    const peer = placeholder.getByText('Check studio.example.test for a Keychain approval request.');
    await expect(peer).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [name, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['narrow', 390],
        ['wide-again', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await waitForSettledMotion(page);
        await expect(peer).toBeVisible();
        await page.screenshot({ path: `target/visual-captures/hs2-286111-${browserName}-${name}-${scheme}.png` });
      }
    }

    await report({ host: 'peer', snapshot: { phase: 'denied', revision: 8 } });
    await expect(placeholder.getByText('Keychain Access Declined')).toBeVisible();
    await expect(placeholder.getByText('Check Keychain access on studio.example.test.')).toBeVisible();
    const retry = placeholder.getByRole('button', { name: 'Retry now' });
    await expect(retry).toHaveCount(0);
    await open.fulfill({ status: 503, json: { error: 'Synthetic Keychain refusal' } });
    await expect(retry).toBeEnabled();
    await page.setViewportSize({ width: 390, height: 900 });
    await waitForSettledMotion(page);
    await page.screenshot({ path: `target/visual-captures/hs2-286111-${browserName}-denied-narrow-dark.png` });
    await page.setViewportSize({ width: 1440, height: 900 });
    await retry.click();
    const recovery = await next(opens);
    await report({ host: 'peer', snapshot: { phase: 'idle', revision: 10 } });
    await expect(placeholder.getByText('Keychain Access Declined')).toHaveCount(0);
    const reading = await next(statusReads);
    const stopped = page.waitForEvent('requestfailed', { predicate: (failed) => failed === reading.request() });
    const session = await fixture.open(checkout);
    await recovery.fulfill({ status: 201, json: { ...session, changeMuxPath: undefined } });
    await expect(placeholder).toHaveCount(0);
    await stopped;
    expect(statusReads).toHaveLength(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await fixture.close();
  }
});
