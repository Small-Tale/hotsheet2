import { once } from 'node:events';
import { mkdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';

import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

// HS2-T0ENZG: a bound GitHub connection's process claim shows in the list, the column view and the
// inspector with the same claim indicator and notice a Markdown ticket uses. The real server reads it
// from a real `local` claim backend bound in the isolated home, and the release reaches the page by the
// `process_claim_changed` event, without a reload. Synthetic issues, workers and labels only.
const source = { id: 'github-claims-fixture', provider: 'github', locator: 'acme/claims-fixture' };
const claimedTitle = 'Synthetic provider issue a session is working on';
const freeTitle = 'Synthetic provider issue nobody holds';

async function fakeIssues() {
  const issues = [
    { number: 1, title: freeTitle, body: 'Synthetic body one' },
    { number: 2, title: claimedTitle, body: 'Synthetic body two' },
  ].map((issue) => ({
    ...issue,
    state: 'open',
    created_at: '2026-12-18T00:00:00Z',
    updated_at: '2026-12-18T00:01:00Z',
    labels: [{ name: 'category:feature' }],
    assignees: [],
    html_url: `https://github.example.test/${source.locator}/issues/${issue.number}`,
  }));
  const repo = `/repos/${source.locator}/issues`;
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? '/', 'http://fixture.invalid');
    const json = (value: unknown) =>
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    if (request.method !== 'GET') return void response.writeHead(404).end();
    if (url.pathname === repo) return json(issues);
    const one = new RegExp(`^${repo}/(\\d+)$`).exec(url.pathname);
    const issue = one && issues.find((item) => String(item.number) === one[1]);
    if (issue) return json(issue);
    if (/\/(comments|events|timeline)$/.test(url.pathname)) return json([]);
    response.writeHead(404).end();
  });
  await once(server.listen(0, '127.0.0.1'), 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('GitHub fixture did not bind a TCP port');
  return {
    url: `http://127.0.0.1:${address.port}`,
    close: () =>
      new Promise<void>((resolve, reject) => {
        server.close((error) => {
          if (error) reject(error);
          else resolve();
        });
      }),
  };
}

async function settle(page: Page) {
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-T0ENZG shows a bound provider process-claim holder in the list, columns and inspector', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const github = await fakeIssues();
  try {
    const server = await realTicketServer({
      env: { HOTSHEET_API_KEY_GITHUB_CLAIMS_FIXTURE: 'synthetic-token' },
      seed: async ({ env }) => {
        const home = env.HOTSHEET_HOME;
        if (!home) throw new Error('Missing isolated fixture home');
        await mkdir(home, { recursive: true });
        await writeFile(
          join(home, 'providers.json'),
          JSON.stringify({
            connections: [{ ...source, settings: { api_base: github.url, credential: { secret: source.id } } }],
          }),
        );
      },
    });
    try {
      const checkoutPath = `/checkouts/${server.checkoutId}`;
      await server.request(`${checkoutPath}/sources/${source.id}`, 'PUT', source);
      // Bind the connection to a `local` claim backend through the Project Settings routes.
      const backends = `${checkoutPath}/resource-claim-backends`;
      await server.request(`${backends}/configurations/fixture-local?scope=project`, 'PUT', {
        kind: 'local',
        settings: {},
        credential: false,
      });
      await server.request(`${backends}/sources/${source.id}?scope=project`, 'PUT', {
        configuration: 'fixture-local',
      });
      const claimPath = `${checkoutPath}/providers/${source.id}/tickets/2/process-claim`;
      await server.request(`${claimPath}/claim`, 'POST', {
        worker: 'synthetic-worker-a',
        label: 'Session A',
        lease_minutes: 60,
      });

      const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
      await page.routeWebSocket(/.*/, (route) => void route.close());
      // HS2-SEZK6F: the project's change sockets reach the real server; every other socket stays closed.
      await routeProjectChangeSocket(page, server, server.checkoutId);
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: { id: server.checkoutId, root: server.root, name: 'Synthetic claims', stores: [server.store], apiPath },
        }),
      );
      await page.route(`**${apiPath}/**`, async (route) => {
        const incoming = new URL(route.request().url());
        const path = incoming.pathname.slice(apiPath.length);
        const target = path === '/tickets' ? `${checkoutPath}${path}` : path;
        const response = await proxyFetch(route, {
          url: `${server.url}${target}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      });
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto('/');
      await openMockedProject(page);

      const row = (title: string) =>
        page.locator('[data-action="select-ticket-row"]').filter({ has: page.getByText(title, { exact: true }) });
      const holder = (title: string) => row(title).getByLabel('Session A is actively working on this ticket');
      await expect(row(freeTitle)).toBeVisible();
      await expect(holder(claimedTitle)).toHaveCount(1);
      await expect(row(freeTitle).getByLabel(/is actively working on this ticket/)).toHaveCount(0);
      // An exclusive confirmed claim is neither provisional nor lost.
      await expect(row(claimedTitle).locator('[data-claim-standing]')).toHaveCount(0);

      const notice = page.locator('#app-right-rail [data-component="live-claim-notice"]');
      await row(claimedTitle).click();
      await expect(notice).toContainText('Session A is working on this.');
      await expect(notice).not.toHaveAttribute('data-claim-standing');

      for (const colorScheme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme });
        for (const [label, width, height] of [
          ['wide', 1440, 900],
          ['medium', 800, 900],
          ['phone', 390, 844],
          ['returned-wide', 1440, 900],
        ] as const) {
          await page.setViewportSize({ width, height });
          await settle(page);
          if (width > 800) await expect(holder(claimedTitle)).toBeVisible();
          await page.screenshot({
            path: testInfo.outputPath(`hs2-t0enzg-list-${colorScheme}-${label}.png`),
            animations: 'disabled',
          });
        }
      }
      await page.emulateMedia({ colorScheme: 'light' });
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.getByRole('button', { name: 'Columns View', exact: true }).click();
      const card = page
        .locator('[data-component="ticket-board-column"] [data-action="select-ticket-row"]')
        .filter({ has: page.getByText(claimedTitle, { exact: true }) });
      await expect(card.getByLabel('Session A is actively working on this ticket')).toHaveCount(1);
      await settle(page);
      await page.screenshot({ path: testInfo.outputPath('hs2-t0enzg-columns-wide.png'), animations: 'disabled' });

      // Released elsewhere: the change event clears the indicator and the notice without a reload.
      await server.request(`${claimPath}/release`, 'POST', { worker: 'synthetic-worker-a' });
      await expect(card.getByLabel(/is actively working on this ticket/)).toHaveCount(0);
      await page.getByRole('button', { name: 'List View', exact: true }).click();
      await expect(row(claimedTitle)).toBeVisible();
      await expect(holder(claimedTitle)).toHaveCount(0);
      await row(claimedTitle).click();
      await expect(notice).toHaveCount(0);

      // Claimed again by another session: the new holder shows on the same event path.
      await server.request(`${claimPath}/claim`, 'POST', {
        worker: 'synthetic-worker-b',
        label: 'Session B',
        lease_minutes: 60,
      });
      await expect(row(claimedTitle).getByLabel('Session B is actively working on this ticket')).toHaveCount(1);
      await expect(notice).toContainText('Session B is working on this.');
    } finally {
      await server.stop(page);
    }
  } finally {
    await github.close();
  }
});
