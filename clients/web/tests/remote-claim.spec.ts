import { execFile } from 'node:child_process';
import { dirname, join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import type { FullTicket, TicketRow } from '../src/api';
import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';

const execute = promisify(execFile);

test('marks a claim from another Hot Sheet host as remote and keeps local workers (HS2-DQJPW0)', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  try {
    const create = (title: string) => app.server.request<FullTicket>('/tickets', 'POST', { title });
    const local = await create('Synthetic local claim');
    const remote = await create('Synthetic remote claim');
    await app.server.request(`/tickets/${local.id}/claim`, 'POST', {
      worker: 'synthetic-local-worker',
      lease_minutes: 60,
    });
    // HS2-4SCVSY: the peer operates on the disposable shared store with its own machine
    // identity, so the claim projection and durable history come from the same host.
    const peerWorker = 'synthetic-remote-worker';
    const peerEnv = { ...app.server.env, HOTSHEET_HOME: join(dirname(app.server.home), 'peer-home') };
    const peer = (action: 'claim' | 'release', ...args: string[]) =>
      execute(
        app.server.cli,
        ['--test-fixture-credentials', '-C', app.server.store, action, remote.id, '--worker', peerWorker, ...args],
        {
          cwd: app.server.root,
          env: peerEnv,
        },
      );
    await peer('claim', '--lease-minutes', '60');
    const rows = async () => app.server.request<TicketRow[]>('/tickets');
    expect((await rows()).find((row) => row.id === local.id)?.claim_origin).toBe('local');
    await expect
      .poll(async () => (await rows()).find((row) => row.id === remote.id)?.claim_origin, { timeout: 20_000 })
      .toBe('remote');

    const page = await app.launch();
    await openMockedProject(page);
    const row = (slug: string) => page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`);
    const owner = (slug: string) => row(slug).locator('[data-claim-origin="remote"]');
    await expect(owner(remote.slug)).toHaveText('Remote');
    await expect(owner(remote.slug).locator('[data-lucide="cloud"]')).toHaveCount(1);
    await expect(row(remote.slug)).not.toContainText('synthetic-remote-worker');
    await expect(row(local.slug).locator('.ticket-list-row__owner')).toHaveText('synthetic-local-worker');
    await expect(owner(local.slug)).toHaveCount(0);

    await row(remote.slug).click();
    const notice = page.locator('#app-right-rail [data-component="live-claim-notice"]');
    await expect(notice).toHaveAttribute('title', 'Remote server is actively working on this ticket');
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow', 390],
      ['wide-return', 1280],
    ] as const) {
      await page.setViewportSize({ width, height: 844 });
      await expect(owner(remote.slug)).toBeVisible();
      // Let rail transitions settle so the capture shows the resting layout.
      await page.waitForFunction(() =>
        document
          .getAnimations()
          .every(
            (animation) =>
              animation.playState !== 'running' || animation.effect?.getComputedTiming().endTime === Infinity,
          ),
      );
      await page.screenshot({ path: test.info().outputPath(`hs2-dqjpw0-remote-claim-${label}.png`) });
    }

    await expect(app.server.request(`/tickets/${remote.id}/release`, 'POST', { worker: peerWorker })).rejects.toThrow(
      /409.*live claim belongs to a different host/,
    );
    await expect(owner(remote.slug)).toHaveText('Remote');
    await peer('release');
    await expect(owner(remote.slug)).toHaveCount(0);
    await expect(notice).toHaveCount(0);
    expect((await rows()).find((row) => row.id === remote.id)?.claim_origin).toBeUndefined();
    await expect(row(local.slug).locator('.ticket-list-row__owner')).toHaveText('synthetic-local-worker');
  } finally {
    await app.stop();
  }
});
