import { execFile } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { FullTicket, TicketRow } from '../src/api';
import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';

// HS2-ZR8B4N: a claim this machine took while its claim backend was unreachable (provisional) and a claim
// it lost to another machine show distinctly from an exclusive claim in the queue and the inspector, read
// by the real server from the store's machine-local records in the shape `claim_gate` writes them.
// Synthetic tickets and workers only.
test('shows provisional and lost claims distinctly from an exclusive claim (HS2-ZR8B4N)', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(150_000);
  const app = await desktopApp(context, baseURL!);
  try {
    const create = (title: string) => app.server.request<FullTicket>('/tickets', 'POST', { title });
    const exclusive = await create('Synthetic exclusive claim');
    const provisional = await create('Synthetic provisional claim');
    const lost = await create('Synthetic lost claim');
    for (const [ticket, worker] of [
      [exclusive, 'synthetic-worker-a'],
      [provisional, 'synthetic-worker-a'],
      [lost, 'synthetic-worker-b'],
    ] as const)
      await app.server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker, lease_minutes: 60 });
    const gitPath = async (name: string) => {
      const path = (
        await promisify(execFile)('git', ['rev-parse', '--git-path', name], {
          cwd: app.server.store,
          env: withoutGitRepositoryEnv(process.env),
        })
      ).stdout.trim();
      return isAbsolute(path) ? path : join(app.server.store, path);
    };
    await writeFile(
      await gitPath('hotsheet-provisional-claims.json'),
      JSON.stringify({ [provisional.id]: { claim_id: '01JSYNTHETICATTEMPT0000000', worker: 'synthetic-worker-a' } }),
    );
    await writeFile(
      await gitPath('hotsheet-claim-conflicts.json'),
      JSON.stringify([
        {
          ticket: lost.id,
          slug: lost.slug,
          worker: 'synthetic-worker-a',
          holder: 'synthetic-worker-b',
          detected_at: '2026-11-24T12:00:00Z',
        },
      ]),
    );
    const rows = await app.server.request<TicketRow[]>('/tickets');
    expect(rows.find((row) => row.id === provisional.id)?.claim_standing).toEqual({ kind: 'provisional' });

    const page = await app.launch();
    await page.setViewportSize({ width: 1440, height: 900 });
    await openMockedProject(page);
    const row = (slug: string) => page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`);
    const standing = (slug: string) => row(slug).locator('[data-claim-standing]');
    await expect(standing(provisional.slug)).toHaveAttribute('data-claim-standing', 'provisional');
    await expect(standing(provisional.slug)).toHaveText('Provisional');
    await expect(standing(lost.slug)).toHaveAttribute('data-claim-standing', 'lost');
    await expect(standing(lost.slug)).toHaveText('Claim lost');
    await expect(standing(exclusive.slug)).toHaveCount(0);
    await expect(row(provisional.slug).getByLabel(/under a provisional claim/)).toHaveCount(1);
    await expect(row(exclusive.slug).getByLabel(/is actively working on this ticket/)).toHaveCount(1);

    const notice = page.locator('#app-right-rail [data-component="live-claim-notice"]');
    await row(exclusive.slug).click();
    await expect(notice).not.toHaveAttribute('data-claim-standing');
    await expect(notice).toContainText('is working on this.');
    await row(lost.slug).click();
    await expect(notice).toHaveAttribute('data-claim-standing', 'lost');
    await expect(notice).toContainText('lost this claim.');
    await expect(notice).toContainText('synthetic-worker-b');
    await row(provisional.slug).click();
    await expect(notice).toHaveAttribute('data-claim-standing', 'provisional');
    await expect(notice).toContainText('is working on this provisionally.');
    await expect(notice).not.toContainText('is working on this.');

    const settle = () => waitForSettledMotion(page);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['1440', 1440],
        ['1100', 1100],
        ['390', 390],
        ['1440-after-390', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await expect(standing(provisional.slug)).toBeVisible();
        await settle();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.screenshot({ path: `target/visual-captures/hs2-zr8b4n-claims-${label}-${scheme}.png` });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await row(lost.slug).click();
    await expect(notice).toHaveAttribute('data-claim-standing', 'lost');
    await page.screenshot({ path: 'target/visual-captures/hs2-zr8b4n-lost-1440-light.png' });

    // Released, the provisional claim's marker goes away with the claim.
    await app.server.request(`/tickets/${provisional.id}/release`, 'POST', { worker: 'synthetic-worker-a' });
    await expect(standing(provisional.slug)).toHaveCount(0);

    // HS2-1C77H7: another client reads the loss (an MCP worker through the server), which acknowledges
    // it. Only the machine-local record changes; the server announces the ticket's change, so the open
    // list and reader drop Claim lost without a reload.
    await row(lost.slug).click();
    await expect(notice).toHaveAttribute('data-claim-standing', 'lost');
    await page.evaluate(() => {
      (window as unknown as { hs21c77h7?: boolean }).hs21c77h7 = true;
    });
    const told = await app.server.request<{ claim_conflicts: { slug: string }[] }>('/claim-conflicts', 'POST', {
      workers: ['synthetic-worker-a'],
    });
    expect(told.claim_conflicts.map((notice) => notice.slug)).toEqual([lost.slug]);
    await expect(standing(lost.slug)).toHaveCount(0);
    await expect(notice).not.toHaveAttribute('data-claim-standing');
    await expect(notice).toContainText('is working on this.');
    expect(await page.evaluate(() => (window as unknown as { hs21c77h7?: boolean }).hs21c77h7)).toBe(true);
    for (const [label, width] of [
      ['1440', 1440],
      ['1100', 1100],
      ['390', 390],
      ['1440-after-390', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expect(row(lost.slug)).toBeVisible();
      await settle();
      await page.screenshot({ path: `target/visual-captures/hs2-1c77h7-acknowledged-${label}.png` });
    }
  } finally {
    await app.stop();
  }
});

// HS2-92BV6R: real server reads the durable unprojected-attempt journal. The app
// must not invent a replacement holder, including when the claim fields are absent.
test('shows unconfirmed ownership through the real ticket header (HS2-92BV6R)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(150_000);
  const app = await desktopApp(context, baseURL!);
  try {
    const ticket = await app.server.request<FullTicket>('/tickets', 'POST', {
      title: 'Synthetic unconfirmed ownership',
    });
    const gitPath = (
      await promisify(execFile)('git', ['rev-parse', '--git-path', 'hotsheet-unprojected-claim-notices.json'], {
        cwd: app.server.store,
        env: withoutGitRepositoryEnv(process.env),
      })
    ).stdout.trim();
    const conflict = {
      ticket: ticket.id,
      slug: ticket.slug,
      worker: 'Synthetic build worker',
      holder: '',
      holder_confirmed: false,
      detected_at: '2026-12-15T00:00:00Z',
    };
    const path = isAbsolute(gitPath) ? gitPath : join(app.server.store, gitPath);
    await writeFile(
      path,
      JSON.stringify([
        {
          attempt: '01J00000000000000000000000',
          expires_at: '2026-12-15T01:00:00Z',
          conflict,
          acknowledged: false,
        },
      ]),
    );
    const rows = await app.server.request<TicketRow[]>('/tickets');
    expect(rows.find((row) => row.id === ticket.id)?.claim_standing).toMatchObject({
      kind: 'lost',
      holder: '',
      holder_confirmed: false,
    });
    const page = await app.launch();
    await page.setViewportSize({ width: 1440, height: 900 });
    await openMockedProject(page);
    const row = page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${ticket.slug}"]`);
    const notices = page.locator('[data-component="live-claim-notice"]:visible');
    await row.click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['narrow', 390],
        ['wide-again', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await waitForSettledMotion(page);
        if ((await notices.count()) === 0 && (await row.isVisible())) await row.click();
        await expect(notices).not.toHaveCount(0);
        // Returning to desktop can retain the reader over the inspector. Both shipped
        // parents must show the same truthful notice; neither is a demo-only mount.
        for (const notice of await notices.all()) {
          await expect(notice).toContainText('no longer has a confirmed claim.');
          await expect(notice).toContainText('Stop work on this ticket. Ownership could not be confirmed after sync.');
          await expect(notice).not.toContainText('Another machine holds');
        }
        await waitForSettledMotion(page);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.screenshot({ path: `target/visual-captures/hs2-92bv6r-${browserName}-${label}-${scheme}.png` });
      }
    }
  } finally {
    await app.stop();
  }
});
