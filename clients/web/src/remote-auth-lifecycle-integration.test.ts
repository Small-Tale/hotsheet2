import { mkdtemp, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import type { Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { type Browser, type BrowserContext, chromium, type Page } from '@playwright/test';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { cargoDebugBinary } from '../scripts/cargo-debug-binary.mjs';
import { execFileAsync } from './child-process';
import { startLocalHost } from './local-host';
import { createLocalGitTicketStore, openLocalProject } from './project-bridge';
import { defined } from './test-defined';

// HS2-HFEZ96: the remote-mode browser's renewal reminder, expired → renewal-requested → renewed,
// revoked, and host-not-answering screens, reached through the shipped app on a real remote-mode
// host (HOTSHEET_BROWSER_AUTH_MODE=remote) with a synthetic paired session. The host's own CLI
// approves, renews and revokes. Time passes by moving the session's approval time back in the
// host's machine catalog, which the server re-reads on change; only "not answering" is simulated,
// by refusing the page's session check at the network layer, because the host serving the page
// cannot also be down. Run with HOTSHEET_LIVE_SERVER=1 after building the debug binaries and
// `vite build`.
const live = process.env.HOTSHEET_LIVE_SERVER === '1';
const cli = cargoDebugBinary(fileURLToPath(new URL('../../../', import.meta.url)), 'hotsheet-cli');
const DAY = 24 * 60 * 60;

async function waitForExit(pid: number): Promise<void> {
  for (let n = 0; n < 300; n += 1) {
    try {
      process.kill(pid, 0);
    } catch {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

/** Rails slide when the width changes; capture once every animation has finished. */
const settled = (target: Page) =>
  target.waitForFunction(() =>
    document
      .getAnimations()
      .every(
        (animation) =>
          animation.effect?.getComputedTiming().iterations === Infinity || animation.playState !== 'running',
      ),
  );

describe.skipIf(!live)('HS2-HFEZ96 remote-mode renewal, revoked and host-not-answering screens', () => {
  let home = '';
  let workspace = '';
  let store = '';
  let checkoutRoot = '';
  let origin = '';
  let host: Server | undefined;
  let previousHome: string | undefined;
  let previousMode: string | undefined;

  beforeAll(async () => {
    previousHome = process.env.HOTSHEET_HOME;
    previousMode = process.env.HOTSHEET_BROWSER_AUTH_MODE;
    home = await mkdtemp(join(tmpdir(), 'hs2-remote-lifecycle-home-'));
    workspace = await mkdtemp(join(tmpdir(), 'hs2-remote-lifecycle-work-'));
    process.env.HOTSHEET_HOME = home;
    const project = await mkdtemp(join(workspace, 'synthetic-project-'));
    store = await createLocalGitTicketStore(project);
    checkoutRoot = (await openLocalProject(project, store)).root;
    process.env.HOTSHEET_BROWSER_AUTH_MODE = 'remote';
    host = await startLocalHost({ port: 0, distRoot: fileURLToPath(new URL('../dist', import.meta.url)) });
    origin = `http://127.0.0.1:${(host.address() as AddressInfo).port}`;
  }, 120_000);

  afterAll(async () => {
    if (host)
      await new Promise<void>((resolve) => {
        host!.close(() => {
          resolve();
        });
      });
    const stopping: number[] = [];
    for (const name of await readdir(join(home, 'instances')).catch(() => [] as string[])) {
      if (!name.endsWith('.json')) continue;
      const info = JSON.parse(await readFile(join(home, 'instances', name), 'utf8').catch(() => '{}')) as {
        pid?: number;
      };
      if (typeof info.pid === 'number') {
        try {
          process.kill(info.pid, 'SIGTERM');
          stopping.push(info.pid);
        } catch {
          /* exited */
        }
      }
    }
    await Promise.all(stopping.map(waitForExit));
    if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
    else process.env.HOTSHEET_HOME = previousHome;
    if (previousMode === undefined) delete process.env.HOTSHEET_BROWSER_AUTH_MODE;
    else process.env.HOTSHEET_BROWSER_AUTH_MODE = previousMode;
    await rm(home, { recursive: true, force: true, maxRetries: 5 });
    await rm(workspace, { recursive: true, force: true, maxRetries: 5 });
  }, 120_000);

  const sessions = (...args: string[]) =>
    execFileAsync(cli, ['-C', store, 'remote', 'sessions', ...args], {
      env: { ...process.env, HOTSHEET_HOME: home },
    });

  /** Pair one synthetic browser through the host's own routes and approve it with the host CLI. */
  async function pair(label: string) {
    const post = (path: string, value: unknown) =>
      fetch(`${origin}/__hotsheet${path}`, {
        method: 'POST',
        headers: { origin, 'content-type': 'application/json' },
        body: JSON.stringify(value),
      });
    const pairing = await post('/remote-auth/pair', { label });
    expect(pairing.status).toBe(201);
    const { id, challenge } = (await pairing.json()) as { id: string; challenge: string };
    await sessions('approve', id, '--role', 'read_write');
    const redeemed = await post('/remote-auth/redeem', { id, challenge });
    expect(redeemed.status).toBe(200);
    const value = (name: string) =>
      defined(
        redeemed.headers
          .getSetCookie()
          .find((line) => line.startsWith(`${name}=`))!
          .split(';')[0],
      ).slice(name.length + 1);
    const device = (await redeemed.json()) as { id: string };
    return { id: device.id, session: value('hs2_remote_session'), csrf: value('hs2_remote_csrf') };
  }

  /**
   * Make the device's approval (or last renewal) `days` old in the host's machine catalog. Only the
   * approval clock moves; recent use stays, so the 90-day limit and the reminder days decide. The
   * server re-reads the catalog when the file changes. A concurrent activity write could restore
   * the old time, so the change is confirmed through the session's own `/me` and repeated if lost.
   */
  async function ageApproval(
    device: { id: string; session: string },
    days: number,
    accepted: (status: number) => boolean,
  ) {
    const catalog = join(home, 'remote-auth', 'machine.json');
    for (let attempt = 0; attempt < 5; attempt += 1) {
      const data = JSON.parse(await readFile(catalog, 'utf8')) as {
        sessions: { device: { id: string; created_at: number; renewed_at?: number; expires_at: number } }[];
      };
      const entry = data.sessions.find((item) => item.device.id === device.id)!.device,
        renewed = Math.floor(Date.now() / 1000) - days * DAY;
      entry.created_at = Math.min(entry.created_at, renewed);
      entry.renewed_at = renewed;
      entry.expires_at = renewed + 90 * DAY;
      const staged = `${catalog}.hs2-hfez96`;
      await writeFile(staged, JSON.stringify(data), { mode: 0o600 });
      await rename(staged, catalog);
      const me = await fetch(`${origin}/__hotsheet/remote-auth/me`, {
        headers: { cookie: `hs2_remote_session=${device.session}` },
      });
      if (accepted(me.status)) return;
    }
    throw new Error('the host did not adopt the aged approval');
  }

  async function signedIn(browser: Browser, device: { session: string; csrf: string }): Promise<BrowserContext> {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    await context.addCookies([
      { name: 'hs2_remote_session', value: device.session, url: origin, httpOnly: true, sameSite: 'Strict' },
      { name: 'hs2_remote_csrf', value: device.csrf, url: origin, sameSite: 'Strict' },
    ]);
    return context;
  }

  // HS2-FTHRV5: captures land in this file's own workspace (removed in afterAll) unless
  // HOTSHEET_CAPTURE_DIR asks to keep them, never loose in the shared temp root.
  const captureDir = () => process.env.HOTSHEET_CAPTURE_DIR ?? join(workspace, 'captures');

  /** Wide, medium, narrow and wide again, in light and dark: the screen must hold at every step. */
  async function captureEverywhere(page: Page, name: string, visible: () => Promise<void>) {
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [width, height, label] of [
        [1280, 800, 'wide'],
        [768, 900, 'medium'],
        [375, 812, 'narrow'],
        [1280, 800, 'wide-again'],
      ] as const) {
        await page.setViewportSize({ width, height });
        await visible();
        await settled(page);
        // The card never runs off a phone screen.
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        expect(overflow, `${name} ${label} ${scheme} scrolls sideways`).toBeLessThanOrEqual(0);
        await page.screenshot({
          path: join(captureDir(), `hs2-hfez96-${name}-${label}-${scheme}.png`),
          fullPage: true,
        });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
  }

  const screen = (page: Page) => page.locator('[data-component="remote-auth-screen"]');
  const heading = (page: Page, name: string) => page.getByRole('heading', { name, exact: true });

  it('reminds, expires mid-session, renews in place on the host, and reopens the app', async () => {
    const device = await pair('Synthetic renewal browser');
    // Day 46 of 90: a reminder is due (day 45) and the approval still works.
    await ageApproval(device, 46, (status) => status === 200);
    const browser = await chromium.launch({ headless: true });
    try {
      const context = await signedIn(browser, device);
      const page = await context.newPage();
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });

      // The approval reminder banner names this browser and offers Renew and Dismiss.
      const reminder = page.locator('[data-component="remote-approval-reminder-banner"]');
      await reminder.getByText('Renew access for this browser').waitFor({ timeout: 15_000 });
      await expect(reminder.getByText(/The approval expires in 4[34] days/).count()).resolves.toBe(1);
      await captureEverywhere(page, 'reminder', () => reminder.waitFor());
      await reminder.getByRole('button', { name: 'Renew', exact: true }).click();
      await reminder.getByText(/^Renewal requested\./).waitFor({ timeout: 15_000 });
      await expect(reminder.getByRole('button', { name: 'Renew', exact: true }).count()).resolves.toBe(0);
      // The host renews in place; the open page learns it live and the reminder goes away.
      await sessions('renew', device.id);
      await reminder.waitFor({ state: 'detached', timeout: 15_000 });

      // Day 91: the approval expired while the page was open. Its streams end and the page reloads
      // into the expired screen on its own; nothing asks to pair again.
      await ageApproval(device, 91, (status) => status === 401);
      await heading(page, 'This browser’s approval expired').waitFor({ timeout: 60_000 });
      await expect(screen(page).getAttribute('data-remote-auth-mode')).resolves.toBe('expired');
      await expect(page.getByRole('textbox', { name: 'Device name' }).count()).resolves.toBe(0);
      await captureEverywhere(page, 'expired', () => heading(page, 'This browser’s approval expired').waitFor());

      // Renew asks the host; until the host approves, Check Again keeps the request open.
      await page.getByRole('button', { name: 'Renew', exact: true }).click();
      await heading(page, 'Renewal requested').waitFor();
      await captureEverywhere(page, 'renewal-requested', () => heading(page, 'Renewal requested').waitFor());
      await page.getByRole('button', { name: 'Check Again', exact: true }).click();
      await page.getByRole('alert').getByText('Not renewed yet.').waitFor();
      await expect(screen(page).getAttribute('data-remote-auth-mode')).resolves.toBe('renewal-requested');

      // The host renews it in place: Check Again opens the app with the same device, no new pairing.
      await sessions('renew', device.id);
      await page.getByRole('button', { name: 'Check Again', exact: true }).click();
      await screen(page).waitFor({ state: 'detached', timeout: 20_000 });
      const me = await fetch(`${origin}/__hotsheet/remote-auth/me`, {
        headers: { cookie: `hs2_remote_session=${device.session}` },
      });
      expect(me.status).toBe(200);
      await context.close();
    } finally {
      await browser.close();
    }
  }, 300_000);

  it('tells a host that is not answering apart from a lost approval, then shows a revoked one', async () => {
    const device = await pair('Synthetic revoked browser');
    const browser = await chromium.launch({ headless: true });
    try {
      const context = await signedIn(browser, device);
      const page = await context.newPage();
      await page.goto(origin);
      await page.getByRole('button', { name: 'Open Project' }).waitFor({ timeout: 20_000 });

      // The page loads but its session check gets no answer: "not answering", never "pair".
      const refuse = (route: { abort: (code: string) => Promise<void> }) => route.abort('connectionrefused');
      await page.route('**/__hotsheet/remote-auth/me', refuse);
      await page.reload();
      await heading(page, 'Hot Sheet is not answering').waitFor({ timeout: 20_000 });
      await expect(screen(page).getAttribute('data-remote-auth-mode')).resolves.toBe('unreachable');
      await expect(page.getByRole('textbox', { name: 'Device name' }).count()).resolves.toBe(0);
      await captureEverywhere(page, 'unreachable', () => heading(page, 'Hot Sheet is not answering').waitFor());
      // Still no answer: Try Again stays on the same screen.
      await page.getByRole('button', { name: 'Try Again', exact: true }).click();
      await heading(page, 'Hot Sheet is not answering').waitFor();
      // The host answers again: Try Again opens the app with the unchanged approval.
      await page.unroute('**/__hotsheet/remote-auth/me', refuse);
      await page.getByRole('button', { name: 'Try Again', exact: true }).click();
      await screen(page).waitFor({ state: 'detached', timeout: 20_000 });
      await page.getByRole('button', { name: 'Open Project' }).click();
      await page.locator(`[data-checkout-root="${checkoutRoot}"]`).click();
      await page.getByText('Open a Hot Sheet Project').waitFor({ state: 'detached', timeout: 20_000 });

      // The host revokes this browser while the page is open: the page reloads into the revoked
      // screen, which offers a new pairing request.
      await sessions('revoke', device.id);
      await heading(page, 'This browser’s access was revoked').waitFor({ timeout: 30_000 });
      await expect(screen(page).getAttribute('data-remote-auth-mode')).resolves.toBe('revoked');
      await page.getByRole('textbox', { name: 'Device name' }).waitFor();
      await page.getByRole('button', { name: 'Request Access', exact: true }).waitFor();
      await captureEverywhere(page, 'revoked', () => heading(page, 'This browser’s access was revoked').waitFor());
      // A revoked approval cannot be renewed back.
      const renewal = await fetch(`${origin}/__hotsheet/remote-auth/renewal`, {
        method: 'POST',
        headers: { origin, cookie: `hs2_remote_session=${device.session}; hs2_remote_csrf=${device.csrf}` },
      });
      expect(renewal.status).toBe(401);
      await context.close();
    } finally {
      await browser.close();
    }
  }, 300_000);
});
