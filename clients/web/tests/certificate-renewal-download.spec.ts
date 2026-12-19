import { execFile } from 'node:child_process';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openDemoProject } from './mobile-project-fixture';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);
const DAY = 86_400;
const NAME = 'synthetic-tablet';

/**
 * HS2-6GZ1XX: App Settings → Devices hands an expired device's approved renewal over once, through the
 * real server. The fixture CLI initializes mTLS, issues a synthetic device certificate and approves its
 * renewal; the recorded end of the certificate the device still holds is then moved into the past, which
 * is exactly what a device that missed its renewal looks like (the record holds times and fingerprints
 * only). The page's device-management requests reach the real server with the host's secret, as the local
 * bridge sends them. No customer content: every name is synthetic.
 */
async function serveExportNeeded() {
  return realTicketServer({
    features: 'defaults',
    seed: async ({ store, root, env, cli }) => {
      const cert = (...args: string[]) => execute(cli, ['-C', store, 'cert', ...args], { cwd: root, env });
      await cert('init');
      await cert('issue', NAME, '--role', 'read-only');
      await cert('renew', NAME);
      const tls = join(env.HOTSHEET_HOME ?? '', 'tls');
      const [project] = await readdir(tls);
      const file = join(tls, defined(project), 'renewals.json');
      const renewals = JSON.parse(await readFile(file, 'utf8')) as {
        devices: Record<string, { approved: { old_expires_at: number } }>;
      };
      defined(renewals.devices[NAME]).approved.old_expires_at = Math.floor(Date.now() / 1000) - DAY;
      await writeFile(file, JSON.stringify(renewals, null, 2));
    },
  });
}

async function openDevices(page: Page, server: Awaited<ReturnType<typeof serveExportNeeded>>) {
  await openDemoProject(page, false, 1, undefined, undefined, {
    remoteAuthOwner: async (route) => {
      const incoming = new URL(route.request().url());
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice('/__hotsheet'.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    },
  });
  await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
  await page.locator('[data-segment-value="settings"]').click();
  await page.locator('[data-item-id="devices"]').click();
  await expect(page.locator('[data-component="remote-devices-settings"]')).toBeVisible();
}

const row = (page: Page) => page.locator(`[data-client-certificate="${NAME}"]`);

async function chooseDownload(page: Page) {
  await page.getByRole('button', { name: `Actions for ${NAME}` }).click();
  await page
    .getByRole('menu', { name: `Actions for ${NAME}` })
    .getByRole('menuitem', { name: 'Download Renewal' })
    .click();
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-6GZ1XX downloads an Export Needed renewal once from App Settings → Devices through the real server', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await serveExportNeeded();
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await expect(row(page)).toContainText('Export Needed');
    await expect(row(page)).toContainText('Download Renewal once and copy it to the device');

    // The one download: the host's attachment name, and the pairing bundle `cert export` writes.
    const downloading = page.waitForEvent('download');
    await chooseDownload(page);
    const download = await downloading;
    expect(download.suggestedFilename()).toBe(`${NAME}-renewal.json`);
    const saved = await download.path();
    const bundle = JSON.parse(await readFile(saved, 'utf8')) as {
      format: string;
      server_id: string;
      device: string;
      credentials: { client_certificate_pem: string; client_key_pem: string; ca_pem: string };
    };
    expect(bundle.format).toBe('hotsheet-pairing-bundle/v1');
    expect(bundle.device).toBe(NAME);
    expect(bundle.server_id).toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
    expect(bundle.credentials.client_certificate_pem).toContain('BEGIN CERTIFICATE');
    expect(bundle.credentials.client_key_pem).toContain('PRIVATE KEY');
    expect(bundle.credentials.ca_pem).toContain('BEGIN CERTIFICATE');
    await expect(page.getByText(`Downloaded ${NAME}-renewal.json.`).first()).toBeVisible();

    // The host's long poll moves the row on: it waits for the device, and the entry is gone.
    await expect(row(page)).toContainText('Waiting for Device');
    await expect(row(page)).toContainText('Renewal downloaded');
    await page.getByRole('button', { name: `Actions for ${NAME}` }).click();
    const menu = page.getByRole('menu', { name: `Actions for ${NAME}` });
    await expect(menu.getByRole('menuitem', { name: 'Renew Certificate' })).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: 'Download Renewal' })).toHaveCount(0);
    await page.keyboard.press('Escape');

    // The headless path agrees, and refuses a second export without key material.
    const listed = JSON.parse(
      (await execute(server.cli, ['-C', server.store, 'cert', 'list', '--json'], { cwd: server.root, env: server.env }))
        .stdout,
    ) as { certificates: { name: string; state: string; renewal_exported_at: number | null }[] };
    const tablet = listed.certificates.find((entry) => entry.name === NAME);
    expect(tablet?.state).toBe('awaiting_device');
    expect(typeof tablet?.renewal_exported_at).toBe('number');
    const again = await execute(server.cli, ['-C', server.store, 'cert', 'export', NAME, '--bundle', '-'], {
      cwd: server.root,
      env: server.env,
    }).then(
      () => undefined,
      (error: unknown) => error as { stdout: string; stderr: string },
    );
    expect(again?.stderr).toContain('already exported');
    expect(`${again?.stdout ?? ''}${again?.stderr ?? ''}`).not.toContain('PRIVATE KEY');

    // Renew Certificate issues a fresh one, which downloads once more.
    await page.getByRole('button', { name: `Actions for ${NAME}` }).click();
    await menu.getByRole('menuitem', { name: 'Renew Certificate' }).click();
    await expect(row(page)).toContainText('Export Needed');
    const second = page.waitForEvent('download');
    await chooseDownload(page);
    const fresh = JSON.parse(await readFile(await (await second).path(), 'utf8')) as typeof bundle;
    expect(fresh.credentials.client_certificate_pem).not.toBe(bundle.credentials.client_certificate_pem);
    await expect(row(page)).toContainText('Waiting for Device');
  } finally {
    await server.stop(page);
  }
});

// HS2-6GZ1XX Visual QA on the real app: the Export Needed row and its open menu, then the downloaded row,
// at wide, medium and narrow widths (wide → narrow → wide) and in both color schemes.
test('HS2-6GZ1XX Export Needed and downloaded rows read at every width and in both color schemes', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await serveExportNeeded();
  const capture = (name: string) => page.screenshot({ path: `target/visual-captures/hs2-6gz1xx-${name}.png` });
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await expect(row(page)).toContainText('Export Needed');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of [1440, 1024, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await settled(page);
        await row(page).scrollIntoViewIfNeeded();
        const overflow = await row(page).evaluate((element) => element.scrollWidth - element.clientWidth);
        expect(overflow).toBeLessThanOrEqual(1);
        await capture(`export-needed-${scheme}-${String(width)}${index === 3 ? '-back' : ''}`);
      }
      await page.getByRole('button', { name: `Actions for ${NAME}` }).click();
      await expect(page.getByRole('menuitem', { name: 'Download Renewal' })).toBeVisible();
      await settled(page);
      await capture(`menu-${scheme}`);
      await page.keyboard.press('Escape');
    }
    const downloading = page.waitForEvent('download');
    await chooseDownload(page);
    await downloading;
    await expect(row(page)).toContainText('Waiting for Device');
    await capture('downloaded-toast');
    // The confirmation toast would cover the row on a phone; dismiss it before the row captures.
    await page.locator('.app-toast-stack').getByRole('button', { name: 'Close', exact: true }).click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await settled(page);
        await row(page).scrollIntoViewIfNeeded();
        await capture(`downloaded-${scheme}-${String(width)}`);
      }
    }
  } finally {
    await server.stop(page);
  }
});
