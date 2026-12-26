import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

test('HS2-QFCZFM shows a remote push from another machine after an explicit Refresh, without polling', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  const elsewhere = mkdtempSync(join(tmpdir(), 'hs2-qfczfm-'));
  try {
    const env = withoutGitRepositoryEnv(server.env);
    const git = (cwd: string, ...args: string[]) =>
      execFileSync(
        'git',
        [
          '-c',
          'user.name=Hot Sheet Test',
          '-c',
          'user.email=test@example.invalid',
          '-c',
          'commit.gpgsign=false',
          ...args,
        ],
        { cwd, env, encoding: 'utf8' },
      ).trim();
    const remote = join(elsewhere, 'remote.git'),
      other = join(elsewhere, 'other');
    git(elsewhere, 'init', '-q', '--bare', '-b', 'main', remote);
    git(server.root, 'init', '-q', '-b', 'main');
    git(server.root, 'commit', '-q', '--allow-empty', '-m', 'Seed repository');
    git(server.root, 'remote', 'add', 'origin', remote);
    git(server.root, 'push', '-q', '-u', 'origin', 'main');
    git(elsewhere, 'clone', '-q', remote, other);

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const freshnessChecks: string[] = [];
    // No change stream: every update below comes from the explicit Refresh, not a push or a timer.
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Freshness', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      if (incoming.pathname.endsWith('/repository/freshness')) freshnessChecks.push(route.request().method());
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);

    await page.getByRole('button', { name: /^Repository status for/ }).click();
    const repository = page.locator('#repository-status-popover');
    const row = repository.locator('[data-remote-freshness]');
    const refresh = repository.getByRole('button', { name: 'Refresh repository status' });
    await refresh.click();
    await expect(row).toHaveAttribute('data-remote-freshness', 'current');
    await expect(row).toContainText('Matches last fetch');
    await expect(row).toContainText(/Checked \S/);
    expect(freshnessChecks).toEqual(['POST']);

    const pushed = (() => {
      git(other, 'commit', '-q', '--allow-empty', '-m', 'Pushed from another machine');
      git(other, 'push', '-q', 'origin', 'main');
      return git(other, 'rev-parse', 'HEAD');
    })();
    const tracking = git(server.root, 'rev-parse', 'refs/remotes/origin/main');
    await refresh.click();
    await expect(row).toHaveAttribute('data-remote-freshness', 'changed');
    await expect(row).toContainText('Changed since last fetch');
    // Local ahead/behind stay as last fetched: the check moved no ref and fetched nothing.
    expect(git(server.root, 'rev-parse', 'refs/remotes/origin/main')).toBe(tracking);
    expect(() => git(server.root, 'cat-file', '-e', pushed), 'ls-remote downloaded no object').toThrow();
    expect(freshnessChecks).toEqual(['POST', 'POST']);

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['narrow', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await expect(row).toBeVisible();
        await page.screenshot({
          path: testInfo.outputPath(`repository-freshness-${scheme}-${label}.png`),
          animations: 'disabled',
        });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // An explicit fetch brings the tip in; the next Refresh reads current.
    git(server.root, 'fetch', '-q', 'origin');
    await refresh.click();
    await expect(row).toHaveAttribute('data-remote-freshness', 'current');

    // Offline: the row keeps the last success time and shows the failure.
    git(server.root, 'remote', 'set-url', 'origin', join(elsewhere, 'missing.git'));
    await refresh.click();
    await expect(row).toHaveAttribute('data-remote-freshness', 'unknown');
    await expect(row).toContainText('Check failed, last reached');
    await page.screenshot({ path: testInfo.outputPath('repository-freshness-unknown.png'), animations: 'disabled' });

    // One check per explicit Refresh and none otherwise: the client has no timer for it, and
    // the server checks on its own only once at open (repository_freshness_http.rs).
    expect(freshnessChecks).toEqual(['POST', 'POST', 'POST', 'POST']);
  } finally {
    await server.stop(page);
    rmSync(elsewhere, { recursive: true, force: true });
  }
});
