import { execFile } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { expect, type Page, test } from '@playwright/test';

import {
  type ProcessRunner,
  type ProjectSetupRefreshResult,
  refreshLocalProjectSetup,
  refreshProjectSetupOnOpen,
} from '../src/project-bridge';
import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

// HS2-DXTJ51: one refused AI-tool config shows once. The bridge's own `setup --refresh` and the
// server's project-open refresh (HS2-52X9PN) both meet the same unreadable file; the inbox warning
// is its one surface, so the bridge raises no setup banner for it.

const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  note_edit: true,
  note_delete: true,
  attachments: true,
  assignment: true,
  review_requests: true,
  dependencies: true,
  up_next: true,
  close_reasons: true,
  claims: true,
  atomic_batch: true,
  not_working_report: true,
  offline_mutation: true,
  history: true,
  watch: true,
  provider_idempotency: true,
  query_fields: [],
};
const BROKEN_CONFIG = '{ "mcp": { broken\n';

/** Run the isolated fixture CLI the way the bridge's runner does: stdout on success, stderr as the error. */
function fixtureRunner(env: NodeJS.ProcessEnv, failures: string[]): ProcessRunner {
  return (_command, args, cwd) =>
    new Promise((resolveRun, reject) => {
      execFile(env.HOTSHEET_TEST_FIXTURE_CLI ?? '', args, { cwd, env }, (error, stdout, stderr) => {
        if (!error) {
          resolveRun(stdout);
          return;
        }
        const failure = new Error(stderr.trim() || error.message);
        failures.push(failure.message);
        reject(failure);
      });
    });
}

async function mockBridgeProject(
  page: Page,
  bridgeOpen: Record<string, unknown>,
  server: { url: string; secret: string; checkoutId: string },
) {
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({ status: 201, json: bridgeOpen });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
    if (path === '/__hotsheet/project-api/demo/notifications') {
      const query = new URLSearchParams(url.search);
      query.set('checkout', server.checkoutId);
      const response = await proxyFetch(route, {
        url: `${server.url}/notifications?${query}`,
        headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      return route.fulfill({ response });
    }
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({
        json: {
          items: [],
          counts: {
            total: 0,
            queued: 0,
            backlog: 0,
            archive: 0,
            trash: 0,
            open: 0,
            up_next: 0,
            active: 0,
            started: 0,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/views')) return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
}

test('shows a refused AI-tool config once, in the inbox and not as a setup banner (HS2-DXTJ51)', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({
    seed: async ({ cli, root, store, env }) => {
      // A managed OpenCode config that later becomes unreadable: refresh must refuse it.
      await new Promise<void>((resolveSetup, reject) => {
        execFile(
          cli,
          ['-C', store, 'setup', 'opencode', '--project', root],
          { cwd: root, env },
          (error, _out, stderr) => {
            if (error) reject(new Error(stderr || error.message));
            else resolveSetup();
          },
        );
      });
      await writeFile(resolve(root, 'opencode.json'), BROKEN_CONFIG);
    },
  });
  try {
    // The bridge's open-time refresh through the real fixture CLI: refused, but no banner.
    const failures: string[] = [];
    const runner = fixtureRunner({ ...server.env, HOTSHEET_TEST_FIXTURE_CLI: server.cli }, failures);
    const bridge: ProjectSetupRefreshResult = await refreshProjectSetupOnOpen(
      server.root,
      server.store,
      (root, store) => refreshLocalProjectSetup(root, store, runner),
    );
    expect(failures).toHaveLength(1);
    expect(failures[0]).toContain('opencode.json');
    expect(failures[0]).toContain('Hot Sheet left the file unchanged.');
    expect(bridge).toEqual({});
    expect(await readFile(resolve(server.root, 'opencode.json'), 'utf8')).toBe(BROKEN_CONFIG);

    // The server's project-open refresh holds the refused tool and publishes the inbox warning.
    await server.request('/projects/open', 'POST', { root: server.root, stores: [server.store] });
    await expect
      .poll(
        async () =>
          (
            await server.request<{ message: string }[]>(
              `/notifications?checkout=${encodeURIComponent(server.checkoutId)}`,
            )
          ).filter((item) => item.message.includes('opencode.json')).length,
        { timeout: 60_000 },
      )
      .toBe(1);

    const bridgeOpen = {
      id: 'demo',
      root: '/work/demo',
      name: 'Demo',
      stores: ['/work/demo.hs2'],
      apiPath: '/__hotsheet/project-api/demo',
      needsTicketSetup: false,
      needsHs1Migration: false,
      hs1ImportCompleted: false,
      hs1CleanupEligible: false,
      ...(bridge.warning ? { setupWarning: bridge.warning } : {}),
    };
    await mockBridgeProject(page, bridgeOpen, server);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Notifications View' }).click();
    const center = page.locator('[data-component="notification-center"]'),
      refusal = center.getByText(/opencode\.json/u),
      banner = page.locator('[data-component="project-setup-warning-banner"]');
    await expect(refusal).toHaveCount(1);
    await expect(refusal).toContainText('Hot Sheet left the file unchanged');
    await expect(banner).toHaveCount(0);
    for (const [label, width, height, scheme] of [
      ['wide', 1440, 900, 'light'],
      ['medium', 900, 800, 'light'],
      ['narrow', 390, 844, 'light'],
      ['wide-again', 1440, 900, 'light'],
      ['wide-dark', 1440, 900, 'dark'],
      ['narrow-dark', 390, 844, 'dark'],
    ] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width, height });
      await expect(refusal).toBeInViewport();
      await expect(refusal).toHaveCount(1);
      await expect(banner).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await page.screenshot({ path: testInfo.outputPath(`hs2-dxtj51-${label}.png`), animations: 'disabled' });
    }
  } finally {
    await server.stop(page);
  }
});
