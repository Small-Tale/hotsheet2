import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

const execute = promisify(execFile);

/**
 * HS2-F27PB6: a worker's branch and worktree on its Workers card, and the scoped Git status dialog it
 * opens. One real server; every worker registers through the real CLI from its own working directory.
 * One registers from a linked worktree of the project, one from a foreign repository whose path must
 * never reach the browser. Synthetic repositories and ids only.
 */
test('HS2-F27PB6 a worker card shows its validated worktree and opens its scoped Git status', async ({ page }) => {
  test.setTimeout(180_000);
  let foreignPath = '';
  const server = await realTicketServer({
    // The Workers view is a default-off experimental area (HS2-06BG7M); this spec turns it on.
    features: 'all',
    canonicalRoot: true,
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env);
      const git = (cwd: string, ...args: string[]) => execute('git', args, { cwd, env: cleanEnv });
      await git(root, 'init', '-q', '-b', 'main');
      await git(root, 'commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      const worktree = resolve(dirname(root), 'project-feature');
      await git(root, 'worktree', 'add', '-q', '-b', 'synthetic/feature', worktree);
      await git(worktree, 'commit', '-q', '--allow-empty', '-m', 'Synthetic feature');
      await writeFile(resolve(worktree, 'synthetic-new.txt'), 'synthetic\n');
      const foreign = resolve(dirname(root), 'foreign-repository');
      foreignPath = foreign;
      await mkdir(foreign);
      await git(foreign, 'init', '-q', '-b', 'main');
      const pool = (cwd: string, ...args: string[]) =>
        execute(cli, ['-C', store, 'coordination', '--project', root, ...args], { cwd, env: cleanEnv });
      await pool(root, 'setup');
      for (const [id, cwd] of [
        ['synthetic-linked', worktree],
        ['synthetic-foreign', foreign],
      ] as const)
        await pool(
          cwd,
          'register',
          '--role',
          'worker',
          '--id',
          id,
          '--session',
          `${id}-s`,
          '--route',
          'human',
          '--lease-seconds',
          '3600',
        );
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const bodies: string[] = [];
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Workers', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const path = incoming.pathname.slice(apiPath.length);
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        if (path.includes('/workers')) bodies.push(await response.text());
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();

    const linked = page.locator('[data-worker-id="synthetic-linked"] button[data-action="open-worker-git-status"]');
    await expect(linked).toBeVisible({ timeout: 30_000 });
    await expect(linked).toHaveAttribute('data-worker-location', 'checkout');
    await expect(linked).toContainText('synthetic/feature · project-feature');
    const foreign = page.locator('[data-worker-id="synthetic-foreign"] button[data-action="open-worker-git-status"]');
    await expect(foreign).toHaveAttribute('data-worker-location', 'unknown');
    await expect(foreign).toContainText('Location unknown');
    const lightColor = await linked.evaluate((element) => getComputedStyle(element).color);
    await page.screenshot({ path: test.info().outputPath('workers-location-wide-light.png') });

    // Keyboard: focus the control and press Enter; the dialog names the worker's checkout.
    await linked.focus();
    await page.keyboard.press('Enter');
    const dialog = page.locator('dialog[data-worker-git-status="synthetic-linked"]');
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute('data-location-state', 'checkout');
    await expect(dialog.locator('[data-worker-worktree="../project-feature"]')).toBeVisible();
    await expect(dialog.locator('[data-worker-change="synthetic-new.txt"]')).toContainText('Untracked');
    await expect(dialog.locator('[data-worker-default-branch]')).toContainText('main');
    await expect(dialog.locator('[data-worker-default-divergence]')).toContainText('1 / 0');
    await page.screenshot({ path: test.info().outputPath('worker-git-status-wide-light.png') });

    // Refresh re-reads; a file created meanwhile appears without reopening.
    await writeFile(resolve(dirname(server.root), 'project-feature', 'synthetic-second.txt'), 'synthetic\n');
    await dialog.locator('[data-action="refresh-worker-git-status"]').click();
    await expect(dialog.locator('[data-worker-change="synthetic-second.txt"]')).toBeVisible();

    // Escape closes; focus returns to the opener.
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect(linked).toBeFocused();

    // A foreign repository's dialog explains why nothing is read.
    await foreign.click();
    const refused = page.locator('dialog[data-worker-git-status="synthetic-foreign"]');
    await expect(refused).toBeVisible();
    await expect(refused).toContainText('could not be verified');
    await expect(refused.locator('[data-worker-changes]')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(refused).toHaveCount(0);

    // Dark scheme and a phone width: the card ellipsizes the folder, the dialog fills the screen.
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    await page.screenshot({ path: test.info().outputPath('workers-location-wide-dark.png') });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(linked).toBeVisible();
    const box = await linked.boundingBox();
    const column = await page.locator('[data-worker-column="synthetic-linked"]').boundingBox();
    expect(box && column && box.x + box.width <= column.x + column.width + 1).toBe(true);
    await linked.click();
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute('data-presentation', 'fullscreen');
    await page.screenshot({ path: test.info().outputPath('worker-git-status-narrow-dark.png') });
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect(linked).toBeFocused();
    await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
    await page.mouse.move(5, 800);
    // The scheme change transitions colors; capture once the control is back to its light color.
    await expect.poll(() => linked.evaluate((element) => getComputedStyle(element).color)).toBe(lightColor);
    await page.screenshot({ path: test.info().outputPath('workers-location-narrow-light.png') });
    // Back to wide: the card and its control recover.
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(linked).toContainText('synthetic/feature · project-feature');

    // No absolute path of either repository ever reached the browser.
    expect(bodies.length).toBeGreaterThan(0);
    for (const body of bodies) {
      expect(body).not.toContain(foreignPath);
      expect(body).not.toContain(dirname(server.root));
    }
  } finally {
    await server.stop(page);
  }
});
