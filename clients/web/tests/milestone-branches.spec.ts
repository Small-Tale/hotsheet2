import { execFileSync } from 'node:child_process';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { FullTicket } from '../src/api';
import { openMilestoneSettings } from './milestone-settings-entry';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

test('HS2-6E0H3X searches reachable branch work and displays milestone integration evidence', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const git = (...args: string[]) =>
      execFileSync('git', args, {
        cwd: server.root,
        env: withoutGitRepositoryEnv(server.env),
        encoding: 'utf8',
      }).trim();
    git('init', '-q', '-b', 'main');
    git('commit', '-q', '--allow-empty', '-m', 'Seed release repository');
    const initial = git('rev-parse', 'HEAD');
    git('update-ref', 'refs/remotes/origin/main', initial);
    git('symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/main');

    const checkout = `/checkouts/${server.checkoutId}`;
    const milestone = await server.request<{ milestone: { id: string } }>(`${checkout}/milestones`, 'POST', {
      title: 'Release 1',
      integration_branch: 'release/stable',
    });
    const implementation = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Prepare release package',
      category: 'task',
      milestone: milestone.milestone.id,
    });
    const unrelated = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Separate feature work',
      category: 'task',
    });
    const tree = git('rev-parse', 'HEAD^{tree}');
    const release = git('commit-tree', tree, '-p', initial, '-m', `${implementation.slug} Package binaries`);
    git('update-ref', 'refs/heads/release/stable', release);

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Release', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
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

    const row = (slug: string) =>
      page.locator(`:is([data-component="ticket-list"], [data-component="ticket-board"]) [data-ticket-slug="${slug}"]`);
    await expect(row(unrelated.slug)).toBeVisible();
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    await search.fill('branch:release/stable ');
    await expect(
      page.locator('[data-component="search-field-token"][data-token-value="branch:release/stable"]'),
    ).toBeVisible();
    await expect(row(implementation.slug)).toBeVisible();
    await expect(row(unrelated.slug)).toHaveCount(0);
    await page.getByRole('button', { name: 'Clear search' }).click();

    await openMilestoneSettings(page);
    await page.locator(`[data-settings-card-id="${milestone.milestone.id}"]`).click();
    await expect(page.getByText('Integration branch: release/stable')).toBeVisible();
    await page.getByRole('button', { name: 'Edit Milestone…', exact: true }).click();
    const editor = page.getByRole('dialog', { name: 'Edit Milestone' });
    const branch = editor.getByLabel('Integration Branch (Optional)', { exact: true });
    await expect(branch).toHaveValue('release/stable');
    await branch.fill('release/candidate');
    await editor.getByRole('button', { name: 'Save Changes' }).click();
    await expect(page.getByText('Integration branch: release/candidate')).toBeVisible();

    // The repository summary is in the project sidebar, which Settings replaces (HS2-5528EM).
    await page.getByRole('button', { name: 'List View', exact: true }).click();
    await page.getByRole('button', { name: /^Repository status for/ }).click();
    const repository = page.locator('#repository-status-popover');
    await repository.getByRole('button', { name: /^Commits/ }).click();
    const filter = repository.getByRole('combobox', { name: 'Milestone' });
    await filter.click();
    await page.getByRole('option', { name: 'Release 1 · release/candidate' }).click();
    const report = repository.locator(`[data-milestone-commit="${release}"]`);
    await expect(report).toContainText('Unmerged');
    await expect(repository.getByText('Default branch: origin/main')).toBeVisible();

    git('update-ref', 'refs/remotes/origin/main', release);
    await repository.getByRole('button', { name: /Refresh/ }).click();
    await expect(report.getByText('Merged', { exact: true })).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['phone', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await expect(report).toBeVisible();
        await page.screenshot({
          path: testInfo.outputPath(`milestone-commits-${scheme}-${label}.png`),
          animations: 'disabled',
        });
      }
    }
    await filter.click();
    await page.getByRole('option', { name: 'All Commits' }).click();
    await expect(report).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});
