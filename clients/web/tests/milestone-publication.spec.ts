import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { projectScopedServerPath } from '../src/project-bridge';
import { idleLegacyChangePoll } from './legacy-change-poll-idle';
import { openMilestoneSettings } from './milestone-settings-entry';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, type RealTicketFixtureContext, realTicketServer } from './real-ticket-server';

function refusingCheckout({ root, env }: RealTicketFixtureContext): Promise<void> {
  const git = (...args: string[]) =>
    execFileSync('git', ['-C', root, ...args], { env: withoutGitRepositoryEnv(env), stdio: 'pipe' });
  git('init', '-q', '-b', 'main');
  const hooks = join(root, '.git', 'milestone-test-hooks');
  mkdirSync(hooks, { recursive: true });
  git('config', 'core.hooksPath', hooks);
  writeFileSync(join(hooks, 'pre-commit'), '#!/bin/sh\necho "synthetic registry commit refused" >&2\nexit 1\n', {
    mode: 0o755,
  });
  return Promise.resolve();
}

test('the real Milestones workspace follows publication failure and recovery (HS2-BXKWB4)', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer({ autoCommit: true, seed: refusingCheckout }),
    apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
    checkout = `/checkouts/${server.checkoutId}`,
    milestones = `${checkout}/milestones`;
  const create = (title: string) => server.request(milestones, 'POST', { title });
  const publication = () =>
    server.request<{ registry_sync?: { state: string } }>(milestones).then((value) => value.registry_sync?.state);
  try {
    await server.request(`${checkout}/tickets`, 'POST', { title: 'Update the release notes' });
    await create('Public Beta');
    await expect.poll(publication, { timeout: 30_000 }).toBe('failed');

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.routeWebSocket(/.*/, (route) => void route.close());
    // Sockets refused, the project's tickets channel runs on its long poll (docs/40 §40.5).
    const ticketsPoll = `${apiPath}/rt/tickets/poll`;
    const streamOpened = page.waitForRequest((request) => new URL(request.url()).pathname === ticketsPoll);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      try {
        // Scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
        const path = projectScopedServerPath(
          server.checkoutId,
          `${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        );
        const response = await proxyFetch(route, {
          url: `${server.url}${path}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        if (incoming.pathname === ticketsPoll && response.ok()) {
          const replay = (await response.json()) as { events?: { data?: { kind?: string } }[] };
          // Use the real replay, keeping only publication events so a generic registry
          // or ticket change cannot clear the warning on this test's behalf.
          const events = (replay.events ?? []).filter((event) => event.data?.kind === 'milestone_registry_sync');
          await route.fulfill({ response, json: { ...replay, events } });
        } else {
          await route.fulfill({ response });
        }
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    // The client's legacy stream, while it still runs, idles instead of replaying unfiltered events.
    await idleLegacyChangePoll(page);
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    await openMockedProject(page);
    await openMilestoneSettings(page);
    const warning = page.locator('[data-milestone-registry-sync="failed"]');
    await expect(warning).toContainText(/synthetic registry commit refused/i);
    await streamOpened;
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1100],
      ['phone', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expect(warning).toBeVisible();
      const detail = warning.getByText(/synthetic registry commit refused/i);
      await expect.poll(() => detail.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
      await page.screenshot({
        path: testInfo.outputPath(`milestone-publication-${label}.png`),
        animations: 'disabled',
      });
    }

    rmSync(join(server.root, '.git', 'milestone-test-hooks', 'pre-commit'));
    await create('Stable Release');
    await expect.poll(publication, { timeout: 30_000 }).toBe('local_only');
    await expect(warning).toHaveCount(0);
    await expect(page.getByText('Stable Release', { exact: true })).toBeVisible();
  } finally {
    await server.stop(page);
  }
});
