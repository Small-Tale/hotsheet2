import { execFile } from 'node:child_process';
import { readdir, readFile } from 'node:fs/promises';
import { get } from 'node:https';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openDemoProject } from './mobile-project-fixture';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const run = promisify(execFile);
const NAME = 'synthetic-new-phone';

async function serveEnrollment() {
  return realTicketServer({
    features: 'defaults',
    seed: async ({ store, root, env, cli }) => {
      await run(cli, ['-C', store, 'cert', 'init'], { cwd: root, env });
    },
  });
}

async function openDevices(page: Page, server: Awaited<ReturnType<typeof serveEnrollment>>) {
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

const dialog = (page: Page) => page.getByRole('dialog', { name: 'Add Device' });

async function openForm(page: Page, name: string) {
  await page.getByRole('button', { name: 'Add Device…' }).click();
  await expect(dialog(page)).toBeVisible();
  await dialog(page).getByRole('textbox', { name: 'Device Name' }).fill(name);
  await expect(dialog(page).getByRole('radio', { name: 'Read-Only' })).toBeChecked();
}

async function chooseLoopback(page: Page) {
  await dialog(page).getByRole('combobox', { name: 'Host Address' }).click();
  await page.getByRole('option', { name: '127.0.0.1', exact: true }).click();
}

async function caFor(server: Awaited<ReturnType<typeof serveEnrollment>>) {
  const dir = join(defined(server.env.HOTSHEET_HOME), 'tls');
  const [project] = await readdir(dir);
  return readFile(join(dir, defined(project), 'ca.crt'));
}

/** A separate phone client trusts the fixture CA and presents no client identity. */
async function redeem(url: string, ca: Buffer): Promise<{ status: number; bytes: Buffer; type?: string }> {
  return new Promise((resolve, reject) => {
    const request = get(url, { ca, rejectUnauthorized: true }, (response) => {
      const chunks: Buffer[] = [];
      response.on('data', (chunk: Buffer) => chunks.push(chunk));
      response.on('error', reject);
      response.on('end', () => {
        resolve({
          status: response.statusCode ?? 0,
          bytes: Buffer.concat(chunks),
          type: response.headers['content-type'],
        });
      });
    });
    request.setTimeout(5000, () => request.destroy(new Error('Enrollment response timed out')));
    request.on('error', reject);
  });
}

// The Settings parent, bridge, real listener, list changes and headless command share one workflow.
test('HS2-KQ8NEP enrolls a device by QR once and cancels a real CLI enrollment', async ({ page, browserName }) => {
  test.setTimeout(120_000);
  const server = await serveEnrollment();
  try {
    // Exercise the real click handlers without leaving disposable private values in the OS clipboard.
    await page.addInitScript(() => {
      let copied = '';
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
          writeText: (value: string) => {
            copied = value;
            return Promise.resolve();
          },
          readText: () => Promise.resolve(copied),
        },
      });
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await openForm(page, 'invalid name');
    await chooseLoopback(page);
    await dialog(page).getByRole('button', { name: 'Create Link' }).click();
    await expect(dialog(page).getByRole('alert')).toContainText('1–64 letters');
    await page.setViewportSize({ width: 390, height: 900 });
    await waitForSettledMotion(page);
    await page.screenshot({ path: `target/visual-captures/hs2-kq8nep-enrollment-${browserName}-invalid-390.png` });
    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
    await page.setViewportSize({ width: 1440, height: 900 });
    await waitForSettledMotion(page);
    await dialog(page).getByRole('textbox', { name: 'Device Name' }).fill(NAME);
    await dialog(page).getByRole('radio', { name: 'Read-Write' }).check();
    await dialog(page).getByRole('button', { name: 'Create Link' }).click();
    const qr = dialog(page).locator('wa-qr-code');
    await expect(qr).toBeVisible();
    const url = defined((await qr.getAttribute('value')) ?? undefined);
    const passphrase = await dialog(page).getByRole('textbox', { name: 'Passphrase' }).inputValue();
    expect(/^https:\/\/127\.0\.0\.1:\d+\/enroll\/[A-Za-z0-9_-]{43}#ca-sha256=[a-f0-9]{64}$/.test(url)).toBe(true);
    expect(/^[0-9a-hjkmnp-tv-z]{4}(?:-[0-9a-hjkmnp-tv-z]{4}){5}$/.test(passphrase)).toBe(true);
    await dialog(page).getByRole('button', { name: 'Copy Link' }).click();
    expect((await page.evaluate(() => navigator.clipboard.readText())) === url).toBe(true);
    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
    const row = page.locator(`[data-client-certificate="${NAME}"]`);
    await expect(row).toHaveCount(0);
    const ca = await caFor(server);
    const downloaded = await redeem(url, ca);
    expect(downloaded.status).toBe(200);
    expect(downloaded.type).toBe('application/x-pkcs12');
    expect(downloaded.bytes.length).toBeGreaterThan(100);
    const repeat = await redeem(url, ca).then(
      (value) => value.status,
      () => 0,
    );
    expect(repeat).not.toBe(200);
    await expect(qr).toHaveCount(0);
    await expect(dialog(page)).toHaveAttribute('data-enrollment-phase', 'downloaded');
    expect((await dialog(page).getByRole('textbox', { name: 'Passphrase' }).inputValue()) === passphrase).toBe(true);
    await dialog(page).getByRole('button', { name: 'Copy Passphrase' }).click();
    expect((await page.evaluate(() => navigator.clipboard.readText())) === passphrase).toBe(true);
    await page.locator('[data-app-toast]').getByRole('button', { name: 'Close', exact: true }).click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of [1440, 960, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await waitForSettledMotion(page);
        await page.screenshot({
          path: `target/visual-captures/hs2-kq8nep-enrollment-${browserName}-downloaded-${scheme}-${width}${index === 3 ? '-back' : ''}.png`,
          mask: [dialog(page).locator('[data-enrollment-passphrase] input')],
          maskColor: '#909090',
        });
      }
    }
    await dialog(page).getByRole('button', { name: 'Done' }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(row).toContainText('read-write');
    await expect(page.locator('[data-enrollment-passphrase]')).toHaveCount(0);

    const cli = (...args: string[]) =>
      run(server.cli, ['-C', server.store, 'cert', ...args], { cwd: server.root, env: server.env });
    const { stdout } = await cli(
      'enroll',
      'synthetic-cli-phone',
      '--role',
      'read-only',
      '--ttl',
      '10m',
      '--host',
      '127.0.0.1',
    );
    const enrollment = JSON.parse(stdout) as { id: string; url: string };
    await expect(page.getByText('Enrollment Active')).toBeVisible();
    await page.getByRole('button', { name: 'Add Device…' }).click();
    await expect(dialog(page)).toContainText('synthetic-cli-phone');
    await expect(dialog(page).locator('wa-qr-code')).toHaveCount(0);
    await expect(dialog(page).getByRole('textbox', { name: 'Passphrase' })).toHaveCount(0);
    await cli('cancel-enrollment', enrollment.id);
    await expect(dialog(page)).toHaveAttribute('data-enrollment-phase', 'cancelled');
    await dialog(page).getByRole('button', { name: 'Done' }).click();
    expect(
      await redeem(enrollment.url, ca).then(
        (value) => value.status,
        () => 0,
      ),
    ).not.toBe(200);
    await expect(page.locator('[data-client-certificate="synthetic-cli-phone"]')).toHaveCount(0);
    await openForm(page, 'synthetic-dismissed-phone');
    await chooseLoopback(page);
    await dialog(page).getByRole('button', { name: 'Create Link' }).click();
    const dismissedQr = dialog(page).locator('wa-qr-code');
    await expect(dismissedQr).toBeVisible();
    const dismissedUrl = defined((await dismissedQr.getAttribute('value')) ?? undefined);
    await dialog(page).getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(page.getByText('Enrollment Active')).toHaveCount(0);
    expect(
      await redeem(dismissedUrl, ca).then(
        (value) => value.status,
        () => 0,
      ),
    ).not.toBe(200);
    await expect(page.locator('[data-client-certificate="synthetic-dismissed-phone"]')).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

// Real app captures. The active QR belongs to an unused disposable session, cancelled before
// evidence is retained. The passphrase field is masked in screenshots for shared evidence.
test('HS2-KQ8NEP Add Device dialog and unused QR at wide, medium and narrow widths', async ({ page, browserName }) => {
  test.setTimeout(120_000);
  const server = await serveEnrollment();
  const capture = async (label: string) => {
    await waitForSettledMotion(page);
    await expect(dialog(page)).toBeVisible();
    expect(await dialog(page).evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1);
    await page.screenshot({
      path: `target/visual-captures/hs2-kq8nep-enrollment-${browserName}-${label}.png`,
      mask: [dialog(page).locator('[data-enrollment-passphrase] input')],
      maskColor: '#909090',
    });
  };
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page, server);
    await openForm(page, 'synthetic-visual-phone');
    await chooseLoopback(page);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of [1440, 960, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await capture(`form-${scheme}-${width}${index === 3 ? '-back' : ''}`);
      }
    }
    await dialog(page).getByRole('button', { name: 'Create Link' }).click();
    await expect(dialog(page).locator('wa-qr-code')).toBeVisible();
    const url = defined((await dialog(page).locator('wa-qr-code').getAttribute('value')) ?? undefined);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of [1440, 960, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        const qr = dialog(page).locator('wa-qr-code');
        const style = await qr.evaluate((element) => {
          const computed = getComputedStyle(element);
          return [computed.color, computed.backgroundColor, parseFloat(computed.paddingTop)];
        });
        expect(style).toEqual(['rgb(0, 0, 0)', 'rgb(255, 255, 255)', 16]);
        const finder = await qr.locator('canvas').evaluate((element) => {
          const context = (element as HTMLCanvasElement).getContext('2d');
          return context ? Array.from(context.getImageData(1, 1, 1, 1).data) : [];
        });
        expect(finder).toEqual([0, 0, 0, 255]);
        await waitForSettledMotion(page);
        const fingerprintVisible = await dialog(page).evaluate((element) => {
          const fingerprint = element.querySelector(
            '[role="group"][aria-labelledby="device-enrollment-ca-fingerprint"]',
          );
          const cancel = element.querySelector('[data-action="close-device-enrollment"]');
          return (
            !!fingerprint &&
            !!cancel &&
            fingerprint.getBoundingClientRect().bottom <= cancel.getBoundingClientRect().top
          );
        });
        expect(fingerprintVisible).toBe(true);
        await capture(`qr-${scheme}-${width}${index === 3 ? '-back' : ''}`);
      }
    }
    await dialog(page).getByRole('button', { name: 'Cancel Enrollment' }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(page.getByText('Enrollment Active')).toHaveCount(0);
    expect(
      await redeem(url, await caFor(server)).then(
        (value) => value.status,
        () => 0,
      ),
    ).not.toBe(200);
    await expect(page.locator('[data-client-certificate="synthetic-visual-phone"]')).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});
