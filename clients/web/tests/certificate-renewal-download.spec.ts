import { execFile } from 'node:child_process';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openDemoProject } from './mobile-project-fixture';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/** HS2-6348BN: a Devices row by its exact label; right-clicking it selects it and opens the selection menu. */
const deviceSettingsRow = (page: Page, label: string) =>
  page
    .locator('[data-settings-page="devices"]')
    .filter({ has: page.getByText(label, { exact: true }) })
    .first();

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

const dialog = (page: Page) => page.getByRole('dialog', { name: 'Download Renewal' });

/** Download Renewal… opens the format choice (HS2-KQ8NEP). */
async function openDownload(page: Page) {
  await deviceSettingsRow(page, NAME).click({ button: 'right' });
  await page
    .getByRole('menu', { name: `Actions for ${NAME}` })
    .getByRole('menuitem', { name: 'Download Renewal…' })
    .click();
  await expect(dialog(page)).toBeVisible();
}

/** Download the pairing bundle, the dialog's default format; the dialog closes. */
async function chooseDownload(page: Page) {
  await openDownload(page);
  await expect(dialog(page).getByRole('radio', { name: 'Pairing Bundle (.json)' })).toBeChecked();
  await dialog(page).getByRole('button', { name: 'Download' }).click();
  await expect(dialog(page)).toBeHidden();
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
    await deviceSettingsRow(page, NAME).click({ button: 'right' });
    const menu = page.getByRole('menu', { name: `Actions for ${NAME}` });
    await expect(menu.getByRole('menuitem', { name: 'Renew Certificate' })).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: 'Download Renewal…' })).toHaveCount(0);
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
    await deviceSettingsRow(page, NAME).click({ button: 'right' });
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
      await deviceSettingsRow(page, NAME).click({ button: 'right' });
      await expect(page.getByRole('menuitem', { name: 'Download Renewal…' })).toBeVisible();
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
    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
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

const PASSPHRASE = /^[0-9a-hjkmnp-tv-z]{4}(?:-[0-9a-hjkmnp-tv-z]{4}){5}$/;

/** Read a downloaded `.p12` with OpenSSL when it is installed: its MAC verifies with `passphrase` and it
 * holds the device certificate and the CA. Without OpenSSL the Rust suites' in-process reader covers it. */
async function opensslReads(file: string, passphrase: string, directory: string) {
  const available = await execute('openssl', ['version']).then(
    () => true,
    () => false,
  );
  if (!available) return;
  const password = join(directory, 'p12-passphrase');
  await writeFile(password, passphrase, { mode: 0o600 });
  const { stdout } = await execute('openssl', ['pkcs12', '-in', file, '-passin', `file:${password}`, '-nokeys']);
  expect(stdout.match(/BEGIN CERTIFICATE/g)).toHaveLength(2);
  expect(stdout).toContain(NAME);
}

// HS2-KQ8NEP: Download Renewal… offers a password-protected .p12 beside the pairing bundle. The host
// generates the passphrase; the dialog shows it once, copies it, and forgets it on Done. The export stays
// one-time in either format: a dialog left open while the renewal is exported elsewhere shows the refusal.
test('HS2-KQ8NEP downloads an Export Needed renewal once as a .p12 and shows its passphrase once', async ({
  page,
  context,
}) => {
  test.setTimeout(120_000);
  const server = await serveExportNeeded();
  try {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await expect(row(page)).toContainText('Export Needed');

    // Cancel leaves the renewal untouched.
    await openDownload(page);
    await dialog(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog(page)).toBeHidden();
    await expect(row(page)).toContainText('Export Needed');

    await openDownload(page);
    await dialog(page).getByText('Certificate Package (.p12)').click();
    await expect(dialog(page).getByRole('radio', { name: 'Certificate Package (.p12)' })).toBeChecked();
    const downloading = page.waitForEvent('download');
    await dialog(page).getByRole('button', { name: 'Download' }).click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe(`${NAME}-renewal.p12`);
    const saved = await download.path();
    const bytes = await readFile(saved);
    expect(bytes[0]).toBe(0x30); // a DER SEQUENCE: the PFX

    const field = dialog(page).getByRole('textbox', { name: 'Passphrase' });
    await expect(field).toHaveAttribute('readonly', '');
    const passphrase = await field.inputValue();
    expect(passphrase).toMatch(PASSPHRASE);
    await expect(dialog(page)).toContainText(`Downloaded ${NAME}-renewal.p12`);
    await expect(dialog(page).getByRole('radio')).toHaveCount(0);
    await opensslReads(saved, passphrase, server.root);

    await dialog(page).getByRole('button', { name: 'Copy Passphrase' }).click();
    await expect(page.getByText('Copied the passphrase.').first()).toBeVisible();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(passphrase);

    // Done forgets it: the page no longer holds the passphrase anywhere.
    await dialog(page).getByRole('button', { name: 'Done' }).click();
    await expect(dialog(page)).toBeHidden();
    expect(await page.content()).not.toContain(passphrase);
    await expect(row(page)).toContainText('Waiting for Device');

    // The headless path agrees: the .p12 consumed the export for the bundle too.
    const again = await execute(server.cli, ['-C', server.store, 'cert', 'export', NAME, '--bundle', '-'], {
      cwd: server.root,
      env: server.env,
    }).then(
      () => undefined,
      (error: unknown) => error as { stdout: string; stderr: string },
    );
    expect(again?.stderr).toContain('already exported');

    // A fresh renewal; the dialog opens, then the export happens elsewhere before Download is pressed.
    await deviceSettingsRow(page, NAME).click({ button: 'right' });
    await page
      .getByRole('menu', { name: `Actions for ${NAME}` })
      .getByRole('menuitem', { name: 'Renew Certificate' })
      .click();
    await expect(row(page)).toContainText('Export Needed');
    await openDownload(page);
    await dialog(page).getByText('Certificate Package (.p12)').click();
    const elsewhere = join(server.root, 'exported-elsewhere.p12');
    await execute(server.cli, ['-C', server.store, 'cert', 'export', NAME, '--p12', elsewhere], {
      cwd: server.root,
      env: server.env,
    });
    await dialog(page).getByRole('button', { name: 'Download' }).click();
    await expect(dialog(page).getByRole('alert')).toContainText('already downloaded');
    await expect(dialog(page).getByRole('textbox', { name: 'Passphrase' })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(dialog(page)).toBeHidden();
    await expect(row(page)).toContainText('Waiting for Device');
  } finally {
    await server.stop(page);
  }
});

// HS2-KQ8NEP Visual QA on the real app: the Download Renewal… dialog choosing .p12, then showing the
// passphrase, at 1440, 960 and 390 and back to 1440, in both color schemes.
test('HS2-KQ8NEP the Download Renewal dialog reads at every width and in both color schemes', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await serveExportNeeded();
  const capture = (name: string) => page.screenshot({ path: `target/visual-captures/hs2-kq8nep-${name}.png` });
  const widths = [1440, 960, 390, 1440] as const;
  const fits = async () => {
    const box = await dialog(page).boundingBox(),
      viewport = page.viewportSize();
    if (!box || !viewport) throw new Error('The dialog has no box in the viewport.');
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(viewport.width);
    const overflow = await dialog(page).evaluate((element) => element.scrollWidth - element.clientWidth);
    expect(overflow).toBeLessThanOrEqual(1);
  };
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await openDownload(page);
    await dialog(page).getByText('Certificate Package (.p12)').click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of widths.entries()) {
        await page.setViewportSize({ width, height: 900 });
        await settled(page);
        await fits();
        await capture(`choose-${scheme}-${String(width)}${index === 3 ? '-back' : ''}`);
      }
    }
    const downloading = page.waitForEvent('download');
    await dialog(page).getByRole('button', { name: 'Download' }).click();
    await downloading;
    await expect(dialog(page).getByRole('textbox', { name: 'Passphrase' })).toBeVisible();
    // The confirmation toast would cover the dialog on a phone; dismiss it before the captures.
    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of widths.entries()) {
        await page.setViewportSize({ width, height: 900 });
        await settled(page);
        await fits();
        await capture(`passphrase-${scheme}-${String(width)}${index === 3 ? '-back' : ''}`);
      }
    }
  } finally {
    await server.stop(page);
  }
});
