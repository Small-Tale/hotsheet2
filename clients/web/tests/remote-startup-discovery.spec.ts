import { expect, test } from '@playwright/test';

import { proxyProjectRequest } from '../src/project-bridge';
import { remoteProjectId } from '../src/remote-projects/identity';
import { defined } from '../src/test-defined';
import { routeProjectChangeSocket } from './real-ticket-server';
import { pairedStartupFixture } from './remote-startup-fixture';
import { waitForSettledMotion } from './settled-motion';

test('HS2-XYNRBG restores five saved tabs on one paired host', async ({ page }) => {
  test.setTimeout(120_000);
  const fixture = await pairedStartupFixture();
  const opened: string[] = [];
  try {
    const servers = await fixture.list();
    await page.route('**/__hotsheet/remotes', (route) => route.fulfill({ json: servers }));
    await page.route('**/__hotsheet/remotes/selected-projects', (route) =>
      route.fulfill({
        json: fixture.checkouts.map((checkout_id) => ({ binding_id: fixture.binding, checkout_id })),
      }),
    );
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/projects\/[^/]+\/open$/, async (route) => {
      const checkout = decodeURIComponent(new URL(route.request().url()).pathname.split('/').at(-2)!);
      const session = await fixture.open(checkout);
      opened.push(session.id);
      await route.fulfill({
        status: 201,
        json: {
          ...session,
          changeMuxPath: undefined,
          name: `Synthetic host · Project ${fixture.checkouts.indexOf(checkout) + 1}`,
          remoteHost: 'Synthetic host',
        },
      });
    });
    await page.route('**/__hotsheet/project-api/**', async (route) => {
      const url = new URL(route.request().url());
      const parts = url.pathname.split('/');
      const id = decodeURIComponent(defined(parts[3]));
      const path = `/${parts.slice(4).join('/')}${url.search}`;
      const response = await proxyProjectRequest(
        id,
        path,
        new Request(url, {
          method: route.request().method(),
          headers: route.request().headers(),
          ...(route.request().postData() ? { body: route.request().postData() } : {}),
        }),
      );
      await route.fulfill({
        status: response.status,
        headers: Object.fromEntries(response.headers),
        body: Buffer.from(await response.arrayBuffer()),
      });
    });
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    for (const checkout of fixture.checkouts)
      await routeProjectChangeSocket(
        page,
        { ...fixture.peer, checkoutId: checkout },
        encodeURIComponent(remoteProjectId(fixture.binding, checkout)),
      );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect.poll(() => opened.length).toBe(5);
    expect(fixture.discoveries()).toBe(1);
    for (const checkout of fixture.checkouts) expect(opened).toContain(remoteProjectId(fixture.binding, checkout));
    await expect(page.locator('[data-remote-project-placeholder]')).toHaveCount(0);
    await expect(page.getByRole('tab', { name: /^Synthetic host · Project / })).toHaveCount(5);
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
        await expect(page.locator('[data-remote-project-placeholder]')).toHaveCount(0);
        await page.screenshot({ path: `target/visual-captures/hs2-xynrbg-${name}-${scheme}.png` });
      }
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await fixture.close();
  }
});
