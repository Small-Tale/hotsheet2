import { execFile } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { TicketStoreSyncReport } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const run = promisify(execFile);

test('HS2-XJC62Z repairs a real divergence through the shell and preserves both histories', async ({
  page,
  browserName,
}) => {
  test.setTimeout(180_000);
  let resolveRemote = async () => {};
  let verifyHistory = async () => {};
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const gitEnv = withoutGitRepositoryEnv(env);
      const git = async (cwd: string, args: string[]) =>
        (await run('git', ['-C', cwd, ...args], { env: gitEnv })).stdout.trim();
      const remote = join(root, 'remote.git');
      const peer = join(root, 'peer');
      await mkdir(env.HOTSHEET_HOME!, { recursive: true });
      await writeFile(join(env.HOTSHEET_HOME!, 'settings.json'), JSON.stringify({ 'ticket_store_sync.ask_ai': 'off' }));
      await git(root, ['init', '--bare', '-q', remote]);
      await writeFile(join(store, 'shared.txt'), 'synthetic base\n');
      await git(store, ['add', '-A']);
      await git(store, ['commit', '-qm', 'synthetic base']);
      await git(store, ['remote', 'add', 'origin', remote]);
      await git(store, ['push', '-qu', 'origin', 'HEAD']);
      await git(root, ['clone', '-q', remote, peer]);
      await writeFile(join(store, 'shared.txt'), 'synthetic local\n');
      await git(store, ['add', 'shared.txt']);
      await git(store, ['commit', '-qm', 'synthetic local']);
      const local = await git(store, ['rev-parse', 'HEAD']);
      await writeFile(join(peer, 'shared.txt'), 'synthetic remote\n');
      await git(peer, ['add', 'shared.txt']);
      await git(peer, ['commit', '-qm', 'synthetic remote']);
      await git(peer, ['push', '-q']);
      // Exercise the actual headless route and retain its genuine unresolved conflict.
      await expect(run(cli, ['-C', store, 'sync', '--repair', '--json'], { env: gitEnv })).rejects.toMatchObject({
        code: 1,
      });
      const health = JSON.parse((await run(cli, ['-C', store, 'sync', '--status', '--json'], { env: gitEnv })).stdout);
      expect(health.merge_repair.outcome).toBe('conflict');
      resolveRemote = async () => {
        await writeFile(join(peer, 'shared.txt'), 'synthetic base\n');
        await git(peer, ['add', 'shared.txt']);
        await git(peer, ['commit', '-qm', 'resolve synthetic remote']);
        await git(peer, ['push', '-q']);
      };
      verifyHistory = async () => {
        const incoming = await git(peer, ['rev-parse', 'HEAD']);
        await git(store, ['merge-base', '--is-ancestor', local, 'HEAD']);
        await git(store, ['merge-base', '--is-ancestor', incoming, 'HEAD']);
        expect(await readFile(join(store, 'shared.txt'), 'utf8')).toBe('synthetic local\n');
        expect(await git(store, ['rev-parse', 'HEAD'])).toBe(await git(remote, ['rev-parse', 'HEAD']));
      };
    },
  });
  let releaseRequest = () => {};
  let holdRequest: Promise<void> | undefined;
  let mutations = 0;
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Synthetic Sync Repair',
          stores: [server.store],
          apiPath,
        },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const path = incoming.pathname.slice(apiPath.length);
      if (path.endsWith('/repository/sync') && route.request().method() === 'POST') {
        mutations += 1;
        await holdRequest;
      }
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1280, height: 844 });
    await page.goto('/');
    await openMockedProject(page);
    const banner = page.locator('[data-component="ticket-store-sync-banner"]');
    const repair = banner.getByRole('button', { name: 'Repair Sync', exact: true });
    await expect(repair).toBeVisible({ timeout: 30_000 });
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [pass, width] of [1280, 900, 390, 1280].entries()) {
        await page.setViewportSize({ width, height: 844 });
        await waitForSettledMotion(page);
        await expect(repair).toBeVisible();
        const box = await banner.boundingBox();
        expect(box && box.x >= 0 && box.x + box.width <= width + 1).toBeTruthy();
        await page.screenshot({
          path: `target/visual-captures/hs2-xjc62z-${browserName}-${colorScheme}-${pass}-${width}.png`,
        });
      }
    }
    holdRequest = new Promise<void>((resolve) => {
      releaseRequest = resolve;
    });
    await repair.click();
    await expect(repair).toBeDisabled();
    await expect(repair).toHaveAttribute('aria-busy', 'true');
    await page.screenshot({ path: `target/visual-captures/hs2-xjc62z-${browserName}-busy.png` });
    expect(mutations).toBeLessThanOrEqual(1);
    releaseRequest();
    await expect(repair).toBeEnabled({ timeout: 30_000 });
    await expect(banner).toContainText('not publishing');
    expect(mutations).toBe(1);
    await resolveRemote();
    await repair.focus();
    await expect(repair).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(banner).toHaveCount(0, { timeout: 30_000 });
    expect(mutations).toBe(2);
    await verifyHistory();
    const report = await server.request<TicketStoreSyncReport>(`/checkouts/${server.checkoutId}/repository/sync`);
    expect(report.stores[0]?.health.merge_repair?.outcome).toBe('merged');
    expect(report.stores[0]?.health.unpublished_commits).toBe(0);
  } finally {
    releaseRequest();
    await server.stop(page);
  }
});
