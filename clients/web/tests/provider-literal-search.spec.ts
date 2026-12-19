import { once } from 'node:events';
import { mkdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

const source = { id: 'github-search-fixture', provider: 'github', locator: 'acme/search-fixture' };
const matchingTitle = 'Synthetic hotsheet provider record with a longer title for responsive search results';
const unrelatedTitle = 'Synthetic unrelated provider record';

async function fakeIssues() {
  const issues = [
    { number: 1, title: unrelatedTitle, body: 'HS-5 followed by 1234' },
    { number: 2, title: matchingTitle, body: 'Exact reference HS-12 東京' },
  ].map((issue) => ({
    ...issue,
    state: 'open',
    created_at: '2026-12-11T00:00:00Z',
    updated_at: '2026-12-11T00:01:00Z',
    labels: [{ name: 'category:bug' }],
    assignees: [],
    html_url: `https://github.example.test/${source.locator}/issues/${issue.number}`,
  }));
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? '/', 'http://fixture.invalid');
    if (request.method !== 'GET' || url.pathname !== `/repos/${source.locator}/issues`) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(issues));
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

test('HS2-ZXRWEP searches connected GitHub list fields through the real checkout', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const github = await fakeIssues();
  try {
    const server = await realTicketServer({
      env: { HOTSHEET_API_KEY_GITHUB_SEARCH_FIXTURE: 'synthetic-token' },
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
      const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
      await page.routeWebSocket(/.*/, (route) => void route.close());
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: {
            id: server.checkoutId,
            root: server.root,
            name: 'Synthetic provider search',
            stores: [server.store],
            apiPath,
          },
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
      const list = page.locator('[data-component="ticket-list"]');
      const match = list.getByText(matchingTitle, { exact: true });
      const decoy = list.getByText(unrelatedTitle, { exact: true });
      await expect(match).toBeVisible();
      await expect(decoy).toBeVisible();
      await page.getByRole('button', { name: 'Search tickets' }).click();
      const search = page.getByRole('searchbox', { name: 'Search tickets' });
      for (const needle of ['sheet', 'HS-12', '東京', 'type:bug AND sheet']) {
        const response = page.waitForResponse((response) => {
          const url = new URL(response.url());
          if (!url.pathname.endsWith('/tickets')) return false;
          const params = url.searchParams;
          if (['backlog', 'archive'].includes(params.get('collection') ?? '')) return false;
          return (
            params.get('text') === needle ||
            params.get('expr') === needle ||
            (needle === 'type:bug AND sheet' && params.get('category') === 'bug' && params.get('text') === 'sheet')
          );
        });
        await search.fill(needle);
        expect((await response).ok()).toBe(true);
        await expect(match).toBeVisible();
        await expect(decoy).toHaveCount(0);
        if (needle === 'sheet') {
          // HS2-VYDGSK: wait for search-specific counts, rather than reading the unfiltered badges.
          const views = page.getByRole('navigation', { name: 'Ticket Views' });
          for (const [view, count] of [
            ['Queue', '1'],
            ['Backlog', '0'],
            ['Archive', '0'],
          ]) {
            const badge = views
              .getByRole('button', { name: new RegExp(`^${view}`) })
              .locator('[data-search-count="true"]');
            await expect(badge).toHaveText(defined(count));
          }
          await page.emulateMedia({ colorScheme: 'dark' });
          await page.screenshot({
            path: testInfo.outputPath('hs2-vydgsk-dark-wide-sidebar.png'),
            animations: 'disabled',
          });
        }
      }
      await page.getByRole('button', { name: 'Clear search' }).click();
      await expect(decoy).toBeVisible();
      await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
      await expect(page.getByRole('navigation', { name: 'Ticket Views' })).toBeHidden();
      await page.getByRole('button', { name: 'Search tickets' }).click();
      await search.fill('sheet');
      await expect(decoy).toHaveCount(0);
      for (const colorScheme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme });
        for (const [label, width, height] of [
          ['wide', 1440, 900],
          ['medium', 800, 900],
          ['phone', 390, 844],
          ['returned-wide', 1440, 900],
        ] as const) {
          await page.setViewportSize({ width, height });
          await expect(match).toBeVisible();
          await expect(decoy).toHaveCount(0);
          await page.screenshot({
            path: testInfo.outputPath(`hs2-zxrwep-${colorScheme}-${label}.png`),
            animations: 'disabled',
          });
        }
      }
    } finally {
      await server.stop(page);
    }
  } finally {
    await github.close();
  }
});
