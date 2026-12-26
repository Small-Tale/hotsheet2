import { expect, type Page, type Route, test } from '@playwright/test';

import { openDemoProject } from './mobile-project-fixture';
import { waitForSettledMotion } from './settled-motion';

/** HS2-6348BN: a Devices row by its exact label; right-clicking it selects it and opens the selection menu. */
const deviceSettingsRow = (page: Page, label: string) =>
  page
    .locator('[data-settings-page="devices"]')
    .filter({ has: page.getByText(label, { exact: true }) })
    .first();

const DAY = 86_400;

type State = 'ok' | 'reminder' | 'renewal_requested' | 'awaiting_device' | 'export_needed' | 'expired';

interface Certificate {
  name: string;
  fingerprint: string;
  role: 'read_only' | 'read_write' | null;
  issued_at: number;
  expires_at: number;
  state: State;
  reminder_days_left: number | null;
  renewal_requested_at: number | null;
  renewal_approved_at: number | null;
}

interface Host {
  certificates: Certificate[];
  revision: number;
  /** Each certificate change the page sent, as `METHOD path body`. */
  changes: string[];
  wake: () => void;
}

/** One synthetic device certificate in the server's `CertificateInfo` shape. */
function certificate(now: number, name: string, state: State, role: Certificate['role'], days: number): Certificate {
  return {
    name,
    fingerprint: name.padEnd(64, '0').slice(0, 64),
    role,
    issued_at: now + (days - 90) * DAY,
    expires_at: now + days * DAY,
    state,
    reminder_days_left: state === 'reminder' ? 40 : null,
    renewal_requested_at: state === 'renewal_requested' ? now - 3_600 : null,
    renewal_approved_at: null,
  };
}

/**
 * The host's device-management bridge with real shapes (HS2-MSXYJN): `GET /remote-auth/owner` answers
 * the `RemoteDeviceList` with its `certificates` and `host_certificate`, `/changes?after=` is a genuine
 * long poll held until the list changes, and each certificate route edits the list as the host's files do.
 */
async function openHost(page: Page): Promise<Host> {
  const now = Math.floor(Date.now() / 1000);
  const held: (() => void)[] = [];
  const host: Host = {
    certificates: [
      certificate(now, 'build-server', 'ok', 'read_write', 80),
      certificate(now, 'synthetic-phone', 'reminder', 'read_only', 38),
      certificate(now, 'synthetic-desktop-remote', 'renewal_requested', 'read_write', 20),
      certificate(now, 'old-tablet-with-a-long-device-name', 'expired', null, -5),
    ],
    revision: 1,
    changes: [],
    wake: () => {
      for (const release of held.splice(0)) release();
    },
  };
  const list = () => ({
    server_id: 'synthetic-server',
    revision: host.revision,
    pair_ttl_seconds: 600,
    manager: { local: true },
    devices: [],
    pending: [],
    host_certificate: {
      fingerprint: 'a'.repeat(64),
      issued_at: now - 30 * DAY,
      expires_at: now + 367 * DAY,
      state: 'ok',
      reminder_days_left: null,
    },
    certificates: host.certificates,
  });
  const changed = () => {
    host.revision += 1;
    host.wake();
  };
  await openDemoProject(page, false, 1, undefined, undefined, {
    remoteAuthOwner: async (route: Route) => {
      const request = route.request(),
        url = new URL(request.url());
      if (url.pathname.endsWith('/changes')) {
        if (Number(url.searchParams.get('after')) === host.revision)
          await new Promise<void>((resolve) => held.push(resolve));
        return route.fulfill({ json: list() }).catch(() => undefined);
      }
      if (request.method() === 'GET') return route.fulfill({ json: list() });
      host.changes.push(
        `${request.method()} ${url.pathname.replace(/^.*\/owner/, '')} ${request.postData() ?? ''}`.trim(),
      );
      const name = /\/certificates\/([^/]+)/.exec(url.pathname)?.[1];
      if (name !== undefined) {
        const edit = (change: (entry: Certificate) => Certificate | undefined) => {
          host.certificates = host.certificates.flatMap((entry) => {
            if (entry.name !== name) return [entry];
            const next = change(entry);
            return next ? [next] : [];
          });
        };
        if (url.pathname.endsWith('/renew'))
          edit((entry) => ({
            ...entry,
            issued_at: now,
            expires_at: now + 90 * DAY,
            state: entry.expires_at <= now ? 'export_needed' : 'awaiting_device',
            reminder_days_left: null,
            renewal_requested_at: null,
            renewal_approved_at: now,
          }));
        else if (request.method() === 'DELETE') edit(() => undefined);
        else {
          const { role } = request.postDataJSON() as { role: Certificate['role'] };
          edit((entry) => ({ ...entry, role }));
        }
      }
      changed();
      return route.fulfill({ status: 204, body: '' });
    },
  });
  await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
  return host;
}

const settingsChoice = (page: Page) => page.locator('[data-segment-value="settings"]');
const certificateRow = (page: Page, name: string) => page.locator(`[data-client-certificate="${name}"]`);

/** Choose `item` from the row menu of `row`; the menu closes once chosen. */
async function choose(page: Page, row: string, item: string) {
  await deviceSettingsRow(page, row).click({ button: 'right' });
  await page
    .getByRole('menu', { name: `Actions for ${row}` })
    .getByRole('menuitem', { name: item })
    .click();
  await expect(page.getByRole('menu')).toHaveCount(0);
}
const capture = (page: Page, name: string) =>
  page.screenshot({ path: `target/visual-captures/hs2-msxyjn-${name}.png` });

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

async function openDevices(page: Page) {
  await settingsChoice(page).click();
  await page.locator('[data-item-id="devices"]').click();
  await expect(page.locator('[data-component="remote-devices-settings"]')).toBeVisible();
}

// HS2-MSXYJN: App Settings → Devices lists the host's own mTLS certificate and every device certificate
// with its expiry and renewal state. A device's renewal request badges Settings; Renew Certificate approves
// it in place, and the long poll shows the device collecting it next.
test('certificates show their expiry and renewal state, and each row command reaches the host', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await openHost(page);
  // The certificate asking for renewal badges Settings like a session renewal request.
  await expect(settingsChoice(page).locator('.view-mode-switcher__badge')).toHaveText('1');
  await openDevices(page);
  const settings = page.locator('[data-component="remote-devices-settings"]');
  await expect(settings.locator('[data-client-certificate]')).toHaveCount(4);
  await expect(settings.locator('[data-host-certificate]')).toContainText('Host Certificate');
  await expect(certificateRow(page, 'synthetic-phone')).toContainText('Renew Soon');
  await expect(certificateRow(page, 'synthetic-phone')).toContainText('read-only');
  await expect(certificateRow(page, 'synthetic-desktop-remote')).toContainText('Renewal Requested');
  await expect(certificateRow(page, 'old-tablet-with-a-long-device-name')).toContainText('Expired');
  await expect(certificateRow(page, 'old-tablet-with-a-long-device-name')).toContainText('read-write (no role set)');
  await expect(certificateRow(page, 'build-server').locator('[data-component="badge"]')).toHaveCount(0);

  // Renew Certificate approves the request; the device collects it on its next connection.
  await choose(page, 'synthetic-desktop-remote', 'Renew Certificate');
  await expect.poll(() => host.changes).toEqual(['POST /certificates/synthetic-desktop-remote/renew']);
  await expect(certificateRow(page, 'synthetic-desktop-remote')).toContainText('Waiting for Device');
  await expect(certificateRow(page, 'synthetic-desktop-remote')).toContainText('next connection');
  await expect(settingsChoice(page).locator('.view-mode-switcher__badge')).toHaveCount(0);

  // An expired certificate cannot collect it: the row offers the host's one-time Download Renewal
  // (HS2-6GZ1XX; certificate-renewal-download.spec.ts downloads it through the real server).
  await choose(page, 'old-tablet-with-a-long-device-name', 'Renew Certificate');
  await expect(certificateRow(page, 'old-tablet-with-a-long-device-name')).toContainText('Export Needed');
  await expect(certificateRow(page, 'old-tablet-with-a-long-device-name')).toContainText(
    'Download Renewal once and copy it to the device',
  );

  // The role toggle, both ways, and Revoke.
  await choose(page, 'build-server', 'Make Read-Only');
  await expect(certificateRow(page, 'build-server')).toContainText('read-only');
  await choose(page, 'build-server', 'Allow Changes');
  await expect(certificateRow(page, 'build-server')).toContainText('read-write');
  await choose(page, 'synthetic-phone', 'Revoke');
  await expect(certificateRow(page, 'synthetic-phone')).toHaveCount(0);

  // The host certificate renews with the same authority.
  await choose(page, 'Host Certificate', 'Renew Certificate');
  await expect
    .poll(() => host.changes.slice(2))
    .toEqual([
      'PATCH /certificates/build-server {"role":"read_only"}',
      'PATCH /certificates/build-server {"role":"read_write"}',
      'DELETE /certificates/synthetic-phone',
      'POST /host-certificate/renew',
    ]);
});

// HS2-MSXYJN Visual QA: the section at wide, medium and narrow widths, the wide → narrow → wide
// transition, both color schemes, and the open row menu.
test('certificates read at every width and in both color schemes', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openHost(page);
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openDevices(page);
    const last = page.locator('[data-client-certificate]').last();
    const widths = scheme === 'light' ? [1440, 1024, 390, 1440] : [1440, 390];
    for (const [index, width] of widths.entries()) {
      await page.setViewportSize({ width, height: 900 });
      await settled(page);
      await last.scrollIntoViewIfNeeded();
      await page.mouse.move(0, 899);
      await settled(page);
      // Nothing in a row overflows it at any width.
      for (const row of await page.locator('[data-client-certificate],[data-host-certificate]').all()) {
        const overflow = await row.evaluate((element) => element.scrollWidth - element.clientWidth);
        expect(overflow).toBeLessThanOrEqual(1);
      }
      await capture(page, `${scheme}-${String(width)}${index === 3 ? '-back' : ''}`);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await settled(page);
    await deviceSettingsRow(page, 'synthetic-phone').click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'Renew Certificate' })).toBeVisible();
    await settled(page);
    await capture(page, `${scheme}-menu`);
    await page.keyboard.press('Escape');
  }
});
