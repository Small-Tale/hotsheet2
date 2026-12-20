import { execFile } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { FullTicket, MilestoneWrite } from '../src/api';
import { projectScopedServerPath } from '../src/project-bridge';
import { REALTIME_PROTOCOL } from '../src/realtime-protocol';
import { openMilestoneSettings } from './milestone-settings-entry';
import { openMockedProject } from './open-mocked-project';
import {
  proxyFetch,
  type RealTicketFixtureContext,
  realTicketServer,
  routeProjectChangeSocket,
} from './real-ticket-server';

const run = promisify(execFile);
const setting = 'milestone_rollup_thresholds';
const settingsFile = '.hotsheet2/settings.json';
const milestoneTitle = 'Public Beta';

type Server = Awaited<ReturnType<typeof realTicketServer>>;

function git({ root, env }: RealTicketFixtureContext, ...args: string[]) {
  return run('git', args, { cwd: root, env: withoutGitRepositoryEnv(env) });
}

async function seedSettingsBranch(fixture: RealTicketFixtureContext) {
  await git(fixture, 'init', '-q', '-b', 'main');
  mkdirSync(join(fixture.root, '.hotsheet2'), { recursive: true });
  writeFileSync(join(fixture.root, settingsFile), JSON.stringify({ $hotsheetSchema: 1 }));
  await git(fixture, 'add', '-f', settingsFile);
  await git(fixture, 'commit', '-qm', 'Default Settings');
  await git(fixture, 'switch', '-qc', 'risk-settings');
  writeFileSync(
    join(fixture.root, settingsFile),
    JSON.stringify({ $hotsheetSchema: 1, time_zone: 'Europe/Berlin', [setting]: { stale_hours: 0 } }),
  );
  await git(fixture, 'commit', '-qam', 'Release Settings');
  await git(fixture, 'switch', '-q', 'main');
}

function cliThreshold(server: Server, value: string) {
  return run(server.cli, ['-C', server.store, 'settings', 'set', setting, value, '--scope', 'shared'], {
    cwd: server.root,
    env: server.env,
  });
}

async function openInspector(page: Page, server: Server, longPoll: boolean) {
  const checkout = `/checkouts/${server.checkoutId}`;
  const listingPath = `${checkout}/milestones`;
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const { milestone } = await server.request<MilestoneWrite>(listingPath, 'POST', {
    title: milestoneTitle,
    description: 'Release qualification for this synthetic project.',
  });
  const member = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
    title: 'Validate the test package',
    details: 'Exercise the synthetic release installer.',
    milestone: milestone.id,
  });
  await server.request(`${checkout}/tickets/${member.qualified_id}`, 'PATCH', { status: 'started' });
  let listingReads = 0,
    listingInFlight = 0,
    channelFollowing = false;
  if (longPoll) await page.routeWebSocket(/.*/, (route) => void route.close());
  else await routeProjectChangeSocket(page, server, server.checkoutId);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    const listing = incoming.pathname === `${apiPath}${listingPath}` && route.request().method() === 'GET';
    if (listing) {
      listingReads += 1;
      listingInFlight += 1;
    }
    // A held tickets poll follows the channel's handshake, whose resync re-reads the milestones.
    if (incoming.pathname === `${apiPath}/rt/tickets/poll` && incoming.searchParams.has('after'))
      channelFollowing = true;
    try {
      const response = await proxyFetch(route, {
        // Scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
        url: `${server.url}${projectScopedServerPath(server.checkoutId, `${incoming.pathname.slice(apiPath.length)}${incoming.search}`)}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    } finally {
      if (listing) listingInFlight -= 1;
    }
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator(`[data-ticket-slug="${member.slug}"]`).first()).toBeVisible();
  await expect(page.locator('#app-loading-indicator')).toHaveCount(0);
  await openMilestoneSettings(page);
  const card = page.locator(`[data-settings-card-id="${milestone.id}"]`);
  await card.click();
  const heading = page.getByRole('heading', { name: milestoneTitle, exact: true });
  await expect(heading).toBeVisible();
  await expect(card).toContainText('On Track');
  const stale = page.getByText(/^No update for \d+ hours$/u).filter({ visible: true });
  await expect(stale).toHaveCount(0);
  // HS2-S17XGB: the tickets channel owns the stream lifecycle. On the long poll its handshake's resync
  // re-reads the milestones, so the counts start once it follows and that read has settled.
  if (longPoll) await expect.poll(() => channelFollowing).toBe(true);
  await expect.poll(() => listingInFlight).toBe(0);
  return { card, heading, stale, reads: () => listingReads };
}

test('HS2-ZAF8AV refreshes an open milestone after HTTP, CLI and Git settings mutations', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer({ seed: seedSettingsBranch });
  const path = `/checkouts/${server.checkoutId}/settings/${setting}`;
  const write = (value: Record<string, number>) => server.request(path, 'PUT', { scope: 'shared', value });
  // The tickets channel's events after a position, without waiting (docs/40 §40.5, HS2-SEZK6F).
  interface ChannelPoll {
    epoch: string;
    seq: number;
    events: { data: { kind?: string } }[];
  }
  const poll = (after?: Pick<ChannelPoll, 'epoch' | 'seq'>) =>
    server.request<ChannelPoll>(
      `/rt/tickets/poll?protocol=${REALTIME_PROTOCOL}&topic=${encodeURIComponent('store:*')}${
        after ? `&epoch=${encodeURIComponent(after.epoch)}&after=${after.seq}&wait_ms=0` : ''
      }`,
    );
  try {
    await page.emulateMedia({ colorScheme: browserName === 'webkit' ? 'dark' : 'light' });
    const { card, heading, stale, reads } = await openInspector(page, server, browserName === 'webkit');
    // Settings › Milestones carries the Settings sidebar (HS2-5528EM).
    await page.getByRole('button', { name: 'Hide Settings Sidebar', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Show Settings Sidebar', exact: true })).toBeVisible();
    await page.screenshot({
      path: testInfo.outputPath('milestone-thresholds-on-track-wide.png'),
      animations: 'disabled',
    });
    const before = reads();
    await write({ stale_hours: 0 });
    await expect(stale).toBeVisible();
    expect(reads()).toBe(before + 1);
    const position = await poll();
    await write({ stale_hours: 0, confidence_floor: 70 });
    expect((await poll(position)).events.filter((event) => event.data.kind === 'milestones_changed')).toHaveLength(0);
    expect(reads()).toBe(before + 1);

    await cliThreshold(server, '{"stale_hours":48}');
    await expect(stale).toHaveCount(0);
    expect(reads()).toBe(before + 2);
    await git(server, 'restore', '--source=risk-settings', '--worktree', '--', settingsFile);
    await expect(stale).toBeVisible();
    expect(reads()).toBe(before + 3);

    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1100],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      if (width === 390) await card.click();
      await expect(heading).toBeVisible();
      await expect(stale).toHaveCount(1);
      await expect(stale).toBeVisible();
      await page.screenshot({
        path: testInfo.outputPath(`milestone-thresholds-at-risk-${label}.png`),
        animations: 'disabled',
      });
    }

    await server.request(`${path}?scope=shared`, 'DELETE');
    await expect(stale).toHaveCount(0);
    await expect(heading).toBeVisible();
    await expect(card).toContainText('On Track');
    expect(reads()).toBe(before + 4);
  } finally {
    await server.stop(page);
  }
});

test('HS2-ZAF8AV observes headless threshold edits in a folder checkout', async ({ page }) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const { stale, reads } = await openInspector(page, server, true);
    const before = reads();
    await cliThreshold(server, '{"stale_hours":0}');
    await expect(stale).toBeVisible();
    expect(reads()).toBe(before + 1);
    await cliThreshold(server, '{}');
    await expect(stale).toHaveCount(0);
    expect(reads()).toBe(before + 2);
  } finally {
    await server.stop(page);
  }
});
